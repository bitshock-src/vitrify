//! `vitrify run` end to end: interrupts and resume, mainline
//! moving during a run, shell commands in generate sessions, and what
//! `vitrify status` shows of a run while it runs and after.

mod support;

use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

use serde_json::Value;
use support::Env;

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Runs to the end and asserts the exit status, showing the output when it
/// differs.
fn run(env: &Env, code: i32) -> Output {
    let out = env.run();
    assert_eq!(
        out.status.code(),
        Some(code),
        "stdout:\n{}\nstderr:\n{}",
        stdout(&out),
        stderr(&out)
    );
    out
}

fn named<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["event"] == name).collect()
}

fn count(events: &[Value], name: &str) -> usize {
    named(events, name).len()
}

/// A wall-time allowance: `local` on a workstation, five times that on CI,
/// whose shared runners are several times slower.
fn patience(local: Duration) -> Duration {
    if std::env::var_os("CI").is_some() {
        local * 5
    } else {
        local
    }
}

/// Sends SIGINT to a run started with [`Env::spawn_run`] and waits for it.
fn interrupt(child: Child) -> Output {
    let pid = child.id().to_string();
    let status = Command::new("kill").args(["-INT", &pid]).status().unwrap();
    assert!(status.success());
    child.wait_with_output().unwrap()
}

/// The last run's `vitrify status [args]`: its exit status and stdout.
fn status(env: &Env, args: &[&str]) -> (i32, String) {
    let mut argv = vec!["status"];
    argv.extend_from_slice(args);
    let out = env.vitrify(&argv).output().unwrap();
    (out.status.code().unwrap_or(-1), stdout(&out))
}

// ---- 13: an interrupt, then resume ---------------------------------------

#[test]
fn an_interrupted_run_keeps_its_work_and_the_next_run_resumes_it() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=sleep:60000");
    let child = env.spawn_run();
    env.wait_events(
        |e| e.iter().filter(|e| e["event"] == "landed").count() == 3,
        60,
    );
    let stopped = Instant::now();
    let out = interrupt(child);
    assert_eq!(out.status.code(), Some(130), "{}", stderr(&out));
    // the sleeping session is killed by its process group, not waited for
    // until the 30 s drain gives up
    let took = stopped.elapsed();
    assert!(took < Duration::from_secs(25), "took {took:?}");
    let events = env.events();
    let ended = named(&events, "run-ended");
    assert_eq!(ended[0]["state"], "interrupted");
    assert_eq!(ended[0]["exit"], 130);
    let work = env.git(&["for-each-ref", "--format=%(refname)", "refs/vitrify/work"]);
    assert_eq!(work, "refs/vitrify/work", "the work branch is kept");
    let report = env.report();
    assert!(report.starts_with("Interrupted.\n"), "{report}");
    assert!(report.contains("calc   blocked    interrupted"), "{report}");

    env.script("");
    let out = run(&env, 0);
    assert!(
        stdout(&out).contains("supplied calc U-001, U-002, U-003"),
        "{}",
        stdout(&out)
    );
    let events = env.events();
    let dispatched: Vec<&str> = named(&events, "dispatched")
        .iter()
        .map(|e| e["unit"].as_str().unwrap())
        .collect();
    assert_eq!(dispatched, ["U-004"]);
    assert_eq!(count(&events, "published"), 1);
    let subject = env.git(&["log", "-1", "--format=%s", "main"]);
    assert_eq!(
        subject,
        "vitrify: publish calc — generated U-001, U-002, U-003, U-004"
    );
}

// ---- 14: mainline moves during the run ------------------------------------

/// Prepares a commit on top of `main` that writes `path`, as the branch
/// `foreign`, and returns its id. The primary checkout is left detached,
/// with `mainline` set, so moving `main` under it disturbs nothing.
fn foreign_commit(env: &mut Env, path: &str) -> String {
    let other = env.tmp.path().join("other");
    let (repo, other) = (env.repo.display().to_string(), other.display().to_string());
    env.git(&["clone", "-q", &repo, &other]);
    let file = std::path::Path::new(&other).join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "written while the run was under way\n").unwrap();
    env.git(&["-C", &other, "add", path]);
    env.git(&["-C", &other, "commit", "-q", "-m", "a foreign commit"]);
    env.git(&[
        "-C",
        &other,
        "push",
        "-q",
        "origin",
        "HEAD:refs/heads/foreign",
    ]);
    env.git(&["checkout", "-q", "--detach"]);
    env.set("VITRIFY_MAINLINE", "main");
    // a session moves mainline to it
    env.script("calc:U-004#1=copy+exec:git update-ref refs/heads/main refs/heads/foreign");
    env.git(&["rev-parse", "foreign"])
}

#[test]
fn mainline_moving_on_an_unrelated_path_rebuilds_the_publish_on_it() {
    let mut env = Env::calc();
    let foreign = foreign_commit(&mut env, "NOTES.md");
    run(&env, 0);
    let events = env.events();
    assert_eq!(count(&events, "published"), 1);
    assert_eq!(count(&events, "test-started"), 1, "no input changed");
    let parent = env.git(&["log", "-1", "--format=%P", "main"]);
    assert_eq!(parent, foreign);
    let subject = env.git(&["log", "-1", "--format=%s", "main"]);
    assert!(subject.starts_with("vitrify: publish calc"), "{subject}");
}

#[test]
fn mainline_moving_on_an_input_tests_the_sdd_again_before_publishing() {
    let mut env = Env::calc();
    let foreign = foreign_commit(&mut env, "tests/notes.txt");
    run(&env, 0);
    let events = env.events();
    let published = events
        .iter()
        .position(|e| e["event"] == "published")
        .unwrap();
    let tests_before = events[..published]
        .iter()
        .filter(|e| e["event"] == "test-started")
        .count();
    assert_eq!(tests_before, 2, "{events:#?}");
    assert_eq!(count(&events, "published"), 1);
    let parents = env.git(&["log", "--format=%H", "main"]);
    assert!(
        parents.lines().any(|l| l == foreign),
        "the foreign commit is on main"
    );
    assert!(
        env.git(&["show", "main:tests/notes.txt"])
            .contains("under way")
    );
}

// ---- 25: a generate session that runs a command ---------------------------

#[test]
fn a_generate_sessions_command_outside_vitrify_check_is_refused() {
    // Claude Code runs generate under --permission-mode dontAsk with only
    // `Bash(vitrify check *)` and `Bash(vitrify note *)` allowed: any other
    // command is refused, the session goes on, and its unit lands
    let mut env = Env::calc();
    env.script("calc:U-003#1=copy+shell:touch made-by-a-shell");
    run(&env, 0);
    let events = env.events();
    let landed = named(&events, "landed")
        .into_iter()
        .find(|e| e["unit"] == "U-003")
        .unwrap();
    assert_eq!(landed["commands"], serde_json::json!([]));
    let report = env.report();
    assert!(
        report.contains("commands outside vitrify check 0"),
        "{report}"
    );
}

// ---- vitrify status of a real run --------------------------------------------

#[test]
fn status_shows_a_run_while_it_runs_and_after_its_interrupt() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=sleep:60000");
    let child = env.spawn_run();
    env.wait_events(
        |e| e.iter().filter(|e| e["event"] == "landed").count() == 3,
        60,
    );

    let (code, text) = status(&env, &[]);
    assert_eq!(code, 0);
    assert!(
        text.lines().next().unwrap().ends_with("  running"),
        "{text}"
    );
    assert!(text.contains("calc  generating"), "{text}");
    assert!(text.contains("sessions in flight"), "{text}");
    assert!(text.contains("calc:U-004  generate  attempt 1"), "{text}");

    // run.json is rewritten once per batch of messages, so the session's
    // process group shows a little after its stub started
    let has_group = |snap: &Value| {
        snap["process_groups"]
            .as_array()
            .is_some_and(|g| g.iter().any(|g| g["label"] == "generate calc:U-004"))
    };
    let until = Instant::now() + patience(Duration::from_secs(30));
    let snap = loop {
        let (_, json) = status(&env, &["--json"]);
        let snap: Value = serde_json::from_str(&json).unwrap();
        if has_group(&snap) {
            break snap;
        }
        assert!(
            Instant::now() < until,
            "no process group for U-004: {snap:#}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(snap["state"], "running");
    assert_eq!(snap["mainline"], "main");
    assert_eq!(snap["harness"], "claude");
    assert_eq!(snap["sdds"]["calc"]["phase"], "generating");
    assert_eq!(snap["sessions"][0]["unit"], "U-004");

    let out = interrupt(child);
    assert_eq!(out.status.code(), Some(130));
    let (_, text) = status(&env, &[]);
    assert!(
        text.lines()
            .next()
            .unwrap()
            .contains("interrupted  (exit 130)"),
        "{text}"
    );
    let (_, json) = status(&env, &["--json"]);
    let snap: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(snap["state"], "interrupted");
    assert_eq!(snap["exit"], 130);
    assert!(snap["sessions"].as_array().unwrap().is_empty());
}

#[test]
fn status_follows_a_run_to_its_end_and_exits_with_its_status() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=question:Which stream does usage go to?");
    let child = env.spawn_run();
    env.wait_events(|e| e.iter().any(|e| e["event"] == "run-started"), 60);
    let out = env.vitrify(&["status", "--follow"]).output().unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("published calc"), "{text}");
    assert!(text.contains("run-ended blocked · exit 2"), "{text}");
    assert!(
        text.contains("Blocked."),
        "the report follows the events:\n{text}"
    );
    let run = child.wait_with_output().unwrap();
    assert_eq!(run.status.code(), Some(2));

    let (code, text) = status(&env, &[]);
    assert_eq!(code, 0);
    assert!(text.contains("calc  published"), "{text}");
    assert!(text.contains("U-004 asks Q-001"), "{text}");
    let (_, json) = status(&env, &["--json"]);
    let snap: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(snap["state"], "blocked");
    assert_eq!(snap["report"]["verdict"], "blocked");
    assert_eq!(snap["report"]["figures"]["sessions"]["generate"], 4);
}

// ---- what sessions report reaches every record -------------------------------

#[test]
fn a_done_report_with_problems_reaches_every_record() {
    let mut env = Env::calc();
    env.script(
        "calc:U-003#1=copy+problem:tests/test_cli.py imports calc.cli, which no unit owns+decide:kept the tokens in a list",
    );
    run(&env, 0);
    let events = env.events();
    let ended = named(&events, "session-ended")
        .into_iter()
        .find(|e| e["unit"] == "U-003")
        .expect("U-003's session ended");
    assert_eq!(ended["outcome"], "done");
    assert_eq!(
        ended["problems"],
        serde_json::json!(["tests/test_cli.py imports calc.cli, which no unit owns"])
    );
    assert_eq!(
        ended["decisions"],
        serde_json::json!(["kept the tokens in a list"])
    );
    assert!(
        ended["notes"]
            .as_str()
            .unwrap()
            .starts_with("stub calc:U-003"),
        "{ended}"
    );
    assert!(
        ended["closing"]
            .as_str()
            .unwrap()
            .starts_with("stub calc:U-003")
    );
    let report = env.report();
    assert!(
        report.contains("reported    problems 1 · decisions 1 · questions 0"),
        "{report}"
    );
    assert!(
        report.contains(
            "note   calc U-003 problem: tests/test_cli.py imports calc.cli, which no unit owns"
        ),
        "{report}"
    );
    let run_json: Value = serde_json::from_str(
        &std::fs::read_to_string(env.last_run().unwrap().join("run.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(run_json["format"], 2);
    assert_eq!(run_json["report"]["figures"]["reported"]["problems"], 1);
    assert_eq!(run_json["report"]["figures"]["reported"]["decisions"], 1);
}
