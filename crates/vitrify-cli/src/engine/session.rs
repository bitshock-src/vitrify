//! Sessions: one headless harness process that writes one unit's code, or
//! repairs one SDD's whole failure.
//!
//! A session's prompt is kept in `sessions/<slug>-<unit>-<n>.prompt` (or
//! `<slug>-repair-<n>.prompt` for a repair of a whole SDD) beside its `.out`
//! and `.err` logs. The harness runs in the session's pool
//! worktree, in a process group of its own with its own `TMPDIR`, with the
//! prompt on stdin or as its last argument (as the probe recorded). It has
//! no time limit: a session is stopped only when its output stays silent
//! for `run.stall_seconds` (600 more once its stream holds a `result`
//! event, since Claude Code ends a turn while a command it moved to the
//! background still runs). Its job's [`Cancel`] watches it, and the
//! scheduler hears of its process group as it starts and as it ends. When
//! it ends, its streamed output is read back into the final text, the cost,
//! the commands it ran and those refused, and the last line of the text
//! into the report.
//!
//! A generate prompt is the `generate` brief filled with the unit: its
//! owned globs, its whole reading set inline, the pre-written tests its rows
//! name, and, when its code was generated from earlier text, the diff of
//! each file of its trace that changed since. A repair of a whole SDD gets
//! the `repair` brief with the whole failure, the leads, the units in scope
//! (paths, not text, since it can read them), its budget and the earlier
//! sessions of its scope. Every prompt says what its previous attempt left,
//! what it may check, and the notes of its SDD.
//!
//! A session never fails as a job: whatever goes wrong (the prompt cannot be
//! filled, the harness cannot start, stalls, crashes or leaves no report)
//! is [`SessionEnd::NoReport`] with its cause, which the scheduler retries
//! once, telling the retry why.

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::Context;
use vitrify_core::hash::{self, GlobalRegions};
use vitrify_core::prompt::{
    self as core_prompt, BriefFill, CheckLabel, Checks, Earlier, Failure, FileChange, Lead,
    Outcome, ParseError, PreviousAttempt, ProducerState, ReadingPart, RepairPrompt, ScopeUnit,
    SddRepairPrompt, UnitPrompt,
};
use vitrify_core::spec::{self, ContractRef, Sdd, Unit};
use vitrify_core::state::State;

use super::cmd::{self, KillHandle, Spec};
use super::exec::RunCtx;
use super::job::{
    Attempt, Cancel, ErrorKind, JobId, Msg, RepairInput, Reported, Role, SessionEnd, SessionInput,
    SessionResult, StepRecord, Subject, UnitRef,
};
use crate::git;
use crate::harness::{self, Selected, Transcript};

/// Lines of a harness's stderr kept for the scheduler and the report.
const STDERR_TAIL_LINES: usize = 20;
/// Bytes of a harness's stderr kept for the scheduler and the report.
const STDERR_TAIL_BYTES: usize = 2048;

/// Lines of a session's output kept for the cause of a stop.
const OUTPUT_TAIL_LINES: usize = 12;
/// Bytes of a session's output kept for the cause of a stop.
const OUTPUT_TAIL_BYTES: usize = 2048;
/// How much longer a session may stay silent once its stream holds a
/// `result` event: Claude Code ends a turn while a command it moved to the
/// background runs on, up to its 10-minute background limit.
pub const AFTER_RESULT: Duration = Duration::from_secs(600);

/// What spawning one session's harness call needs.
#[derive(Debug, Clone)]
pub struct Launch<'a> {
    pub harness: &'a Selected,
    /// The run's `sessions/` directory, where prompts and logs go.
    pub sessions: &'a Path,
    /// The directory each call's private `TMPDIR` is made under.
    pub scratch: &'a Path,
    /// How long a call's output may stay silent before it is stopped
    /// (`run.stall_seconds`).
    pub stall: Duration,
    /// Variables every session of the run gets, on top of its role's.
    pub env: Vec<(String, String)>,
}

/// Why a harness call gave no reply to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Its job was cancelled.
    Cancelled,
    /// Its output stayed silent for this long, and it was stopped.
    Stalled(Duration),
    /// It could not start, or exited non-zero: the cause.
    Failed(String),
}

/// A harness call that has ended.
#[derive(Debug, Clone)]
pub struct Called {
    /// `Ok` when it exited 0 by itself.
    pub ended: Result<(), Stop>,
    pub transcript: Transcript,
    pub millis: u64,
    /// The `.out` log.
    pub log: PathBuf,
    pub stderr_tail: String,
}

/// Watches a call's `.out` log, which receives every stream event, from a
/// thread of its own: when the log has not grown for `window` (plus
/// [`AFTER_RESULT`] once it holds a `result` event), it marks the call
/// stalled and stops its process group. Ends when `done` is set.
fn watch_stall(
    log: PathBuf,
    window: Duration,
    kill: KillHandle,
    done: Arc<AtomicBool>,
    stalled: Arc<AtomicBool>,
) {
    let nap = (window / 10).clamp(Duration::from_millis(50), Duration::from_secs(1));
    let mut len = 0u64;
    let mut grew = Instant::now();
    let mut result = false;
    while !done.load(Ordering::SeqCst) {
        std::thread::sleep(nap);
        let now_len = std::fs::metadata(&log).map_or(0, |m| m.len());
        if now_len != len {
            if !result && now_len > len {
                result = holds_result(&log, len);
            }
            len = now_len;
            grew = Instant::now();
            continue;
        }
        let limit = if result {
            window + AFTER_RESULT
        } else {
            window
        };
        if grew.elapsed() >= limit {
            stalled.store(true, Ordering::SeqCst);
            kill.kill();
            return;
        }
    }
}

/// Whether the log, from byte `from` on, holds a `result` event.
fn holds_result(log: &Path, from: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(log) else {
        return false;
    };
    // a line may straddle the last look
    let start = from.saturating_sub(64);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    text.contains("\"type\":\"result\"")
}

/// `30m`, `45s` or `500ms`: a limit as the cause of a timeout names it.
pub fn format_limit(limit: Duration) -> String {
    let ms = limit.as_millis();
    if ms > 0 && ms.is_multiple_of(60_000) {
        format!("{}m", ms / 60_000)
    } else if ms > 0 && ms.is_multiple_of(1000) {
        format!("{}s", ms / 1000)
    } else {
        format!("{ms}ms")
    }
}

/// Runs the harness once for `role` over `prompt` in `cwd`: writes
/// `<stem>.prompt`, logs to `<stem>.out` and `<stem>.err`, tells the
/// scheduler of the process group under `label`, and reads the stream back.
#[allow(clippy::too_many_arguments)]
pub fn call(
    launch: &Launch<'_>,
    role: harness::Role,
    stem: &str,
    label: &str,
    cwd: &Path,
    prompt: &str,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> Called {
    let file = |ext: &str| launch.sessions.join(format!("{stem}.{ext}"));
    let (out, err) = (file("out"), file("err"));
    let mut called = Called {
        ended: Ok(()),
        transcript: Transcript::default(),
        millis: 0,
        log: out.clone(),
        stderr_tail: String::new(),
    };
    let written = fs_err::create_dir_all(launch.sessions)
        .and_then(|()| fs_err::write(file("prompt"), prompt));
    if let Err(e) = written {
        called.ended = Err(Stop::Failed(format!("cannot write the prompt: {e}")));
        return called;
    }
    if cancel.is_cancelled() {
        called.ended = Err(Stop::Cancelled);
        return called;
    }
    let command = launch.harness.command(role, prompt, cwd);
    let mut spec =
        Spec::exec(&command.program, &command.args, cwd, launch.scratch, &out).stderr_log(&err);
    // the role's variables, then the run's, which a profile cannot replace:
    // the control socket and the session's token; a `PATH` the role sets
    // stands, without the running vitrify's directory first
    let role_path = command.env.iter().any(|(k, _)| k == "PATH");
    let run_env = launch
        .env
        .iter()
        .filter(|(k, _)| !(role_path && k == "PATH"));
    for (k, v) in command.env.iter().chain(run_env) {
        spec = spec.env(k, v);
    }
    if let Some(text) = command.stdin {
        spec = spec.stdin(text.into_bytes());
    }
    let running = match spec.spawn() {
        Ok(running) => running,
        Err(e) => {
            called.ended = Err(Stop::Failed(format!(
                "cannot start {}: {e}",
                command.program
            )));
            return called;
        }
    };
    let pgid = running.pgid();
    let group = |alive| Msg::Group {
        job,
        pgid,
        label: label.to_string(),
        alive,
    };
    let _ = tx.send(group(true));
    cancel.watch(running.kill_handle());
    let (done, stalled) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let watcher = {
        let (log, kill, done, stalled) = (
            out.clone(),
            running.kill_handle(),
            Arc::clone(&done),
            Arc::clone(&stalled),
        );
        let window = launch.stall;
        std::thread::Builder::new()
            .name("stall-watch".into())
            .spawn(move || watch_stall(log, window, kill, done, stalled))
            .ok()
    };
    let outcome = running.wait();
    done.store(true, Ordering::SeqCst);
    if let Some(w) = watcher {
        let _ = w.join();
    }
    let _ = tx.send(group(false));
    called.stderr_tail = cmd::tail_file_within(&err, STDERR_TAIL_LINES, STDERR_TAIL_BYTES);
    let output = fs_err::read(&out).unwrap_or_default();
    called.transcript =
        harness::parse_stream(launch.harness.kind, &String::from_utf8_lossy(&output));
    if let Ok(o) = &outcome {
        called.millis = u64::try_from(o.duration.as_millis()).unwrap_or(u64::MAX);
    }
    called.ended = match outcome {
        // a cancel that came as the child ended by itself still wins: a
        // cancelled session lands nothing
        _ if cancel.is_cancelled() => Err(Stop::Cancelled),
        _ if stalled.load(Ordering::SeqCst) => Err(Stop::Stalled(launch.stall)),
        Err(e) => Err(Stop::Failed(format!(
            "lost track of {}: {e}",
            command.program
        ))),
        Ok(o) => {
            if o.killed {
                Err(Stop::Cancelled)
            } else if let Some(code) = o.code().filter(|&c| c != 0) {
                Err(Stop::Failed(format!("exited {code}")))
            } else if let Some(sig) = o.status.signal() {
                Err(Stop::Failed(format!("killed by signal {sig}")))
            } else {
                Ok(())
            }
        }
    };
    called
}

/// The harness profile a session role uses.
pub fn harness_role(role: Role) -> harness::Role {
    match role {
        Role::Generate => harness::Role::Generate,
        Role::Repair => harness::Role::Repair,
    }
}

/// `<slug>-<unit>-<n>`: the name of a session's prompt and logs.
pub fn stem(input: &SessionInput) -> String {
    input.subject.stem(input.n)
}

/// Runs one session over an already-filled `prompt` in the worktree `wt`.
/// `landed` is left `None`: landing is the caller's next step.
pub fn spawn(
    launch: &Launch<'_>,
    wt: &Path,
    input: &SessionInput,
    prompt: &str,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> SessionResult {
    let label = format!("{} {}", input.role.as_str(), input.subject);
    let called = call(
        launch,
        harness_role(input.role),
        &stem(input),
        &label,
        wt,
        prompt,
        cancel,
        tx,
        job,
    );
    let output_tail = output_tail(&called);
    let (end, report) = match &called.ended {
        Err(Stop::Cancelled) => (SessionEnd::Cancelled, None),
        Err(Stop::Stalled(window)) => (
            SessionEnd::NoReport {
                cause: format!("stopped: output silent for {}", seconds(*window)),
            },
            None,
        ),
        Err(Stop::Failed(cause)) => (
            SessionEnd::NoReport {
                cause: cause.clone(),
            },
            None,
        ),
        Ok(()) => read_report(&called.transcript.text, &input.subject),
    };
    let error = called.transcript.error.or_else(|| match &called.ended {
        Err(Stop::Failed(_)) => ErrorKind::of_text(&format!(
            "{} {}",
            called.stderr_tail, called.transcript.text
        )),
        _ => None,
    });
    SessionResult {
        stalled: matches!(called.ended, Err(Stop::Stalled(_))),
        end,
        report,
        landed: None,
        checks: called.transcript.checks,
        commands: called.transcript.other,
        refused: called.transcript.refused,
        cost_usd: called.transcript.cost_usd,
        millis: called.millis,
        log: called.log,
        stderr_tail: called.stderr_tail,
        error,
        output_tail,
        kept: None,
    }
}

/// `300 s`, as a stop names its window.
fn seconds(d: Duration) -> String {
    if d.as_millis().is_multiple_of(1000) {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// The last lines a session wrote: its last text when it has one, else the
/// end of its `.out` log.
fn output_tail(called: &Called) -> String {
    let text = called.transcript.text.trim();
    if !text.is_empty() {
        return cmd::tail(text, OUTPUT_TAIL_LINES, OUTPUT_TAIL_BYTES);
    }
    cmd::tail_file_within(&called.log, OUTPUT_TAIL_LINES, OUTPUT_TAIL_BYTES)
}

/// How a session that exited 0 ended, from the report at the end of its
/// final text, and what the report says besides. A unit's session reports
/// `"unit"`; a repair of a whole SDD reports `"sdd"`, and names the unit
/// each question parks.
pub fn read_report(text: &str, subject: &Subject) -> (SessionEnd, Option<Reported>) {
    let no_report = |cause: String| (SessionEnd::NoReport { cause }, None);
    let r = match core_prompt::parse_report(text) {
        Err(ParseError::NoObject) => {
            return no_report(
                "no report line: end the reply with the report as one JSON line".to_string(),
            );
        }
        Err(e) => {
            return no_report(format!(
                "the report line is unreadable: {e} → correct it and end the reply with the report as one JSON line"
            ));
        }
        Ok(r) => r,
    };
    let matches = match (&r.subject, subject) {
        (core_prompt::Subject::Unit(u), Subject::Unit(want)) => *u == want.unit,
        (core_prompt::Subject::Sdd(s), Subject::Sdd(want)) => s == want,
        _ => false,
    };
    if !matches {
        let (named, key, want) = match (&r.subject, subject) {
            (core_prompt::Subject::Unit(u), _) | (core_prompt::Subject::Sdd(u), _) => {
                let (key, want) = match subject {
                    Subject::Unit(w) => ("unit", w.unit.clone()),
                    Subject::Sdd(w) => ("sdd", w.clone()),
                };
                (u.clone(), key, want)
            }
        };
        return no_report(format!(
            "the report line names {named}, not {want} → report as \"{key}\":\"{want}\""
        ));
    }
    let reported = Reported {
        decisions: r.decisions,
        problems: r.problems,
        notes: r.notes,
        closing: core_prompt::closing_text(text),
    };
    let end = match r.outcome {
        Outcome::Done => SessionEnd::Done,
        Outcome::Blocked => {
            if let Some(cause) = r.environment {
                SessionEnd::Environment { cause }
            } else if let Some(cause) = r.elsewhere {
                SessionEnd::Elsewhere { cause }
            } else {
                let parks = |q: &core_prompt::Question| -> Option<UnitRef> {
                    match (subject, &q.unit) {
                        (Subject::Unit(u), _) => Some(u.clone()),
                        (Subject::Sdd(_), Some(named)) => UnitRef::parse(named),
                        (Subject::Sdd(_), None) => None,
                    }
                };
                let mut questions = Vec::new();
                for q in &r.questions {
                    match parks(q) {
                        Some(u) => questions.push((u, q.question.clone())),
                        None => {
                            return no_report(format!(
                                "a question names no unit it parks: {} → name it as {{\"unit\":\"<slug>:U-###\",\"question\":\"…\"}}",
                                q.question
                            ));
                        }
                    }
                }
                SessionEnd::Questions { questions }
            }
        }
    };
    (end, Some(reported))
}

/// Runs one session of the run: fills its prompt from the specs at the
/// work head and the work branch at its base, telling it of the previous
/// attempt, then [`spawn`]s it in `wt`.
#[allow(clippy::too_many_arguments)]
pub fn run(
    ctx: &RunCtx,
    wt: &Path,
    input: &SessionInput,
    previous: Option<PreviousAttempt>,
    env: Vec<(String, String)>,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> SessionResult {
    match prompt(ctx, input, previous) {
        Ok(prompt) => ctx.with_launch(env, |launch| {
            spawn(launch, wt, input, &prompt, cancel, tx, job)
        }),
        Err(e) => SessionResult {
            end: SessionEnd::NoReport {
                cause: format!("cannot fill the prompt: {e:#}"),
            },
            log: ctx.sessions_dir().join(format!("{}.out", stem(input))),
            ..SessionResult::default()
        },
    }
}

/// The filled prompt of one session of the run.
pub fn prompt(
    ctx: &RunCtx,
    input: &SessionInput,
    previous: Option<PreviousAttempt>,
) -> anyhow::Result<String> {
    let specs = ctx.specs();
    // a shell confined to `vitrify check`, or a whole shell, from which the
    // session runs `vitrify check` like any command: either way it has the
    // checks, and only an unconfined shell can also run others
    let tools = ctx.harness.tools(harness_role(input.role));
    let has_check = tools.contains(&harness::Tool::Check) || tools.contains(&harness::Tool::Shell);
    let empty = RepairInput::default();
    let repair = input.repair.as_ref().unwrap_or(&empty);
    let brief = brief_fill(ctx, input.role);
    let unit = match &input.subject {
        Subject::Unit(u) => u,
        Subject::Sdd(slug) => {
            let sdd = specs
                .sdd(slug)
                .with_context(|| format!("no SDD `{slug}` at the work head"))?;
            return Ok(core_prompt::sdd_repair_prompt(&SddRepairPrompt {
                slug: slug.clone(),
                sdd_title: sdd.title.clone().unwrap_or_default(),
                tdd: sdd.tdd_path.clone(),
                failures: failures(&repair.steps),
                build_failed: repair
                    .steps
                    .iter()
                    .any(|s| s.kind == super::job::StepKind::Build),
                leads: repair
                    .leads
                    .iter()
                    .map(|(step, units)| Lead {
                        step: step.clone(),
                        units: units.iter().map(UnitRef::to_string).collect(),
                    })
                    .collect(),
                scope: scope_units(&specs, &scope_of(&specs, slug), ctx.budget()),
                cycle: repair.cycle,
                cycles: repair.cycles,
                earlier: earlier(&ctx.repo, &repair.earlier),
                previous,
                checks: has_check.then(|| checks_of(ctx, sdd, None, input)),
                notes: ctx.notes.for_prompt(&notes_from(&specs, sdd)),
                hint: repair.hint.clone(),
                brief,
            }));
        }
    };
    let (sdd, u) = find_unit(&specs, &unit.sdd, &unit.unit)?;
    let mut up = unit_prompt(&ctx.repo, &specs, sdd, u, &input.base, ctx.budget())?;
    up.previous = previous;
    up.checks = has_check.then(|| checks_of(ctx, sdd, Some(u), input));
    up.notes = ctx.notes.for_prompt(&notes_from(&specs, sdd));
    up.brief = brief;
    Ok(match input.role {
        Role::Generate => core_prompt::generate_prompt(&up),
        Role::Repair => core_prompt::repair_prompt(&RepairPrompt {
            unit: up,
            failures: failures(&repair.steps),
            hint: repair.hint.clone(),
        }),
    })
}

/// How a `role` session's brief is filled: the variant and subagents of
/// its profile, and the settings the brief names.
fn brief_fill(ctx: &RunCtx, role: Role) -> BriefFill {
    let role = harness_role(role);
    BriefFill {
        strict: ctx.harness.brief(role) == harness::Brief::Strict,
        agents: ctx.harness.tools(role).contains(&harness::Tool::Agents),
        stall_seconds: ctx.settings.run.stall_seconds,
        check_seconds: ctx.settings.run.check_seconds,
        repair_cycles: ctx.settings.run.repair_cycles,
    }
}

/// The SDD and its upstream SDDs, upstream first: a repair's scope.
pub fn scope_of(specs: &spec::Repo, slug: &str) -> Vec<String> {
    let graph = vitrify_core::graph::Graph::from_repo(specs);
    let mut scope: Vec<String> = graph
        .upstream(slug)
        .into_iter()
        .map(str::to_string)
        .collect();
    scope.push(slug.to_string());
    scope
}

/// The units of the SDDs `scope`, with their owned globs and the paths of
/// their reading sets.
pub fn scope_units(specs: &spec::Repo, scope: &[String], budget: usize) -> Vec<ScopeUnit> {
    let mut out = Vec::new();
    for slug in scope {
        let Some(sdd) = specs.sdd(slug).filter(|s| s.is_supported()) else {
            continue;
        };
        for u in &sdd.units {
            out.push(ScopeUnit {
                unit: format!("{slug}:{}", u.id),
                title: u.title.clone().unwrap_or_default(),
                owns: u.owns.iter().map(|g| g.as_str().to_string()).collect(),
                reading: hash::reading_set(specs, sdd, u, budget)
                    .parts
                    .into_iter()
                    .map(|p| p.path)
                    .collect(),
            });
        }
    }
    out
}

/// The most of one earlier session's landing diff a repair is shown …
const EARLIER_DIFF_BYTES: usize = 8 * 1024;
/// … and of all of them.
const EARLIER_TOTAL_BYTES: usize = 32 * 1024;

/// Earlier sessions as a repair hears of them, each landing's diff bounded
/// at 8 KiB and all of them at 32 KiB, cut at file boundaries.
pub fn earlier(repo: &git::Repo, attempts: &[Attempt]) -> Vec<Earlier> {
    let mut total = 0;
    attempts
        .iter()
        .map(|a| {
            let mut diff = String::new();
            if let Some(commit) = &a.landing
                && total < EARLIER_TOTAL_BYTES
            {
                let full = repo.diff_commit(commit).unwrap_or_default();
                let room = EARLIER_DIFF_BYTES.min(EARLIER_TOTAL_BYTES - total);
                diff = super::handoff::bound_diff(&full, room, commit);
                total += diff.len();
            }
            Earlier {
                session: format!("{} {} {}", a.subject, a.role, a.n),
                outcome: a.outcome.clone(),
                notes: a.notes.clone(),
                decisions: a.decisions.clone(),
                problems: a.problems.clone(),
                landed: a.landed.clone(),
                diff,
            }
        })
        .collect()
}

/// The SDD and its upstream SDDs: whose notes a session of it reads.
pub fn notes_from(specs: &spec::Repo, sdd: &Sdd) -> Vec<String> {
    let graph = vitrify_core::graph::Graph::from_repo(specs);
    let mut slugs: Vec<String> = graph
        .upstream(&sdd.slug)
        .into_iter()
        .map(str::to_string)
        .collect();
    slugs.push(sdd.slug.clone());
    slugs
}

/// What `vitrify check` runs for a session: the SDD's labels with their
/// last durations, the cap, and for a generate session of `unit` the
/// producers of the contracts it consumes, landed or not at dispatch.
fn checks_of(ctx: &RunCtx, sdd: &Sdd, unit: Option<&Unit>, input: &SessionInput) -> Checks {
    let specs = ctx.specs();
    let since = |millis: u64| super::report::duration(millis.div_ceil(1000));
    let labels = super::control::labels(sdd, &ctx.durations())
        .into_iter()
        .map(|l| CheckLabel {
            label: l.label,
            command: l.command,
            last: l.last_millis.map(since),
        })
        .collect();
    let producers = if let (Role::Generate, Some(unit)) = (input.role, unit) {
        unit.consumes
            .iter()
            .filter_map(|r| {
                let c = specs.contract(sdd, r)?;
                let owner = r.sdd.clone().unwrap_or_else(|| sdd.slug.clone());
                Some(match &c.producer {
                    Some(spec::Producer::Unit(id)) => {
                        let u = UnitRef::new(owner, id);
                        ProducerState {
                            contract: r.key(),
                            producer: u.to_string(),
                            landed: Some(!input.unlanded.contains(&u)),
                        }
                    }
                    _ => ProducerState {
                        contract: r.key(),
                        producer: "external".to_string(),
                        landed: None,
                    },
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    Checks {
        check: sdd.commands.runs("check").map(str::to_string),
        labels,
        cap: super::report::duration(ctx.settings.run.check_seconds),
        producers,
    }
}

/// The SDD and unit a session is for.
pub fn find_unit<'a>(
    specs: &'a spec::Repo,
    slug: &str,
    id: &str,
) -> anyhow::Result<(&'a Sdd, &'a Unit)> {
    let sdd = specs
        .sdd(slug)
        .with_context(|| format!("no SDD `{slug}` at the work head"))?;
    let unit = sdd
        .unit(id)
        .with_context(|| format!("no unit {slug}:{id} at the work head"))?;
    Ok((sdd, unit))
}

/// What a generate or repair prompt says of `unit`: its reading set from
/// `specs`, and the diffs of its trace's changed files since the trace
/// recorded in the work branch's `state.json` at `base`.
pub fn unit_prompt(
    repo: &git::Repo,
    specs: &spec::Repo,
    sdd: &Sdd,
    unit: &Unit,
    base: &str,
    budget: usize,
) -> anyhow::Result<UnitPrompt> {
    let reading = hash::reading_set(specs, sdd, unit, budget);
    Ok(UnitPrompt {
        slug: sdd.slug.clone(),
        unit: unit.id.clone(),
        title: unit.title.clone().unwrap_or_default(),
        sdd_title: sdd.title.clone().unwrap_or_default(),
        tdd: sdd.tdd_path.clone(),
        owns: unit.owns.iter().map(|g| g.as_str().to_string()).collect(),
        reading_set: reading
            .parts
            .into_iter()
            .map(|p| ReadingPart {
                path: p.path,
                text: p.text,
            })
            .collect(),
        tests: hash::named_tests(sdd, unit)
            .into_iter()
            .map(str::to_string)
            .collect(),
        changes: trace_diffs(repo, specs, sdd, unit, base)?,
        previous: None,
        checks: None,
        notes: Vec::new(),
        brief: BriefFill::default(),
    })
}

/// The repository paths of the trace keys `keys` of `unit`, sorted.
pub fn trace_paths(specs: &spec::Repo, unit: &UnitRef, keys: &[String]) -> Vec<String> {
    let Ok((sdd, u)) = find_unit(specs, &unit.sdd, &unit.unit) else {
        return keys.to_vec();
    };
    let mut paths: Vec<String> = keys.iter().map(|k| key_path(specs, sdd, u, k)).collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Why a session ended without landing, as its subject's next session
/// hears it: what to correct in an unreadable report, a stop for silence
/// with its last output, an exit status with the stderr tail, or the
/// blocked report.
pub fn cause_of(result: &SessionResult) -> String {
    let tail = |label: &str, text: &str| {
        let text = text.trim();
        if text.is_empty() {
            String::new()
        } else {
            format!("\n{label}:\n{text}")
        }
    };
    match &result.end {
        SessionEnd::Done => "it reported done".to_string(),
        SessionEnd::Questions { questions } => format!(
            "it was blocked on questions: {}",
            questions
                .iter()
                .map(|(_, q)| q.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        ),
        SessionEnd::Environment { cause } => format!("it was blocked by the environment: {cause}"),
        SessionEnd::Elsewhere { cause } => {
            format!("it was blocked: the fix lies elsewhere: {cause}")
        }
        SessionEnd::Cancelled => "it was cut off: the run stopped".to_string(),
        SessionEnd::NoReport { cause } if result.stalled => {
            format!("{cause}{}", tail("its last output", &result.output_tail))
        }
        SessionEnd::NoReport { cause }
            if cause.starts_with("exited") || cause.starts_with("killed") =>
        {
            format!("{cause}{}", tail("its stderr ended", &result.stderr_tail))
        }
        SessionEnd::NoReport { cause } => cause.clone(),
    }
}

/// The repository path a trace key stands for.
fn key_path(specs: &spec::Repo, sdd: &Sdd, unit: &Unit, key: &str) -> String {
    match key {
        hash::SDD_KEY => sdd.file.path.clone(),
        hash::UNIT_KEY => unit.file.path.clone(),
        _ => ContractRef::parse(key)
            .and_then(|r| specs.contract(sdd, &r).map(|c| c.file.path.clone()))
            .unwrap_or_else(|| key.to_string()),
    }
}

/// The diff of each file of `unit`'s trace that changed since the trace the
/// work branch's `state.json` at `base` records for it; none when it
/// records none (a first generation).
fn trace_diffs(
    repo: &git::Repo,
    specs: &spec::Repo,
    sdd: &Sdd,
    unit: &Unit,
    base: &str,
) -> anyhow::Result<Vec<FileChange>> {
    let mut reader = repo.blob_reader()?;
    let state_path = match &sdd.state_file {
        Some(file) => file.path.clone(),
        None => format!("{}/state.json", sdd.dir.trim_end_matches('/')),
    };
    let Some(bytes) = reader.read(&format!("{base}:{state_path}"))? else {
        return Ok(Vec::new());
    };
    let Ok(state) = State::parse(&String::from_utf8_lossy(&bytes)) else {
        return Ok(Vec::new());
    };
    let Some(recorded) = state.unit(&unit.id).and_then(|r| r.trace.clone()) else {
        return Ok(Vec::new());
    };
    let current = hash::trace(specs, sdd, unit);
    let mut regions = GlobalRegions::default();
    if let Some(old) = recorded.get(hash::SDD_KEY)
        && *old != sdd.file.oid
        && let Some(text) = reader.read(old)?
    {
        regions.insert(old.clone(), &String::from_utf8_lossy(&text));
    }
    let mut out = Vec::new();
    for change in hash::trace_changes(&recorded, &current, &sdd.global_region, &regions) {
        let path = key_path(specs, sdd, unit, &change.key);
        let (old, new) = (recorded.get(&change.key), current.get(&change.key));
        let diff = repo
            .diff_blobs(&path, old.map(String::as_str), new.map(String::as_str))
            .unwrap_or_else(|_| format!("{change}; its earlier text is not in the repository"));
        if !diff.is_empty() {
            out.push(FileChange { path, diff });
        }
    }
    Ok(out)
}

/// Failing steps as a prompt shows them.
pub fn failures(steps: &[StepRecord]) -> Vec<Failure> {
    steps
        .iter()
        .map(|s| Failure {
            step: s.name.clone(),
            command: s.command.clone(),
            status: (s.exit >= 0).then_some(s.exit),
            duration: Some(super::report::duration(s.millis.div_ceil(1000))),
            output_tail: s.tail.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_named_in_its_largest_whole_unit() {
        assert_eq!(format_limit(Duration::from_secs(30 * 60)), "30m");
        assert_eq!(format_limit(Duration::from_secs(45)), "45s");
        assert_eq!(format_limit(Duration::from_millis(500)), "500ms");
    }

    #[test]
    fn the_report_line_decides_the_end() {
        let unit = UnitRef::new("calc", "U-004");
        let u = Subject::Unit(unit.clone());
        let done = r#"all good, wrote the tokenizer
{"unit":"U-004","outcome":"done","questions":[],"environment":null,"elsewhere":null,"decisions":["kept tokens in a list"],"problems":["tests/test_cli.py imports calc.cli, which no unit owns"],"notes":"wrote it"}"#;
        let (end, report) = read_report(done, &u);
        assert_eq!(end, SessionEnd::Done);
        let report = report.unwrap();
        assert_eq!(report.notes, "wrote it");
        assert_eq!(report.decisions, ["kept tokens in a list"]);
        assert_eq!(report.problems.len(), 1);
        assert_eq!(report.closing, "all good, wrote the tokenizer");

        let asked = r#"{"unit":"U-004","outcome":"blocked","questions":["which?","and which?"],"notes":""}"#;
        assert_eq!(
            read_report(asked, &u).0,
            SessionEnd::Questions {
                questions: vec![
                    (unit.clone(), "which?".into()),
                    (unit.clone(), "and which?".into())
                ]
            }
        );
        let env = r#"{"unit":"U-004","outcome":"blocked","environment":"no python","notes":""}"#;
        assert_eq!(
            read_report(env, &u).0,
            SessionEnd::Environment {
                cause: "no python".into()
            }
        );
        let elsewhere = r#"{"unit":"U-004","outcome":"blocked","elsewhere":"calc/errors.py lacks CODES","problems":["x"],"notes":""}"#;
        let (end, report) = read_report(elsewhere, &u);
        assert_eq!(
            end,
            SessionEnd::Elsewhere {
                cause: "calc/errors.py lacks CODES".into()
            }
        );
        assert_eq!(report.unwrap().problems, ["x"]);
        let (end, report) = read_report("I did it.", &u);
        assert!(report.is_none());
        let SessionEnd::NoReport { cause } = end else {
            panic!("no report line is no report");
        };
        assert!(cause.starts_with("no report line"), "{cause}");
        let SessionEnd::NoReport { cause } =
            read_report(done, &Subject::Unit(UnitRef::new("calc", "U-005"))).0
        else {
            panic!("a report for another unit is no report");
        };
        assert!(cause.contains("U-004"), "{cause}");
        // the parse error says what to correct, for the retry
        let bad = r#"{"unit":"U-004","outcome":"done","question":null,"notes":""}"#;
        let SessionEnd::NoReport { cause } = read_report(bad, &u).0 else {
            panic!("an unknown field is unreadable");
        };
        assert!(cause.contains("unknown field `question`"), "{cause}");
        assert!(cause.contains("→ correct it"), "{cause}");
    }

    #[test]
    fn a_repair_of_a_whole_sdd_reports_its_sdd_and_the_units_its_questions_park() {
        let calc = Subject::Sdd("calc".into());
        let asked = r#"{"sdd":"calc","outcome":"blocked","questions":[{"unit":"lib:U-002","question":"Round half up?"}],"notes":""}"#;
        assert_eq!(
            read_report(asked, &calc).0,
            SessionEnd::Questions {
                questions: vec![(UnitRef::new("lib", "U-002"), "Round half up?".into())]
            }
        );
        let done = r#"{"sdd":"calc","outcome":"done","notes":"fixed lib's parser"}"#;
        assert_eq!(read_report(done, &calc).0, SessionEnd::Done);
        // a unit's report from an SDD repair is no report
        let unit = r#"{"unit":"U-001","outcome":"done","notes":""}"#;
        let SessionEnd::NoReport { cause } = read_report(unit, &calc).0 else {
            panic!("a unit's report is not the SDD's");
        };
        assert!(cause.contains("report as \"sdd\":\"calc\""), "{cause}");
    }

    #[test]
    fn a_stalled_session_is_named_by_its_window() {
        assert_eq!(seconds(Duration::from_secs(300)), "300 s");
        assert_eq!(seconds(Duration::from_millis(1500)), "1500 ms");
    }
}
