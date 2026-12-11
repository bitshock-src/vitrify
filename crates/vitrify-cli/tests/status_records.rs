//! The run records: events, `run.json`, the report, the lock and retention.

use std::collections::BTreeMap;

use vitrify_cli::engine::events::{
    Event, EventLog, EventTail, Record, Role, format_stamp, format_utc, read_events,
};
use vitrify_cli::engine::lock::{RunLock, is_held};
use vitrify_cli::engine::record::{Recorder, RunInfo};
use vitrify_cli::engine::report::{
    Failures, Figures, FirstPass, Flaky, Outcome, Report, Reported, RoleLine, SddLine, Sessions,
    Verdict, WorkRef, duration,
};
use vitrify_cli::engine::runs::{self, KEEP_RUNS, RunDir};
use vitrify_cli::engine::snapshot::{
    FailingStep, Phase, ProcessGroup, RunState, SddStatus, SessionInFlight, Snapshot,
};

pub fn blocked_report() -> Report {
    Report {
        verdict: Verdict::Blocked,
        mode: "repair".into(),
        sdds: vec![
            SddLine {
                slug: "calc".into(),
                outcome: Outcome::Published {
                    commit: "a1b2c3d4e5f6".into(),
                    generated: 3,
                    repaired: 1,
                    test_passes: 2,
                },
            },
            SddLine {
                slug: "api".into(),
                outcome: Outcome::Published {
                    commit: "b2c3d4e5f6a1".into(),
                    generated: 0,
                    repaired: 0,
                    test_passes: 1,
                },
            },
            SddLine {
                slug: "web".into(),
                outcome: Outcome::Blocked {
                    detail: "U-004 asks Q-012: \"Is a refund in the original currency?\"".into(),
                    leads: vec!["U-004".into(), "calc:U-002".into()],
                    bundle: Some(".vitrify/runs/run-20261127T101500Z-p4242/handoff/web.md".into()),
                },
            },
            SddLine {
                slug: "docs".into(),
                outcome: Outcome::Clean,
            },
        ],
        flaky: vec![Flaky {
            sdd: "calc".into(),
            command: "pytest tests/test_io.py".into(),
        }],
        notes: vec![],
        work: Some(WorkRef {
            head: "c3d4e5f6a1b2".into(),
            base: "0123456789ab".into(),
        }),
        roles: vec![
            RoleLine {
                role: "generate".into(),
                model: "opus".into(),
                effort: "medium".into(),
                brief: "lean".into(),
                tools: vec!["files".into(), "check".into(), "agents".into()],
            },
            RoleLine {
                role: "repair".into(),
                model: "opus".into(),
                effort: "high".into(),
                brief: "lean".into(),
                tools: vec!["files".into(), "check".into(), "agents".into()],
            },
        ],
        figures: Figures {
            first_pass: FirstPass {
                tested: 2,
                passed_first: 1,
                generated_units: 3,
                needed_no_repair: 2,
            },
            failures: Failures {
                total: 1,
                by_path: 1,
                unplaced: 0,
                across_units: 0,
                repairs_fixed: 1,
                repairs: 1,
            },
            sessions: Sessions {
                total: 5,
                generate: 4,
                repair: 1,
                checks: 12,
                checks_refused: 2,
                checks_capped: 1,
                outside: 0,
            },
            reported: Reported {
                problems: 2,
                decisions: 7,
                questions: 1,
            },
            wall_seconds: 12 * 60 + 5,
            generate_seconds: 2 * 60 + 10,
            test_seconds: 9 * 60 + 10,
            repair_cycles: 1,
            cost_usd: Some(2.61),
        },
    }
}

pub fn complete_report() -> Report {
    Report {
        verdict: Verdict::Complete,
        mode: "repair".into(),
        work: None,
        roles: vec![],
        sdds: vec![
            SddLine {
                slug: "calculator-core".into(),
                outcome: Outcome::Published {
                    commit: "0123456789ab".into(),
                    generated: 2,
                    repaired: 0,
                    test_passes: 1,
                },
            },
            SddLine {
                slug: "docs".into(),
                outcome: Outcome::Clean,
            },
        ],
        flaky: vec![],
        notes: vec!["primary checkout left as it was: src/lib.rs has local changes".into()],
        figures: Figures {
            first_pass: FirstPass {
                tested: 1,
                passed_first: 1,
                generated_units: 2,
                needed_no_repair: 2,
            },
            failures: Failures::default(),
            sessions: Sessions {
                total: 2,
                generate: 2,
                repair: 0,
                checks: 0,
                checks_refused: 0,
                checks_capped: 0,
                outside: 1,
            },
            reported: Reported::default(),
            wall_seconds: 45,
            generate_seconds: 30,
            test_seconds: 3725,
            repair_cycles: 0,
            cost_usd: None,
        },
    }
}

pub fn info() -> RunInfo {
    RunInfo {
        base: "0123456789abcdef".into(),
        mainline: "main".into(),
        remote: Some("origin".into()),
        harness: "claude".into(),
        mode: "handoff".into(),
        roles: vec![],
        workers: 20,
        jobs: 8,
        sdds: BTreeMap::from([
            (
                "calc".to_string(),
                SddStatus {
                    phase: Phase::Generating,
                    passes: 0,
                },
            ),
            (
                "docs".to_string(),
                SddStatus {
                    phase: Phase::Clean,
                    passes: 0,
                },
            ),
        ]),
    }
}

#[test]
fn report_renders_the_blocked_run_of_the_plan() {
    let expected = "\
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  api    published  b2c3d4e  1 test pass
  web    blocked    U-004 asks Q-012: \"Is a refund in the original currency?\" · leads U-004, calc:U-002 · .vitrify/runs/run-20261127T101500Z-p4242/handoff/web.md
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
  work   refs/vitrify/work at c3d4e5f (kept)
first pass  1 of 2 tested SDDs passed their first test pass · 2 of 3 generated units needed no repair
failures    1: 1 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 1 of 1
sessions    5: 4 generate, 1 repair · checks 12 (2 refused, 1 capped) · commands outside vitrify check 0
reported    problems 2 · decisions 7 · questions 1
roles       generate opus/medium lean · repair opus/high lean
12m05s · generate 2m10s · test 9m10s · 1 repair cycle · $2.61
";
    assert_eq!(blocked_report().render(), expected);
    insta::assert_snapshot!("report_blocked", blocked_report().render());
}

#[test]
fn report_renders_a_complete_run_with_a_long_slug_and_no_cost() {
    insta::assert_snapshot!("report_complete", complete_report().render());
}

#[test]
fn durations_read_as_minutes_and_hours() {
    assert_eq!(duration(0), "0s");
    assert_eq!(duration(59), "59s");
    assert_eq!(duration(60), "1m00s");
    assert_eq!(duration(725), "12m05s");
    assert_eq!(duration(3725), "1h02m05s");
}

#[test]
fn utc_times_are_formatted_without_a_date_crate() {
    assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(format_utc(1_795_774_500), "2026-11-27T10:15:00Z");
    assert_eq!(format_stamp(1_795_774_500), "20261127T101500Z");
    assert_eq!(
        runs::job_id(1_795_774_500, 4242),
        "run-20261127T101500Z-p4242"
    );
}

fn sample_events() -> Vec<Event> {
    vec![
        Event::RunStarted {
            format: 2,
            job: "run-20261127T101500Z-p4242".into(),
            pid: 4242,
            base: "0123456789abcdef".into(),
            mainline: "main".into(),
            remote: None,
            harness: "claude".into(),
            mode: "repair".into(),
            roles: blocked_report().roles,
            workers: 20,
            jobs: 8,
        },
        Event::Dispatched {
            sdd: "calc".into(),
            unit: "U-004".into(),
            role: Role::Generate,
            attempt: 1,
        },
        Event::Landed {
            sdd: "calc".into(),
            unit: "U-004".into(),
            role: Role::Generate,
            attempt: 1,
            files: 2,
            dropped: vec!["tests/x.py".into()],
            conflicts: vec![],
            commands: vec!["pytest -q".into()],
        },
        Event::SessionFailed {
            sdd: "calc".into(),
            unit: "U-005".into(),
            role: Role::Generate,
            attempt: 1,
            cause: "no report".into(),
            log: Some("sessions/calc-U-005-1.out".into()),
            retry: true,
            stopped: Some("silent".into()),
            retry_after: None,
        },
        Event::Blocked {
            sdd: "web".into(),
            unit: Some("U-004".into()),
            cause: "asks Q-012".into(),
        },
        Event::TestStarted {
            sdd: "calc".into(),
            pass: 1,
        },
        Event::Step {
            sdd: "calc".into(),
            pass: 1,
            step: "test".into(),
            command: "pytest -q".into(),
            exit: 1,
            millis: 1500,
            log: Some("tests/calc/1/test.log".into()),
            flaky: false,
        },
        Event::TestFinished {
            sdd: "calc".into(),
            pass: 1,
            passed: false,
            first_pass: true,
            millis: 2000,
            cancelled: false,
        },
        Event::Attributed {
            sdd: "calc".into(),
            step: "test".into(),
            units: vec!["calc:U-004".into()],
            across_units: true,
        },
        Event::Dispatched {
            sdd: "calc".into(),
            unit: String::new(),
            role: Role::Repair,
            attempt: 1,
        },
        Event::Published {
            sdd: "calc".into(),
            commit: "a1b2c3d4e5f6".into(),
            generated: vec!["U-004".into()],
            repaired: vec![],
            hand_fixed: vec!["U-005".into()],
            test_passes: 2,
            behind: None,
        },
        Event::RunEnded {
            state: RunState::Blocked,
            exit: 2,
            figures: Some(blocked_report().figures),
        },
    ]
}

#[test]
fn events_round_trip_one_object_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut log = EventLog::open(&path).unwrap();
    for event in sample_events() {
        log.append(event).unwrap();
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 12);
    assert!(text.lines().all(|l| l.starts_with("{\"ts\":\"")));
    let kinds: Vec<String> = text
        .lines()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            v["event"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "run-started",
            "dispatched",
            "landed",
            "session-failed",
            "blocked",
            "test-started",
            "step",
            "test-finished",
            "attributed",
            "dispatched",
            "published",
            "run-ended"
        ]
    );
    let back: Vec<Event> = read_events(&path)
        .unwrap()
        .into_iter()
        .map(|r| r.event)
        .collect();
    assert_eq!(back, sample_events());
}

#[test]
fn a_torn_last_line_is_ignored_and_finished_later() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut log = EventLog::open(&path).unwrap();
    log.append(Event::TestStarted {
        sdd: "calc".into(),
        pass: 1,
    })
    .unwrap();
    let whole = serde_json::to_string(&Record {
        ts: "2026-11-27T10:15:00Z".into(),
        event: Event::TestStarted {
            sdd: "api".into(),
            pass: 1,
        },
    })
    .unwrap();
    let (head, rest) = whole.split_at(whole.len() / 2);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    use std::io::Write;
    file.write_all(head.as_bytes()).unwrap();

    assert_eq!(read_events(&path).unwrap().len(), 1);
    let mut tail = EventTail::new(&path);
    assert_eq!(tail.poll().unwrap().len(), 1);
    assert!(tail.poll().unwrap().is_empty());

    file.write_all(rest.as_bytes()).unwrap();
    file.write_all(b"\n").unwrap();
    let more = tail.poll().unwrap();
    assert_eq!(more.len(), 1);
    assert_eq!(more[0].ts, "2026-11-27T10:15:00Z");
    assert_eq!(read_events(&path).unwrap().len(), 2);
}

#[test]
fn a_missing_events_file_has_no_events() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        read_events(&dir.path().join("none.jsonl"))
            .unwrap()
            .is_empty()
    );
}

fn snapshot() -> Snapshot {
    Snapshot {
        format: 2,
        job: "run-20261127T101500Z-p4242".into(),
        pid: 4242,
        process_groups: vec![ProcessGroup {
            pgid: 4300,
            label: "generate calc:U-004".into(),
        }],
        started: "2026-11-27T10:15:00Z".into(),
        ended: None,
        state: RunState::Running,
        exit: None,
        mode: "repair".into(),
        mainline: "main".into(),
        remote: None,
        harness: "claude".into(),
        roles: vec![],
        workers: 20,
        jobs: 8,
        sdds: info().sdds,
        sessions: vec![SessionInFlight {
            sdd: "calc".into(),
            unit: "U-004".into(),
            role: Role::Generate,
            attempt: 1,
            since: "2026-11-27T10:15:02Z".into(),
        }],
        failing: vec![FailingStep {
            sdd: "calc".into(),
            step: "test".into(),
            command: "pytest -q".into(),
            log: ".vitrify/runs/x/tests/calc/1/test.log".into(),
        }],
        handoff: BTreeMap::new(),
        work: None,
        report: None,
    }
}

#[test]
fn run_json_is_deterministic_and_round_trips() {
    let snap = snapshot();
    assert_eq!(snap.to_json().unwrap(), snap.to_json().unwrap());
    insta::assert_snapshot!("run_json_running", snap.to_json().unwrap());
    let mut ended = snap.clone();
    ended.state = RunState::Blocked;
    ended.exit = Some(2);
    ended.report = Some(blocked_report());
    let back: Snapshot = serde_json::from_str(&ended.to_json().unwrap()).unwrap();
    assert_eq!(back, ended);
}

#[test]
fn run_json_is_rewritten_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.json");
    let mut snap = snapshot();
    snap.write(&path).unwrap();

    let reader_path = path.clone();
    let reader = std::thread::spawn(move || {
        // every read sees a whole snapshot, old or new
        let mut seen = 0;
        while seen < 300 {
            let snap = Snapshot::read(&reader_path).unwrap();
            assert_eq!(snap.job, "run-20261127T101500Z-p4242");
            seen += 1;
        }
    });
    for i in 0..300 {
        snap.workers = i;
        snap.write(&path).unwrap();
    }
    reader.join().unwrap();
    assert_eq!(Snapshot::read(&path).unwrap().workers, 299);
    assert!(!dir.path().join("run.json.tmp").exists());
}

#[test]
fn the_lock_admits_one_run() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!is_held(dir.path()));
    let lock = RunLock::acquire(dir.path()).unwrap();
    assert!(is_held(dir.path()));
    let err = RunLock::acquire(dir.path()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "error: a run is in progress → vitrify status"
    );
    drop(lock);
    assert!(!is_held(dir.path()));
    drop(RunLock::acquire(dir.path()).unwrap());
}

#[test]
fn the_vitrify_directory_ignores_itself_but_a_repository_config() {
    let dir = tempfile::tempdir().unwrap();
    let _lock = RunLock::acquire(dir.path()).unwrap();
    let ignore = std::fs::read_to_string(dir.path().join(".vitrify/.gitignore")).unwrap();
    assert_eq!(ignore, "*\n!config.toml\n");
}

#[test]
fn retention_keeps_the_last_twenty_runs_and_never_the_current_one_away() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..25u64 {
        RunDir::create(root, &runs::job_id(1_795_774_500 + i * 60, 100)).unwrap();
    }
    assert_eq!(runs::list_runs(root).unwrap().len(), 25);
    let removed = runs::prune(root, "none").unwrap();
    assert_eq!(removed.len(), 5);
    let left = runs::list_runs(root).unwrap();
    assert_eq!(left.len(), KEEP_RUNS);
    assert_eq!(left[0], runs::job_id(1_795_774_500 + 5 * 60, 100));

    // the current run survives even when it sorts oldest
    let oldest = left[0].clone();
    RunDir::create(root, &runs::job_id(1_795_774_500 + 30 * 60, 100)).unwrap();
    let removed = runs::prune(root, &oldest).unwrap();
    assert_eq!(removed.len(), 1);
    let left = runs::list_runs(root).unwrap();
    assert_eq!(left.len(), KEEP_RUNS);
    assert!(left.contains(&oldest));
    assert!(!left.contains(&runs::job_id(1_795_774_500 + 6 * 60, 100)));
}

#[test]
fn runs_in_one_second_are_ordered_by_pid_as_a_number() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let secs = 1_795_774_500;
    for (at, pid) in [(secs, 1000), (secs, 999), (secs - 1, 5000), (secs + 1, 7)] {
        RunDir::create(root, &runs::job_id(at, pid)).unwrap();
    }
    let order = runs::list_runs(root).unwrap();
    assert_eq!(
        order,
        [
            runs::job_id(secs - 1, 5000),
            runs::job_id(secs, 999),
            runs::job_id(secs, 1000),
            runs::job_id(secs + 1, 7),
        ]
    );
    let latest = runs::latest_run(root).unwrap().unwrap();
    assert_eq!(latest.job(), runs::job_id(secs + 1, 7));
    std::fs::remove_dir_all(latest.path()).unwrap();
    let latest = runs::latest_run(root).unwrap().unwrap();
    assert_eq!(latest.job(), runs::job_id(secs, 1000), "not p999");
}

#[test]
fn run_directory_paths() {
    let dir = tempfile::tempdir().unwrap();
    let run = RunDir::create(dir.path(), "run-20261127T101500Z-p4242").unwrap();
    let base = dir.path().join(".vitrify/runs/run-20261127T101500Z-p4242");
    assert_eq!(run.events(), base.join("events.jsonl"));
    assert_eq!(run.snapshot(), base.join("run.json"));
    assert_eq!(run.report(), base.join("report.txt"));
    assert_eq!(
        run.session_file("calc", "U-004", 2, "prompt"),
        base.join("sessions/calc-U-004-2.prompt")
    );
    let log = run.test_log("calc", 3, "row pytest/x").unwrap();
    assert_eq!(log, base.join("tests/calc/3/row_pytest_x.log"));
    assert!(log.parent().unwrap().is_dir());
}

#[test]
fn a_recorder_writes_the_whole_record_of_a_run() {
    let dir = tempfile::tempdir().unwrap();
    let lock = RunLock::acquire(dir.path()).unwrap();
    let mut rec = Recorder::start(dir.path(), info()).unwrap();
    let job = rec.job().to_string();
    assert!(job.starts_with("run-") && job.ends_with(&format!("-p{}", std::process::id())));

    rec.emit(Event::Dispatched {
        sdd: "calc".into(),
        unit: "U-004".into(),
        role: Role::Generate,
        attempt: 1,
    })
    .unwrap();
    rec.update(|s| {
        s.sdds.get_mut("calc").unwrap().phase = Phase::Testing;
        s.sdds.get_mut("calc").unwrap().passes = 1;
    })
    .unwrap();
    let on_disk = Snapshot::read(&rec.dir().snapshot()).unwrap();
    assert_eq!(on_disk.state, RunState::Running);
    assert_eq!(on_disk.sdds["calc"].phase, Phase::Testing);

    let report = blocked_report();
    let events_path = rec.dir().events();
    let report_path = rec.dir().report();
    let snapshot_path = rec.dir().snapshot();
    let exit = rec.finish(RunState::Blocked, Some(report.clone())).unwrap();
    assert_eq!(exit, 2);
    drop(lock);

    let events = read_events(&events_path).unwrap();
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0].event, Event::RunStarted { .. }));
    let Event::RunEnded {
        state,
        exit,
        figures,
    } = &events[2].event
    else {
        panic!("the last event is run-ended");
    };
    assert_eq!((*state, *exit), (RunState::Blocked, 2));
    assert_eq!(figures.as_ref(), Some(&report.figures));
    assert_eq!(
        std::fs::read_to_string(report_path).unwrap(),
        report.render()
    );
    let snap = Snapshot::read(&snapshot_path).unwrap();
    assert_eq!(snap.state, RunState::Blocked);
    assert_eq!(snap.exit, Some(2));
    assert!(snap.ended.is_some());
    assert_eq!(snap.report, Some(report));
}

#[test]
fn exit_statuses_follow_the_state() {
    assert_eq!(RunState::Running.exit_status(), None);
    assert_eq!(RunState::Complete.exit_status(), Some(0));
    assert_eq!(RunState::Blocked.exit_status(), Some(2));
    assert_eq!(RunState::Interrupted.exit_status(), Some(130));
    assert_eq!(RunState::Failed.exit_status(), Some(1));
}
