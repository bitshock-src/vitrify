//! `vitrify status`: no run, a running run, a finished run, a dead run, and
//! `--follow` on a run that is still appending events.

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command as Std, Stdio};
use std::time::Duration;

use assert_cmd::Command;
use vitrify_cli::engine::events::{Event, Role};
use vitrify_cli::engine::lock::RunLock;
use vitrify_cli::engine::record::{Recorder, RunInfo};
use vitrify_cli::engine::report::{Figures, Outcome, Report, SddLine, Verdict};
use vitrify_cli::engine::snapshot::{
    FailingStep, Phase, ProcessGroup, RunState, SddStatus, SessionInFlight,
};

struct Repo {
    repo: tempfile::TempDir,
    home: tempfile::TempDir,
}

fn repo() -> Repo {
    let repo = tempfile::tempdir().unwrap();
    let ok = Std::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    assert!(ok.success());
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("config.toml"), "schema = 3\n").unwrap();
    Repo { repo, home }
}

impl Repo {
    fn root(&self) -> &Path {
        self.repo.path()
    }

    fn status(&self, args: &[&str]) -> Command {
        let mut cmd = Command::cargo_bin("vitrify").unwrap();
        cmd.current_dir(self.root())
            .env("VITRIFY_HOME", self.home.path())
            .arg("status")
            .args(args)
            .timeout(Duration::from_secs(30));
        cmd
    }
}

fn info() -> RunInfo {
    RunInfo {
        base: "0123456789abcdef".into(),
        mainline: "main".into(),
        remote: None,
        harness: "claude".into(),
        mode: "repair".into(),
        roles: vec![],
        workers: 4,
        jobs: 2,
        sdds: BTreeMap::from([
            (
                "calc".to_string(),
                SddStatus {
                    phase: Phase::Testing,
                    passes: 1,
                },
            ),
            (
                "api".to_string(),
                SddStatus {
                    phase: Phase::Waiting,
                    passes: 0,
                },
            ),
        ]),
    }
}

fn report(verdict: Verdict) -> Report {
    Report {
        verdict,
        mode: "repair".into(),
        work: None,
        roles: vec![],
        sdds: vec![SddLine {
            slug: "calc".into(),
            outcome: Outcome::Published {
                commit: "a1b2c3d4e5f6".into(),
                generated: 1,
                repaired: 0,
                test_passes: 1,
            },
        }],
        flaky: vec![],
        notes: vec![],
        figures: Figures::default(),
    }
}

fn dispatched(unit: &str) -> Event {
    Event::Dispatched {
        sdd: "calc".into(),
        unit: unit.into(),
        role: Role::Generate,
        attempt: 1,
    }
}

#[test]
fn no_run_yet() {
    let r = repo();
    r.status(&[])
        .assert()
        .success()
        .stdout("no run yet → vitrify run\n");
    r.status(&["--json"]).assert().success().stdout("null\n");
    r.status(&["--follow"])
        .assert()
        .success()
        .stdout("no run yet → vitrify run\n");
}

#[test]
fn a_running_run_shows_phases_sessions_and_failing_steps() {
    let r = repo();
    let _lock = RunLock::acquire(r.root()).unwrap();
    let mut rec = Recorder::start(r.root(), info()).unwrap();
    rec.update(|s| {
        s.sessions.push(SessionInFlight {
            sdd: "calc".into(),
            unit: "U-004".into(),
            role: Role::Repair,
            attempt: 2,
            since: "2026-11-27T10:15:02Z".into(),
        });
        s.failing.push(FailingStep {
            sdd: "calc".into(),
            step: "test".into(),
            command: "pytest -q".into(),
            log: ".vitrify/runs/x/tests/calc/1/test.log".into(),
        });
    })
    .unwrap();

    let out = r.status(&[]).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(
        text.starts_with(&format!("{}  running\n", rec.job())),
        "{text}"
    );
    for want in [
        "  api   waiting     0 test passes\n",
        "  calc  testing     1 test pass\n",
        "sessions in flight\n  calc:U-004  repair  attempt 2  since 2026-11-27T10:15:02Z\n",
        "failing steps\n  calc  test  `pytest -q`  log .vitrify/runs/x/tests/calc/1/test.log\n",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
    assert!(!text.contains("dead"));

    // --json is run.json as it is on disk
    let on_disk = std::fs::read_to_string(rec.dir().snapshot()).unwrap();
    r.status(&["--json"]).assert().success().stdout(on_disk);
}

#[test]
fn a_repair_of_a_whole_sdd_shows_as_its_sdd_with_its_quiet_time_and_bundles_so_far() {
    let r = repo();
    let _lock = RunLock::acquire(r.root()).unwrap();
    let mut rec = Recorder::start(r.root(), info()).unwrap();
    rec.update(|s| {
        s.sessions.push(SessionInFlight {
            sdd: "calc".into(),
            unit: String::new(),
            role: Role::Repair,
            attempt: 1,
            since: "2026-11-27T10:15:02Z".into(),
        });
        s.handoff
            .insert("api".into(), ".vitrify/runs/x/handoff/api.md".into());
    })
    .unwrap();
    // its log is named for the SDD's repair
    let log = rec.dir().session_file("calc", "repair", 1, "out");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "{}\n").unwrap();

    let out = r.status(&[]).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains(" · mode repair\n"), "{text}");
    assert!(
        text.contains("  calc  repair  attempt 1  since 2026-11-27T10:15:02Z  quiet "),
        "{text}"
    );
    assert!(
        text.contains("handoff bundles\n  api  .vitrify/runs/x/handoff/api.md\n"),
        "{text}"
    );
}

#[test]
fn a_finished_run_prints_its_report_again() {
    let r = repo();
    let rec = Recorder::start(r.root(), info()).unwrap();
    let report = report(Verdict::Complete);
    rec.finish(RunState::Complete, Some(report.clone()))
        .unwrap();

    let out = r.status(&[]).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("  (exit 0)\n"), "{text}");
    assert!(text.ends_with(&format!("\n{}", report.render())), "{text}");
    assert!(!text.contains("dead"));

    let json = r.status(&["--json"]).assert().success();
    let value: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
    assert_eq!(value["state"], "complete");
    assert_eq!(value["report"]["verdict"], "complete");
}

#[test]
fn status_reports_the_newest_run() {
    let r = repo();
    // an older directory sorts before every real job id
    std::fs::create_dir_all(r.root().join(".vitrify/runs/run-19990101T000000Z-p1")).unwrap();
    let rec = Recorder::start(r.root(), info()).unwrap();
    let job = rec.job().to_string();
    rec.finish(RunState::Complete, Some(report(Verdict::Complete)))
        .unwrap();
    r.status(&[])
        .assert()
        .success()
        .stdout(predicates::str::starts_with(job));
}

#[test]
fn follow_exits_with_the_exit_status_of_an_ended_run() {
    for (state, code) in [
        (RunState::Complete, 0),
        (RunState::Blocked, 2),
        (RunState::Interrupted, 130),
        (RunState::Failed, 1),
    ] {
        let r = repo();
        let mut rec = Recorder::start(r.root(), info()).unwrap();
        rec.emit(dispatched("U-001")).unwrap();
        rec.finish(state, Some(report(Verdict::of(state)))).unwrap();
        let out = r.status(&["--follow"]).assert().code(code);
        let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        // the report follows the events, its first line naming how the run ended
        let first = match state {
            RunState::Complete => "Complete.",
            RunState::Blocked => "Blocked.",
            RunState::Interrupted => "Interrupted.",
            _ => "Failed.",
        };
        assert!(text.contains(&format!("\n{first}\n")), "{text}");
        assert!(text.contains("run-started"), "{text}");
        assert!(text.contains("dispatched calc:U-001 generate 1"), "{text}");
        assert!(
            text.contains(&format!("run-ended {} · exit {code}", state.as_str())),
            "{text}"
        );
    }
}

#[test]
fn follow_prints_events_as_a_run_appends_them() {
    let r = repo();
    let lock = RunLock::acquire(r.root()).unwrap();
    let mut rec = Recorder::start(r.root(), info()).unwrap();
    let writer = std::thread::spawn(move || {
        let _lock = lock;
        for unit in ["U-001", "U-002", "U-003"] {
            std::thread::sleep(Duration::from_millis(250));
            rec.emit(dispatched(unit)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(250));
        rec.finish(RunState::Blocked, Some(report(Verdict::Blocked)))
            .unwrap();
    });

    let out = r.status(&["--follow"]).assert().code(2);
    writer.join().unwrap();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].contains("run-started"), "{text}");
    for (i, unit) in ["U-001", "U-002", "U-003"].iter().enumerate() {
        assert!(
            lines[i + 1].contains(&format!("dispatched calc:{unit} generate 1")),
            "{text}"
        );
    }
    assert!(lines[4].contains("run-ended blocked · exit 2"), "{text}");
    assert_eq!(lines[5], "Blocked.");
}

/// A recorded run with no lock holder, whose record says it is running and
/// lists the given process groups.
fn dead_run(r: &Repo, groups: Vec<ProcessGroup>) -> String {
    let mut rec = Recorder::start(r.root(), info()).unwrap();
    rec.emit(dispatched("U-004")).unwrap();
    rec.update(|s| s.process_groups = groups).unwrap();
    rec.job().to_string()
}

#[test]
fn a_dead_run_is_named_and_its_live_process_groups_get_a_kill_command() {
    let r = repo();
    // a process group that is alive, and one that is not
    let mut child = Std::new("sleep")
        .arg("60")
        .process_group(0)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let live = child.id() as i32;
    let job = dead_run(
        &r,
        vec![
            ProcessGroup {
                pgid: live,
                label: "generate calc:U-004".into(),
            },
            ProcessGroup {
                pgid: 2_147_000_000,
                label: "test api".into(),
            },
        ],
    );

    let out = r.status(&[]).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.starts_with(&format!("{job}  dead\n")), "{text}");
    assert!(
        text.contains(&format!("{job} is dead: its record says it was running")),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "  process group {live} is still alive (generate calc:U-004) → kill -TERM -- -{live}\n"
        )),
        "{text}"
    );
    assert!(!text.contains("2147000000"), "{text}");

    // --follow on a dead run prints what it recorded and exits 1
    let out = r.status(&["--follow"]).assert().code(1);
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("dispatched calc:U-004"), "{text}");
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("is dead"), "{err}");

    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn a_run_that_holds_its_lock_is_not_dead() {
    let r = repo();
    let _lock = RunLock::acquire(r.root()).unwrap();
    dead_run(&r, vec![]);
    let out = r.status(&[]).assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(!text.contains("dead"), "{text}");
    assert!(text.contains("  running\n"), "{text}");
}
