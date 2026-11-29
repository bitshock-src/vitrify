//! Sessions: one headless harness process that writes one unit's code.
//!
//! A session's prompt is kept in `sessions/<slug>-<unit>-<n>.prompt` beside
//! its `.out` and `.err` logs. The harness runs in the session's pool
//! worktree, in a process group of its own with its own `TMPDIR`, with the
//! prompt on stdin or as its last argument (as the probe recorded), under the
//! wall-clock limit `run.session_timeout_minutes`. Its job's [`Cancel`]
//! watches it, and the scheduler hears of its process group as it starts and
//! as it ends. When it ends, its streamed output is read back into the final
//! text, the cost and the shell commands it ran, and the last line of the
//! text into the report.
//!
//! The prompt is the `generate` or `repair` brief filled with the unit: its
//! owned globs, its whole reading set inline, the pre-written tests its rows
//! name, and, when its code was generated from earlier text, the diff of
//! each file of its trace that changed since. A repair also gets its
//! failures, the paths dropped from its earlier sessions, the judge's hint
//! and the commands it may run.
//!
//! A session never fails as a job: whatever goes wrong (the prompt cannot be
//! filled, the harness cannot start, times out, crashes or leaves no report)
//! is [`SessionEnd::NoReport`] with its cause, which the scheduler retries
//! once.

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::Context;
use vitrify_core::hash::{self, GlobalRegions};
use vitrify_core::prompt::{
    self as core_prompt, Failure, FileChange, Outcome, ParseError, ReadingPart, RepairPrompt,
    RunnableCommand, UnitPrompt,
};
use vitrify_core::spec::{self, ContractRef, Sdd, Unit};
use vitrify_core::state::State;

use super::cmd::{self, Spec};
use super::exec::RunCtx;
use super::job::{
    Cancel, Evidence, JobId, Msg, Role, SessionEnd, SessionInput, SessionResult, StepRecord,
};
use crate::git;
use crate::harness::{self, Selected, Transcript};

/// Lines of a harness's stderr kept for the scheduler and the report.
const STDERR_TAIL_LINES: usize = 20;
/// Bytes of a harness's stderr kept for the scheduler and the report.
const STDERR_TAIL_BYTES: usize = 2048;

/// What spawning one harness call needs, sessions and the judge alike.
#[derive(Debug, Clone, Copy)]
pub struct Launch<'a> {
    pub harness: &'a Selected,
    /// The run's `sessions/` directory, where prompts and logs go.
    pub sessions: &'a Path,
    /// The directory each call's private `TMPDIR` is made under.
    pub scratch: &'a Path,
    /// The wall-clock limit of one call.
    pub timeout: Duration,
}

/// Why a harness call gave no reply to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Its job was cancelled.
    Cancelled,
    /// It could not start, timed out, or exited non-zero: the cause.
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
    let mut spec = Spec::exec(&command.program, &command.args, cwd, launch.scratch, &out)
        .stderr_log(&err)
        .timeout(launch.timeout);
    for (k, v) in &command.env {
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
    let outcome = running.wait();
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
        Err(e) => Err(Stop::Failed(format!(
            "lost track of {}: {e}",
            command.program
        ))),
        Ok(o) => {
            if o.killed {
                Err(Stop::Cancelled)
            } else if o.timed_out {
                Err(Stop::Failed(format!(
                    "timed out after {}",
                    format_limit(launch.timeout)
                )))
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
    format!("{}-{}-{}", input.unit.sdd, input.unit.unit, input.n)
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
    let label = format!("{} {}", input.role.as_str(), input.unit);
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
    let end = match &called.ended {
        Err(Stop::Cancelled) => SessionEnd::Cancelled,
        Err(Stop::Failed(cause)) => SessionEnd::NoReport {
            cause: cause.clone(),
        },
        Ok(()) => read_report(&called.transcript.text, &input.unit.unit),
    };
    SessionResult {
        end,
        landed: None,
        commands: called.transcript.shell_commands,
        cost_usd: called.transcript.cost_usd,
        millis: called.millis,
        log: called.log,
        stderr_tail: called.stderr_tail,
    }
}

/// How a session that exited 0 ended, from the report at the end of its
/// final text.
pub fn read_report(text: &str, unit: &str) -> SessionEnd {
    let no_report = |cause: String| SessionEnd::NoReport { cause };
    match core_prompt::parse_report(text) {
        Err(ParseError::NoObject) => no_report("no report line".to_string()),
        Err(e) => no_report(format!("the report line is unreadable: {e}")),
        Ok(r) if r.unit != unit => {
            no_report(format!("the report line names {}, not {unit}", r.unit))
        }
        Ok(r) => match (r.outcome, r.question, r.environment) {
            (Outcome::Done, _, _) => SessionEnd::Done { notes: r.notes },
            (Outcome::Blocked, Some(question), _) => SessionEnd::Question { question },
            (Outcome::Blocked, None, Some(cause)) => SessionEnd::Environment { cause },
            (Outcome::Blocked, None, None) => {
                no_report("the report line is blocked with no question".to_string())
            }
        },
    }
}

/// Runs one session of the run: fills its prompt from the specs at the
/// work head and the work branch at its base, then [`spawn`]s it in `wt`.
pub fn run(
    ctx: &RunCtx,
    wt: &Path,
    input: &SessionInput,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> SessionResult {
    match prompt(ctx, input) {
        Ok(prompt) => ctx.with_launch(|launch| spawn(launch, wt, input, &prompt, cancel, tx, job)),
        Err(e) => SessionResult {
            end: SessionEnd::NoReport {
                cause: format!("cannot fill the prompt: {e:#}"),
            },
            landed: None,
            commands: Vec::new(),
            cost_usd: None,
            millis: 0,
            log: ctx.sessions_dir().join(format!("{}.out", stem(input))),
            stderr_tail: String::new(),
        },
    }
}

/// The filled prompt of one session of the run.
pub fn prompt(ctx: &RunCtx, input: &SessionInput) -> anyhow::Result<String> {
    let specs = ctx.specs();
    let (sdd, unit) = find_unit(&specs, &input.unit.sdd, &input.unit.unit)?;
    let budget = usize::try_from(ctx.settings.lint.readset_budget_bytes).unwrap_or(usize::MAX);
    let up = unit_prompt(&ctx.repo, &specs, sdd, unit, &input.base, budget)?;
    Ok(match input.role {
        Role::Generate => core_prompt::generate_prompt(&up),
        Role::Repair => {
            let empty = Evidence::default();
            core_prompt::repair_prompt(&repair_input(
                sdd,
                up,
                input.evidence.as_ref().unwrap_or(&empty),
            ))
        }
    })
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
    })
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
            output_tail: s.tail.clone(),
        })
        .collect()
}

/// A repair's prompt input: its unit, its evidence, and the commands it may
/// run (the SDD's Bootstrap, then each failing command once).
fn repair_input(sdd: &Sdd, unit: UnitPrompt, evidence: &Evidence) -> RepairPrompt {
    let mut commands: Vec<RunnableCommand> = Vec::new();
    if let Some(c) = sdd.commands.runs("bootstrap") {
        commands.push(RunnableCommand {
            label: "bootstrap".into(),
            command: c.to_string(),
        });
    }
    for s in &evidence.steps {
        if !commands.iter().any(|c| c.command == s.command) {
            commands.push(RunnableCommand {
                label: s.name.clone(),
                command: s.command.clone(),
            });
        }
    }
    RepairPrompt {
        unit,
        failures: failures(&evidence.steps),
        dropped: evidence.dropped.clone(),
        hint: evidence.hint.clone(),
        commands,
    }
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
        let done = r#"all good
{"unit":"U-004","outcome":"done","question":null,"notes":"wrote it"}"#;
        assert_eq!(
            read_report(done, "U-004"),
            SessionEnd::Done {
                notes: "wrote it".into()
            }
        );
        let asked = r#"{"unit":"U-004","outcome":"blocked","question":"which?","notes":""}"#;
        assert_eq!(
            read_report(asked, "U-004"),
            SessionEnd::Question {
                question: "which?".into()
            }
        );
        let env = r#"{"unit":"U-004","outcome":"blocked","question":null,"environment":"no python","notes":""}"#;
        assert_eq!(
            read_report(env, "U-004"),
            SessionEnd::Environment {
                cause: "no python".into()
            }
        );
        assert_eq!(
            read_report("I did it.", "U-004"),
            SessionEnd::NoReport {
                cause: "no report line".into()
            }
        );
        let SessionEnd::NoReport { cause } = read_report(done, "U-005") else {
            panic!("a report for another unit is no report");
        };
        assert!(cause.contains("U-004"), "{cause}");
    }
}
