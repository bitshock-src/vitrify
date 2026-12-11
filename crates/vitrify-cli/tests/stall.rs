//! No hidden time limit, and no session's work thrown away: a session is
//! stopped only when its output stays silent for `run.stall_seconds`, and
//! every session that ends without landing keeps its work under
//! `refs/vitrify/partial/…` for its subject's next session, which hears why
//! the last one ended.

mod support;

use std::process::{Command, Output};
use std::time::Duration;

use serde_json::Value;
use support::Env;

fn run(env: &Env, code: i32) -> Output {
    let out = env.run();
    assert_eq!(
        out.status.code(),
        Some(code),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn named<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["event"] == name).collect()
}

/// The prompt of `calc-U-003-<n>`.
fn prompt(env: &Env, n: u32) -> String {
    let name = format!("calc-U-003-{n}");
    let all = env.prompts();
    all.iter()
        .find(|(p, _)| *p == name)
        .unwrap_or_else(|| {
            let names: Vec<&String> = all.iter().map(|(p, _)| p).collect();
            panic!("no prompt {name} among {names:?}: {:#?}", env.events())
        })
        .1
        .clone()
}

/// The commit the `session-ended` event of U-003's attempt `n` kept.
fn kept(events: &[Value], n: u64) -> String {
    named(events, "session-ended")
        .into_iter()
        .find(|e| e["unit"] == "U-003" && e["attempt"] == n)
        .and_then(|e| e["kept"].as_str().map(str::to_string))
        .unwrap_or_else(|| panic!("U-003 attempt {n} kept nothing: {events:#?}"))
}

/// Asserts the retry (attempt 2, which changed nothing itself) landed the
/// evaluator its kept work held, and the kept work's ref is gone.
fn landed_from_kept_work(env: &Env, events: &[Value], first: u64) {
    let commit = kept(events, first);
    let kept_file = env.git(&["show", &format!("{commit}:calc/evaluator.py")]);
    assert!(kept_file.contains("def evaluate"), "{kept_file}");
    let landed = named(events, "landed")
        .into_iter()
        .find(|e| e["unit"] == "U-003")
        .expect("U-003 landed");
    assert_eq!(landed["files"], 1, "the kept file landed: {landed}");
    assert_eq!(
        env.git(&["for-each-ref", "refs/vitrify/partial/"]),
        "",
        "a landed unit's kept work goes"
    );
}

#[test]
fn a_silent_session_is_stopped_and_its_retry_starts_from_its_work() {
    let mut env = Env::calc();
    env.set("VITRIFY_RUN_STALL_SECONDS", "1")
        .script("calc:U-003#1=copy+stall:30000;calc:U-003#2=noop");
    run(&env, 0);
    let events = env.events();
    let failed = named(&events, "session-failed");
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert_eq!(failed[0]["unit"], "U-003");
    assert_eq!(failed[0]["stopped"], "silent");
    assert_eq!(failed[0]["retry"], true);
    assert_eq!(failed[0]["cause"], "stopped: output silent for 1 s");
    landed_from_kept_work(&env, &events, 1);
    // the retry heard why, and that its worktree held the work
    let p = prompt(&env, 2);
    assert!(p.contains("## Your previous attempt"), "{p}");
    assert!(p.contains("stopped: output silent for 1 s"), "{p}");
    assert!(p.contains("Its work was kept"), "{p}");
    assert!(p.contains("- `calc/evaluator.py`"), "{p}");
    assert!(
        p.contains("The spec has not changed since that work was written."),
        "{p}"
    );
}

#[test]
fn a_session_that_keeps_writing_is_never_stopped() {
    let mut env = Env::calc();
    env.set("VITRIFY_RUN_STALL_SECONDS", "1")
        .script("calc:U-003#1=copy+beat:2500");
    run(&env, 0);
    let events = env.events();
    assert!(named(&events, "session-failed").is_empty());
}

#[test]
fn a_crash_and_an_unreadable_report_keep_the_work_for_the_retry() {
    for (first, said) in [
        ("copy+crash", "exited 1"),
        ("copy+silent", "no report line"),
    ] {
        let mut env = Env::calc();
        env.script(&format!("calc:U-003#1={first};calc:U-003#2=noop"));
        run(&env, 0);
        let events = env.events();
        landed_from_kept_work(&env, &events, 1);
        let p = prompt(&env, 2);
        assert!(p.contains(said), "{first}: {p}");
        if first.ends_with("crash") {
            assert!(p.contains("stub: crashed"), "the stderr tail: {p}");
        } else {
            assert!(p.contains("end the reply with the report"), "{p}");
        }
    }
}

/// Starts a run, waits until U-003's first session has ended with `event`,
/// interrupts the run, and resumes it with U-003's next attempt a `noop`.
fn interrupt_then_resume(env: &mut Env, first: &str, event: &str) -> Vec<Value> {
    env.script(&format!("calc:U-003#1={first};calc:U-003#*=noop"));
    let child = env.spawn_run();
    env.wait_events(
        |e| {
            e.iter()
                .any(|e| e["event"] == event && e["unit"] == "U-003" && e["attempt"] == 1)
                && e.iter().filter(|e| e["event"] == "landed").count() >= 3
        },
        60,
    );
    let pid = child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-INT", &pid])
            .status()
            .unwrap()
            .success()
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(130), "interrupted");
    let first_run = env.events();
    // the next run's session of U-003 starts from the kept work
    std::thread::sleep(Duration::from_millis(1100));
    run(env, 0);
    let mut all = first_run;
    all.extend(env.events());
    all
}

#[test]
fn a_rate_limited_session_backs_off_and_its_work_waits_for_the_next_session() {
    let mut env = Env::calc();
    let events = interrupt_then_resume(&mut env, "copy+ratelimit", "session-failed");
    let failed = named(&events, "session-failed");
    assert!(
        failed[0]["cause"]
            .as_str()
            .unwrap()
            .starts_with("rate-limit")
    );
    assert_eq!(failed[0]["retry_after"], 30, "{failed:#?}");
    landed_from_kept_work(&env, &events, 1);
}

#[test]
fn a_session_cut_off_by_an_interrupt_keeps_its_work_for_the_resumed_run() {
    let mut env = Env::calc();
    let events = interrupt_then_resume(&mut env, "copy+stall:60000", "dispatched");
    let ended = named(&events, "session-ended");
    let cut = ended
        .iter()
        .find(|e| e["unit"] == "U-003" && e["attempt"] == 1)
        .expect("the cut-off session ended");
    assert_eq!(cut["outcome"], "cancelled");
    landed_from_kept_work(&env, &events, 1);
    // the resumed run's session heard of it from the kept work itself
    let resumed = env
        .prompts()
        .into_iter()
        .find(|(p, _)| p.starts_with("calc-U-003-"))
        .expect("the resumed run's session")
        .1;
    assert!(resumed.contains("## Your previous attempt"), "{resumed}");
    assert!(resumed.contains("cut off"), "{resumed}");
    assert!(resumed.contains("(the generate 1 session)"), "{resumed}");
}
