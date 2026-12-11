//! `vitrify repair <target>… [--hint <text>]`: repair sessions on the work
//! branch's head, for an agent that delegates a fix.
//!
//! A target is `<slug>`, for one SDD's whole failure with a run's repair
//! scope (the SDD and its upstream SDDs), or `<slug>:<U-###>`, for one
//! unit's owned paths, with its reading set inline. The failure comes from
//! the SDD's latest handoff bundle; `--hint` reaches every session's prompt.
//! Sessions run side by side within `run.workers`, each landed as a run
//! lands it. It neither tests nor publishes, and appends no question to
//! `decisions.md`: the agent relays them. It records itself as a job,
//! `.vitrify/runs/repair-<UTC>-p<pid>/`, with its prompts, logs and events.
//!
//! This is a small driver over the engine's parts (the run's context, the
//! command pool, the session job, the landing, the control socket), not the
//! scheduler.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use vitrify_core::spec::SddStatus;

use crate::cli::RepairArgs;
use crate::cmd::edit::work_head;
use crate::cmd::open_repo;
use crate::engine::control::Control;
use crate::engine::durations::Durations;
use crate::engine::events::{Event, EventLog, format_stamp, now_secs};
use crate::engine::exec::{self, RunCtx};
use crate::engine::handoff::Bundle;
use crate::engine::job::{
    Attempt, Cancel, Guarded, Msg, RepairInput, Role, SessionEnd, SessionInput, SessionResult,
    StepKind, StepRecord, Subject, UnitRef,
};
use crate::engine::lock::RunLock;
use crate::engine::notes::NotesLog;
use crate::engine::pool::{self, CommandPool, SessionPool, TestCheckouts};
use crate::engine::runs::{self, RunDir};
use crate::engine::{session, signals};
use crate::{config, exit, git, harness, specs};

/// Exit status when a session ended blocked or without landing.
const BLOCKED: u8 = exit::FINDINGS;

pub fn run(args: &RepairArgs) -> anyhow::Result<u8> {
    signals::install();
    git::version()?.require()?;
    let repo = open_repo()?;
    let root = repo.toplevel().to_path_buf();
    let _lock = RunLock::acquire(&root)?;
    let config = config::current()?;
    let settings = config.settings.clone();
    let work = work_head(&repo)?;
    let mainline = if settings.mainline.is_empty() {
        repo.primary_branch()?.unwrap_or_else(|| "main".to_string())
    } else {
        settings.mainline.clone()
    };
    let main_head = repo
        .rev_parse(&format!("refs/heads/{mainline}^{{commit}}"))?
        .unwrap_or_else(|| work.clone());
    let (model, _) = specs::at_commit(&repo, &work)?;
    let (main_model, _) = specs::at_commit(&repo, &main_head)?;
    let harness = harness::select(&settings, &config.probe, &config.profiles)?;

    // the targets, each checked, with the failure it is to read
    let mut inputs: Vec<(Subject, RepairInput)> = Vec::new();
    // the runs whose bundles the targets read: their notes reach the sessions
    let mut from_runs: Vec<String> = Vec::new();
    for target in &args.targets {
        let subject = match UnitRef::parse(target) {
            Some(u) => {
                session::find_unit(&model, &u.sdd, &u.unit).map_err(|e| {
                    exit::refuse(format!("{e:#}"), "vitrify plan lists the SDDs and units")
                })?;
                Subject::Unit(u)
            }
            None => {
                let sdd = model
                    .sdd(target)
                    .filter(|s| s.is_supported())
                    .ok_or_else(|| {
                        exit::refuse(
                            format!("no SDD `{target}` on the work branch"),
                            "name an SDD as <slug>, or a unit as <slug>:U-###",
                        )
                    })?;
                if sdd.status != Some(SddStatus::Active) {
                    return Err(exit::refuse(
                        format!("{target} is not Active"),
                        "only an Active SDD is built and repaired",
                    ));
                }
                Subject::Sdd(target.clone())
            }
        };
        let bundle = latest_bundle(&root, subject.sdd());
        if bundle.is_none() && (matches!(subject, Subject::Sdd(_)) || args.hint.is_none()) {
            return Err(exit::refuse(
                format!(
                    "no handoff bundle of {} records a failure to repair",
                    subject.sdd()
                ),
                "vitrify run --handoff writes one; or repair a unit with --hint \"<what to fix>\"",
            ));
        }
        if let Some(b) = &bundle
            && !from_runs.contains(&b.job)
        {
            from_runs.push(b.job.clone());
        }
        inputs.push((subject, repair_input(bundle.as_ref(), args.hint.clone())));
    }

    // the job's records
    let pid = std::process::id();
    let job = format!("repair-{}-p{pid}", format_stamp(now_secs()));
    let dir = RunDir::create(&root, &job)?;
    copy_notes(&root, &from_runs, dir.path());
    let events = Arc::new(Mutex::new(EventLog::open(&dir.events())?));
    let primary = repo.primary_checkout()?.unwrap_or_else(|| root.clone());
    let pool_dir = pool::worktree_dir(&settings.run.worktree_dir, &config.home, &primary);
    let scratch = std::env::temp_dir().join(format!("vitrify-{pid}"));
    let recorded = main_model
        .sdds
        .iter()
        .filter_map(|s| s.state.clone().map(|st| (s.slug.clone(), st)))
        .collect();
    let ctx = Arc::new(RunCtx {
        control: Arc::new(Control::new(scratch.join("control.sock"))),
        durations: Arc::new(Mutex::new(Durations::load(&root))),
        notes: Arc::new(NotesLog::new(dir.path())),
        repo,
        job: job.clone(),
        run_dir: dir.path().to_path_buf(),
        settings: settings.clone(),
        harness,
        mainline,
        push: false,
        run_base: main_head.clone(),
        specs: RwLock::new(Arc::new(model)),
        recorded: Mutex::new(recorded),
        lock: Arc::new(Mutex::new(Guarded {
            work: work.clone(),
            seq: 0,
            tip: main_head,
        })),
        pool: SessionPool::new(pool_dir.clone(), settings.run.workers),
        tests: TestCheckouts::new(pool_dir),
        tokens: CommandPool::new(settings.run.jobs),
        started: Instant::now(),
    });
    let (tx, rx) = mpsc::channel::<Msg>();
    if let Err(err) = Control::serve(&ctx.control, Arc::new(ctx.control_shared(tx.clone()))) {
        eprintln!("warning: cannot open the control socket: {err}");
    }
    // checks and notes the sessions record become events; the control
    // socket keeps a sender for good, so the collector stops on `done`
    let done_flag = Arc::new(AtomicBool::new(false));
    let collector = {
        let (events, done_flag) = (Arc::clone(&events), Arc::clone(&done_flag));
        std::thread::spawn(move || {
            loop {
                let msg = match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) if done_flag.load(Ordering::SeqCst) => {
                        match rx.try_recv() {
                            Ok(msg) => msg,
                            Err(_) => break,
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let event = match msg {
                    Msg::Checked {
                        sdd,
                        subject,
                        check,
                    } => Event::Check {
                        sdd,
                        subject,
                        label: check.label,
                        command: check.command,
                        exit: check.exit,
                        millis: check.millis,
                        refused: check.refused,
                        capped: check.capped,
                    },
                    Msg::Noted { sdd, subject, text } => Event::Noted { sdd, subject, text },
                    _ => continue,
                };
                let _ = events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .append(event);
            }
        })
    };
    println!(
        "{job} · {} session(s) on refs/vitrify/work at {}",
        inputs.len(),
        work.get(..7).unwrap_or(&work)
    );

    // an interrupt stops every session; each keeps its work
    let cancels: Arc<Mutex<Vec<Cancel>>> = Arc::new(Mutex::new(Vec::new()));
    let watcher = {
        let (cancels, done_flag) = (Arc::clone(&cancels), Arc::clone(&done_flag));
        std::thread::spawn(move || {
            while !done_flag.load(Ordering::SeqCst) {
                if signals::pending().is_some() {
                    for c in cancels.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                        c.cancel();
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };
    // the sessions, side by side within run.workers
    let workers = settings.run.workers.max(1);
    let mut results: Vec<(Subject, Result<SessionResult, String>)> = Vec::new();
    for chunk in inputs.chunks(workers) {
        let base = ctx
            .lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .work
            .clone();
        let done: Vec<(Subject, Result<SessionResult, String>)> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .enumerate()
                .map(|(slot, (subject, repair))| {
                    let (ctx, tx, events, cancels) = (&ctx, tx.clone(), &events, &cancels);
                    let base = base.clone();
                    s.spawn(move || {
                        let input = SessionInput {
                            subject: subject.clone(),
                            role: Role::Repair,
                            n: 1,
                            slot,
                            base,
                            repair: Some(repair.clone()),
                            previous: None,
                            unlanded: Default::default(),
                            prio: Default::default(),
                        };
                        record(
                            events,
                            Event::Dispatched {
                                sdd: subject.sdd().to_string(),
                                unit: subject.unit_id().to_string(),
                                role: Role::Repair,
                                attempt: 1,
                            },
                        );
                        let cancel = Cancel::new();
                        cancels
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(cancel.clone());
                        let out = exec::session_job(ctx, &input, &cancel, &tx, slot as u64 + 1)
                            .map_err(|e| e.message);
                        (subject.clone(), out)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        results.extend(done);
        if signals::pending().is_some() {
            break;
        }
    }
    drop(tx);
    done_flag.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    let _ = std::fs::remove_dir_all(&scratch);

    // an error outranks a blocked session: its cause is the machine's
    let (mut blocked, mut errored) = (false, false);
    for (subject, out) in &results {
        match out {
            Ok(res) => {
                record_ended(&events, subject, res);
                blocked |= !matches!(res.end, SessionEnd::Done);
                print_report(subject, res);
            }
            Err(e) => {
                println!("{subject} (repair): error: {e}");
                errored = true;
            }
        }
    }
    let status = match (errored, blocked) {
        (true, _) => exit::ERROR,
        (false, true) => BLOCKED,
        (false, false) => exit::OK,
    };
    drop(events);
    let _ = collector.join();
    println!(
        "next: vitrify run --handoff tests what landed; relay any question to the human; logs: {}",
        dir.sessions_dir().display()
    );
    if signals::pending().is_some() {
        return Ok(exit::INTERRUPTED);
    }
    Ok(status)
}

/// Seeds this job's notes logs with those of the runs `jobs`, oldest
/// first, so its sessions read what the run's sessions noted.
fn copy_notes(root: &std::path::Path, jobs: &[String], to: &std::path::Path) {
    let dest = to.join("notes");
    for job in jobs {
        let from = RunDir::new(root, job).path().join("notes");
        let Ok(entries) = std::fs::read_dir(&from) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read(entry.path()) else {
                continue;
            };
            if std::fs::create_dir_all(&dest).is_err() {
                return;
            }
            let path = dest.join(entry.file_name());
            let mut all = std::fs::read(&path).unwrap_or_default();
            all.extend_from_slice(&text);
            let _ = std::fs::write(&path, all);
        }
    }
}

/// The newest handoff bundle of `slug` among the runs' records.
fn latest_bundle(root: &std::path::Path, slug: &str) -> Option<Bundle> {
    runs::list_runs(root)
        .ok()?
        .into_iter()
        .rev()
        .find_map(|job| Bundle::read(RunDir::new(root, &job).path(), slug))
}

/// A repair's input from a bundle: its failing steps, leads and sessions.
fn repair_input(bundle: Option<&Bundle>, hint: Option<String>) -> RepairInput {
    let Some(b) = bundle else {
        return RepairInput {
            hint,
            ..RepairInput::default()
        };
    };
    let kind = |name: &str| match name {
        "bootstrap" => StepKind::Bootstrap,
        "build" => StepKind::Build,
        "lint" => StepKind::Lint,
        "test" => StepKind::Test,
        _ => StepKind::Row,
    };
    RepairInput {
        steps: b
            .steps
            .iter()
            .map(|s| StepRecord {
                kind: kind(&s.name),
                name: s.name.clone(),
                command: s.command.clone(),
                row_units: Vec::new(),
                passed: false,
                exit: s.exit,
                millis: s.millis,
                log: PathBuf::from(&s.log),
                tail: s.tail.clone(),
                flaky: false,
            })
            .collect(),
        leads: b
            .leads
            .iter()
            .map(|l| {
                (
                    l.step.clone(),
                    l.units.iter().filter_map(|u| UnitRef::parse(u)).collect(),
                )
            })
            .collect(),
        cycle: 0,
        cycles: 0,
        earlier: b
            .sessions
            .iter()
            .map(|a| Attempt {
                diff: String::new(),
                ..a.clone()
            })
            .collect(),
        hint,
    }
}

fn record(events: &Mutex<EventLog>, event: Event) {
    let _ = events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .append(event);
}

/// The `session-ended` and `landed` events of a session.
fn record_ended(events: &Mutex<EventLog>, subject: &Subject, res: &SessionResult) {
    let report = res.report.clone().unwrap_or_default();
    if let Some(l) = &res.landed {
        record(
            events,
            Event::Landed {
                sdd: subject.sdd().to_string(),
                unit: subject.unit_id().to_string(),
                role: Role::Repair,
                attempt: 1,
                files: l.files.len() as u32,
                dropped: l.dropped.clone(),
                conflicts: l.conflicts.clone(),
                commands: res.commands.clone(),
            },
        );
    }
    let questions = match &res.end {
        SessionEnd::Questions { questions } => {
            questions.iter().map(|(u, q)| format!("{u}: {q}")).collect()
        }
        _ => Vec::new(),
    };
    record(
        events,
        Event::SessionEnded {
            sdd: subject.sdd().to_string(),
            unit: subject.unit_id().to_string(),
            role: Role::Repair,
            attempt: 1,
            outcome: res.end.word().to_string(),
            questions,
            environment: match &res.end {
                SessionEnd::Environment { cause } => Some(cause.clone()),
                _ => None,
            },
            elsewhere: match &res.end {
                SessionEnd::Elsewhere { cause } => Some(cause.clone()),
                _ => None,
            },
            decisions: report.decisions,
            problems: report.problems,
            notes: report.notes,
            closing: report.closing,
            cost_usd: res.cost_usd,
            millis: res.millis,
            checks: res.checks.clone(),
            commands: res.commands.clone(),
            refused: res.refused.clone(),
            kept: res.kept.clone(),
        },
    );
}

/// A session's report as `vitrify repair` prints it.
fn print_report(subject: &Subject, res: &SessionResult) {
    let outcome = match &res.end {
        SessionEnd::Done => "done".to_string(),
        SessionEnd::Questions { .. } => "blocked on questions".to_string(),
        SessionEnd::Environment { cause } => format!("blocked by the environment: {cause}"),
        SessionEnd::Elsewhere { cause } => format!("blocked: the fix lies elsewhere: {cause}"),
        SessionEnd::NoReport { cause } => format!("failed: {cause}"),
        SessionEnd::Cancelled => "cut off".to_string(),
    };
    println!("{subject} (repair): {outcome}");
    if let Some(l) = &res.landed {
        for f in &l.files {
            println!("  landed:   {f}");
        }
        for f in &l.dropped {
            println!("  dropped:  {f}");
        }
        for f in &l.conflicts {
            println!("  conflict: {f} (another landing changed it; not landed)");
        }
    }
    if let SessionEnd::Questions { questions } = &res.end {
        for (u, q) in questions {
            println!("  question: {u}: {q}");
        }
    }
    if let Some(r) = &res.report {
        if !r.notes.is_empty() {
            println!("  notes:    {}", r.notes);
        }
        for d in &r.decisions {
            println!("  decision: {d}");
        }
        for p in &r.problems {
            println!("  problem:  {p}");
        }
    }
    if let Some(k) = &res.kept {
        println!("  kept its work in {k}; the next repair of it starts from there");
    }
}
