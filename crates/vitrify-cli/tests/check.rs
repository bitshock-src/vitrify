//! The check tool: `vitrify check` and `vitrify note`, run from sessions
//! through the run's control socket, under the command pool and the cap.

mod support;

use std::process::Output;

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

/// The `.out` log of a session of the last run.
fn session_log(env: &Env, stem: &str) -> String {
    let dir = env.last_run().unwrap().join("sessions");
    std::fs::read_to_string(dir.join(format!("{stem}.out"))).unwrap()
}

#[test]
fn outside_a_session_check_and_note_refuse() {
    let env = Env::calc();
    for args in [
        &["check"][..],
        &["check", "test"],
        &["note", "hello"],
        &["note"],
    ] {
        env.vitrify(args)
            .env_remove("VITRIFY_CONTROL")
            .env_remove("VITRIFY_SESSION")
            .assert()
            .code(3)
            .stderr(predicates::str::contains(
                "run inside a session of `vitrify run` or `vitrify repair`",
            ));
    }
}

#[test]
fn a_session_previews_its_landing_and_runs_the_sdds_check() {
    let mut env = Env::calc();
    env.script("calc:U-003#1=copy+outside:calc/stray.py+check:");
    run(&env, 0);
    let events = env.events();
    let checks = named(&events, "check");
    assert_eq!(checks.len(), 1, "{checks:#?}");
    assert_eq!(checks[0]["subject"], "calc:U-003");
    assert_eq!(checks[0]["label"], "check");
    assert_eq!(
        checks[0]["command"],
        "python3 -m py_compile calc/evaluator.py"
    );
    assert_eq!(checks[0]["exit"], 0);
    // the preview went back to the session through its shell tool
    let log = session_log(&env, "calc-U-003-1");
    assert!(
        log.contains("will land: calc/evaluator.py (new file)"),
        "{log}"
    );
    assert!(
        log.contains("dropped:   calc/stray.py: owned by no unit"),
        "{log}"
    );
    // and the prompt told it what it may run
    let prompt = env
        .prompts()
        .into_iter()
        .find(|(p, _)| p == "calc-U-003-1")
        .unwrap()
        .1;
    assert!(prompt.contains("## Checks"), "{prompt}");
    assert!(
        prompt.contains("- `U-003.1`: `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_evaluator.py` (not run yet)"),
        "{prompt}"
    );
    assert!(prompt.contains("- C-002 (calc:U-002): "), "{prompt}");
    assert!(
        env.report().contains("checks 1 (0 refused, 0 capped)"),
        "{}",
        env.report()
    );
}

#[test]
fn a_slow_test_is_cut_off_before_its_first_pass_and_refused_after_it() {
    let mut env = Env::calc();
    let sdd = env.read("specs/calc/sdd.md").unwrap();
    env.write(
        "specs/calc/sdd.md",
        &sdd.replace(
            "  test: python3 -m unittest discover -s tests -t .",
            "  test: sleep 2",
        ),
    );
    env.commit_all("a slow test");
    env.set("VITRIFY_RUN_CHECK_SECONDS", "1")
        .script("calc:U-003#*=copy+check:test");
    run(&env, 0);
    let first = named(&env.events(), "check")
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["capped"], true, "{first:#?}");
    assert_eq!(first[0]["exit"], -1);
    // the pass recorded the test's duration; the next run refuses it
    let durations: Value =
        serde_json::from_str(&env.read(".vitrify/durations.json").expect("durations.json"))
            .unwrap();
    assert!(
        durations["sdds"]["calc"]["test"]["millis"]
            .as_u64()
            .unwrap()
            >= 2000
    );
    let unit = env.read("specs/calc/units/U-003-evaluator.md").unwrap();
    env.write(
        "specs/calc/units/U-003-evaluator.md",
        &format!("{unit}\n<!-- touched -->\n"),
    );
    env.commit_all("U-003 changes");
    run(&env, 0);
    let second = named(&env.events(), "check")
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0]["refused"], true, "{second:#?}");
    let log = session_log(&env, "calc-U-003-1");
    assert!(
        log.contains("refused: took 2s in the last test pass, over the 1s cap; the test phase runs it after landing"),
        "{log}"
    );
}

#[test]
fn a_check_waits_for_a_running_test_steps_token() {
    // one token: pkg's Test holds it for six seconds; a's session checks
    // four seconds in, while the Test runs, and its check runs only once
    // the token is free
    let mut env = Env::trio();
    let mark = env.tmp.path().join("checked-at");
    let sdd = env.read("specs/pkg/sdd.md").unwrap();
    env.write(
        "specs/pkg/sdd.md",
        &sdd.replace(
            "  test: cd pkg && python3 -m unittest discover -s tests -t .",
            "  test: sleep 6",
        ),
    );
    env.commit_all("a slow pkg test");
    env.set("VITRIFY_RUN_JOBS", "1").script(&format!(
        "a:U-001#1=copy+stall:4000+check:-- sh -c 'date +%s > {}'",
        mark.display()
    ));
    run(&env, 0);
    let events = env.events();
    let test_step = named(&events, "step")
        .into_iter()
        .find(|e| e["sdd"] == "pkg" && e["step"] == "test")
        .expect("pkg's test ran");
    let ended = epoch(test_step["ts"].as_str().unwrap());
    let checked: u64 = std::fs::read_to_string(&mark)
        .expect("the check ran")
        .trim()
        .parse()
        .unwrap();
    // without the token the check would have run about two seconds before
    // pkg's test ended
    assert!(
        checked + 1 >= ended,
        "checked at {checked}, pkg's test ended at {ended}"
    );
}

#[test]
fn a_note_reaches_the_next_session() {
    let mut env = Env::calc();
    env.script(
        "calc:U-003#1=copy+note:the evaluator reads tokens by shape+silent;calc:U-003#2=noop",
    );
    run(&env, 0);
    let events = env.events();
    let noted = named(&events, "noted");
    assert_eq!(noted.len(), 1, "{noted:#?}");
    assert_eq!(noted[0]["text"], "the evaluator reads tokens by shape");
    let retry = env
        .prompts()
        .into_iter()
        .find(|(p, _)| p == "calc-U-003-2")
        .unwrap()
        .1;
    assert!(retry.contains("## Notes from other sessions"), "{retry}");
    assert!(
        retry.contains("- calc:U-003 note: the evaluator reads tokens by shape"),
        "{retry}"
    );
    // the run keeps the log
    let log = std::fs::read_to_string(env.last_run().unwrap().join("notes/calc.jsonl")).unwrap();
    assert!(log.contains("the evaluator reads tokens by shape"), "{log}");
}

/// Unix seconds of a `2026-12-10T10:15:00Z` stamp.
fn epoch(ts: &str) -> u64 {
    let n = |r: std::ops::Range<usize>| ts[r].parse::<i64>().unwrap();
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let (h, mi, s) = (n(11..13), n(14..16), n(17..19));
    // days from civil (Howard Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 + h * 3600 + mi * 60 + s) as u64
}
