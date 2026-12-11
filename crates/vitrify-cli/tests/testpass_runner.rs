//! The test pass runner over plain plans: small shell commands in a temp dir.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use vitrify_cli::engine::job::{Cancel, Msg, Prio, StepKind, StepRecord, TestInput, TestResult};
use vitrify_cli::engine::pool::CommandPool;
use vitrify_cli::engine::test::{PassDirs, Row, TestPlan, run_plan};

struct Fx {
    _tmp: tempfile::TempDir,
    dirs: PassDirs,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let checkout = tmp.path().join("co");
    std::fs::create_dir_all(&checkout).unwrap();
    let dirs = PassDirs {
        checkout,
        logs: PassDirs::logs_in(&tmp.path().join("run"), "calc", 1),
        scratch: tmp.path().join("tmp"),
    };
    Fx { _tmp: tmp, dirs }
}

fn input() -> TestInput {
    TestInput {
        sdd: "calc".into(),
        pass: 1,
        commit: "c0ffee".into(),
        key: "k1".into(),
        dirty: BTreeSet::new(),
        prio: Prio::default(),
    }
}

fn row(k: usize, command: &str, units: &[&str]) -> Row {
    Row {
        name: format!("row-{k}"),
        command: command.into(),
        units: units.iter().map(|u| u.to_string()).collect(),
    }
}

fn run(fx: &Fx, plan: &TestPlan, pool: usize) -> (TestResult, Vec<Msg>) {
    let (tx, rx) = mpsc::channel();
    let r = run_plan(
        plan,
        &input(),
        &fx.dirs,
        &CommandPool::new(pool),
        &Cancel::new(),
        &tx,
        7,
    );
    drop(tx);
    (r, rx.into_iter().collect())
}

fn names(steps: &[StepRecord]) -> Vec<&str> {
    steps.iter().map(|s| s.name.as_str()).collect()
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// Appends `name` to `order` in the checkout.
fn mark(name: &str) -> Option<String> {
    Some(format!("echo {name} >> order"))
}

#[test]
fn a_pass_runs_bootstrap_build_lint_rows_test_and_passes() {
    let fx = fx();
    let plan = TestPlan {
        bootstrap: mark("bootstrap"),
        build: mark("build"),
        lint: mark("lint"),
        test: mark("test"),
        rows: vec![row(1, "echo row-1 >> order", &["U-001"])],
    };
    let (r, msgs) = run(&fx, &plan, 4);
    assert!(r.passed && !r.cancelled);
    assert_eq!(r.commit, "c0ffee");
    assert_eq!(r.key, "k1");
    assert_eq!(
        names(&r.steps),
        ["bootstrap", "build", "lint", "row-1", "test"]
    );
    let kinds: Vec<StepKind> = r.steps.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Bootstrap,
            StepKind::Build,
            StepKind::Lint,
            StepKind::Row,
            StepKind::Test
        ]
    );
    assert_eq!(r.steps[3].row_units, ["U-001"]);
    let order = read(&fx.dirs.checkout.join("order"));
    let order: Vec<&str> = order.lines().collect();
    assert_eq!(&order[..2], ["bootstrap", "build"]);
    let at = |n| order.iter().position(|o| *o == n).unwrap();
    assert!(at("lint") < at("test"));
    for s in &r.steps {
        assert!(s.passed && s.exit == 0 && s.tail.is_empty() && !s.flaky);
        assert_eq!(s.log, fx.dirs.logs.join(format!("{}.log", s.name)));
        assert!(s.log.exists());
    }
    // one Step per step, one Group start and end per command
    let steps = msgs
        .iter()
        .filter(|m| matches!(m, Msg::Step { .. }))
        .count();
    let groups: Vec<(bool, &str)> = msgs
        .iter()
        .filter_map(|m| match m {
            Msg::Group {
                job: 7,
                alive,
                label,
                ..
            } => Some((*alive, label.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(steps, 5);
    assert_eq!(groups.len(), 10);
    assert!(groups.contains(&(true, "test calc row-1")));
    assert!(groups.contains(&(false, "test calc build")));
    // the group starts, ends, then the step is reported
    match &msgs[2] {
        Msg::Step {
            job,
            sdd,
            pass,
            step,
        } => {
            assert_eq!(
                (*job, sdd.as_str(), *pass, step.name.as_str()),
                (7, "calc", 1, "bootstrap")
            );
        }
        other => panic!("expected the bootstrap step, got {other:?}"),
    }
}

#[test]
fn commands_set_to_none_are_skipped() {
    let fx = fx();
    let plan = TestPlan {
        test: mark("test"),
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 1);
    assert!(r.passed);
    assert_eq!(names(&r.steps), ["test"]);
    let (r, _) = run(&fx, &TestPlan::default(), 1);
    assert!(r.passed && r.steps.is_empty());
}

#[test]
fn a_build_failure_runs_lint_and_ends_the_pass() {
    let fx = fx();
    let plan = TestPlan {
        bootstrap: mark("bootstrap"),
        build: Some("echo broken; exit 3".into()),
        lint: mark("lint"),
        test: mark("test"),
        rows: vec![row(1, "echo row-1 >> order", &["U-001"])],
    };
    let (r, _) = run(&fx, &plan, 4);
    assert!(!r.passed && !r.cancelled);
    // Lint still runs, since its output often names the cause; Test and
    // the rows need a build
    assert_eq!(names(&r.steps), ["bootstrap", "build", "lint"]);
    assert_eq!(r.steps[1].exit, 3);
    assert_eq!(r.steps[1].tail, "broken");
    assert_eq!(read(&fx.dirs.checkout.join("order")), "bootstrap\nlint\n");
}

#[test]
fn a_bootstrap_failure_ends_the_pass_before_build() {
    let fx = fx();
    let plan = TestPlan {
        bootstrap: Some("exit 1".into()),
        build: mark("build"),
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 1);
    assert!(!r.passed);
    assert_eq!(names(&r.steps), ["bootstrap"]);
    assert!(!fx.dirs.checkout.join("order").exists());
}

#[test]
fn failures_from_lint_on_do_not_end_the_pass() {
    let fx = fx();
    let plan = TestPlan {
        lint: Some("echo lint failed; exit 1".into()),
        test: Some("echo test failed >&2; exit 2".into()),
        rows: vec![
            row(1, "exit 4", &["U-001"]),
            row(2, "echo row-2 >> order", &["U-002", "U-003"]),
        ],
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 1);
    assert!(!r.passed);
    assert_eq!(names(&r.steps), ["lint", "row-1", "row-2", "test"]);
    let passed: Vec<bool> = r.steps.iter().map(|s| s.passed).collect();
    assert_eq!(passed, [false, false, true, false]);
    assert_eq!(r.steps[0].tail, "lint failed");
    assert_eq!(r.steps[3].tail, "test failed");
    assert_eq!(r.steps[3].exit, 2);
    assert_eq!(r.steps[1].exit, 4);
}

#[test]
fn a_failing_step_keeps_the_last_200_lines_of_its_log() {
    let fx = fx();
    let plan = TestPlan {
        test: Some("seq 1 300; exit 5".into()),
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 1);
    let s = &r.steps[0];
    assert!(!s.passed);
    let lines: Vec<&str> = s.tail.lines().collect();
    assert_eq!(lines.len(), 200);
    assert_eq!(lines[0], "101");
    assert_eq!(lines[199], "300");
    assert_eq!(read(&s.log).lines().count(), 300);
}

/// Each row appends `+` when it starts and `-` when it ends; the most
/// running at once is the highest running count.
fn most_at_once(trace: &str) -> usize {
    let (mut now, mut most) = (0usize, 0usize);
    for c in trace.chars() {
        match c {
            '+' => {
                now += 1;
                most = most.max(now);
            }
            '-' => now -= 1,
            _ => {}
        }
    }
    most
}

#[test]
fn rows_run_side_by_side_bounded_by_the_pool() {
    let fx = fx();
    let command = "printf + >> trace; sleep 0.3; printf - >> trace";
    let plan = TestPlan {
        rows: (1..=4).map(|k| row(k, command, &["U-001"])).collect(),
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 2);
    assert!(r.passed);
    assert_eq!(most_at_once(&read(&fx.dirs.checkout.join("trace"))), 2);
    assert_eq!(names(&r.steps), ["row-1", "row-2", "row-3", "row-4"]);
}

#[test]
fn lint_and_test_run_one_at_a_time() {
    let fx = fx();
    let command = Some("printf + >> trace; sleep 0.2; printf - >> trace".to_string());
    let plan = TestPlan {
        bootstrap: command.clone(),
        build: command.clone(),
        lint: command.clone(),
        test: command,
        rows: Vec::new(),
    };
    let (r, _) = run(&fx, &plan, 4);
    assert!(r.passed);
    assert_eq!(most_at_once(&read(&fx.dirs.checkout.join("trace"))), 1);
}

#[test]
fn a_row_that_fails_beside_others_and_passes_alone_is_flaky() {
    let fx = fx();
    // row-2 waits until row-1 holds the lock, then fails to take it; alone,
    // with row-1 done, it takes it
    let plan = TestPlan {
        rows: vec![
            row(
                1,
                "mkdir lock && touch held && sleep 1 && rmdir lock",
                &["U-001"],
            ),
            row(
                2,
                "until [ -e held ]; do sleep 0.01; done; mkdir lock && rmdir lock",
                &["U-002"],
            ),
            row(3, "exit 1", &["U-003"]),
        ],
        ..TestPlan::default()
    };
    let (r, msgs) = run(&fx, &plan, 4);
    assert!(!r.passed, "row-3 fails alone too");
    assert_eq!(names(&r.steps), ["row-1", "row-2", "row-3"]);
    let s = &r.steps[1];
    assert!(s.passed && s.flaky);
    assert_eq!(s.log, fx.dirs.logs.join("row-2-alone.log"));
    assert!(fx.dirs.logs.join("row-2.log").exists());
    let s = &r.steps[2];
    assert!(!s.passed && !s.flaky);
    assert_eq!(s.log, fx.dirs.logs.join("row-3-alone.log"));
    assert!(r.steps[0].passed && !r.steps[0].flaky);
    // both runs of row-2 were reported
    let row2 = msgs
        .iter()
        .filter(|m| matches!(m, Msg::Step { step, .. } if step.name == "row-2"))
        .count();
    assert_eq!(row2, 2);
}

#[test]
fn a_row_that_fails_alone_is_not_run_again() {
    let fx = fx();
    let plan = TestPlan {
        rows: vec![row(1, "exit 1", &["U-001"])],
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 4);
    assert!(!r.passed);
    assert_eq!(r.steps[0].log, fx.dirs.logs.join("row-1.log"));
    assert!(!fx.dirs.logs.join("row-1-alone.log").exists());
}

fn wait_for(rx: &Receiver<Msg>, pred: impl Fn(&Msg) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        if let Ok(m) = rx.recv_timeout(Duration::from_millis(50))
            && pred(&m)
        {
            return;
        }
    }
    panic!("no such message");
}

#[test]
fn a_cancel_stops_the_pass_mid_way() {
    let fx = fx();
    let plan = TestPlan {
        build: mark("build"),
        lint: Some("sleep 30".into()),
        test: mark("test"),
        rows: vec![
            row(1, "sleep 30", &["U-001"]),
            row(2, "sleep 30", &["U-002"]),
        ],
        ..TestPlan::default()
    };
    let (tx, rx) = mpsc::channel();
    let cancel = Cancel::new();
    let started = Instant::now();
    let r = std::thread::scope(|s| {
        let pass = s.spawn(|| {
            // two tokens: Lint and one row run, the other row waits
            run_plan(
                &plan,
                &input(),
                &fx.dirs,
                &CommandPool::new(2),
                &cancel,
                &tx,
                1,
            )
        });
        wait_for(
            &rx,
            |m| matches!(m, Msg::Step { step, .. } if step.name == "build"),
        );
        std::thread::sleep(Duration::from_millis(200));
        cancel.cancel();
        pass.join().unwrap()
    });
    assert!(r.cancelled && !r.passed);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(r.steps[0].name, "build");
    assert!(r.steps[1..].iter().all(|s| !s.passed && s.exit == -1));
    assert!(!names(&r.steps).contains(&"test"));
    // the killed steps were not reported as results
    let reported: Vec<String> = rx
        .try_iter()
        .filter_map(|m| match m {
            Msg::Step { step, .. } => Some(step.name),
            _ => None,
        })
        .collect();
    assert!(reported.is_empty(), "{reported:?}");
}

#[test]
fn a_pass_cancelled_before_it_starts_runs_nothing() {
    let fx = fx();
    let plan = TestPlan {
        build: mark("build"),
        ..TestPlan::default()
    };
    let (tx, _rx) = mpsc::channel();
    let cancel = Cancel::new();
    cancel.cancel();
    let r = run_plan(
        &plan,
        &input(),
        &fx.dirs,
        &CommandPool::new(1),
        &cancel,
        &tx,
        1,
    );
    assert!(r.cancelled && !r.passed && r.steps.is_empty());
    assert!(!fx.dirs.checkout.join("order").exists());
}

#[test]
fn each_command_gets_its_own_tmpdir() {
    let fx = fx();
    let plan = TestPlan {
        rows: (1..=3)
            .map(|k| row(k, "echo \"$TMPDIR\" >> tmps; sleep 0.1", &["U-001"]))
            .collect(),
        ..TestPlan::default()
    };
    let (r, _) = run(&fx, &plan, 3);
    assert!(r.passed);
    let tmps: BTreeSet<String> = read(&fx.dirs.checkout.join("tmps"))
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(tmps.len(), 3);
    assert!(
        tmps.iter()
            .all(|t| Path::new(t).starts_with(&fx.dirs.scratch))
    );
}
