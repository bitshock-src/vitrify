//! `vitrify run` end to end, milestone 3: generation, one test pass per SDD,
//! publishing (locally and through `origin`), the primary checkout's
//! follow, the start's refusals and the harness check. The stub worker
//! stands in for the harness; nothing reaches a model or the network.

mod support;

use std::process::Output;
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

/// `<sdd>:<unit>` of each event, sorted.
fn units_of(events: &[&Value]) -> Vec<String> {
    let mut units: Vec<String> = events
        .iter()
        .map(|e| {
            format!(
                "{}:{}",
                e["sdd"].as_str().unwrap(),
                e["unit"].as_str().unwrap()
            )
        })
        .collect();
    units.sort();
    units
}

/// The SDDs with a `test-started` event, sorted.
fn tested(events: &[Value]) -> Vec<String> {
    let mut sdds: Vec<String> = named(events, "test-started")
        .iter()
        .map(|e| e["sdd"].as_str().unwrap().to_string())
        .collect();
    sdds.sort();
    sdds
}

/// The commands of the row steps of `sdd`'s passes, sorted.
fn rows(events: &[Value], sdd: &str) -> Vec<String> {
    let mut rows: Vec<String> = named(events, "step")
        .iter()
        .filter(|e| e["sdd"] == sdd && e["step"] == "row")
        .map(|e| e["command"].as_str().unwrap().to_string())
        .collect();
    rows.sort();
    rows
}

fn steps(events: &[Value], sdd: &str) -> Vec<String> {
    named(events, "step")
        .iter()
        .filter(|e| e["sdd"] == sdd)
        .map(|e| e["step"].as_str().unwrap().to_string())
        .collect()
}

/// Appends a line to a file of the primary checkout.
fn append(env: &Env, path: &str, line: &str) {
    let mut text = env.read(path).unwrap_or_default();
    text.push_str(line);
    text.push('\n');
    env.write(path, &text);
}

/// A bound on wall time: the target locally, a looser one on CI, whose
/// shared runners are several times slower at git than a workstation.
fn bound(local: Duration) -> Duration {
    if std::env::var_os("CI").is_some() {
        local * 5
    } else {
        local
    }
}

const TOKENIZER_ROW: &str = "SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_tokenizer.py";

// ---- 1, 2: from nothing, then again --------------------------------------

#[test]
fn calc_from_nothing_completes_in_one_publish() {
    let env = Env::calc();
    let out = run(&env, 0);
    assert!(stdout(&out).contains("Complete."), "{}", stdout(&out));
    let events = env.events();
    assert_eq!(named(&events, "published").len(), 1);
    let subject = env.git(&["log", "-1", "--format=%s", "main"]);
    assert_eq!(
        subject,
        "vitrify: publish calc — generated U-001, U-002, U-003, U-004"
    );
    let body = env.git(&["log", "-1", "--format=%B", "main"]);
    assert!(body.contains("Vitrify-Run: run-"), "{body}");
    let state = env.state("calc");
    for unit in ["U-001", "U-002", "U-003", "U-004"] {
        let u = &state["units"][unit];
        assert!(u["trace"].is_object(), "{unit} has a trace: {state:#}");
        assert!(u["code"].is_string(), "{unit} has a code hash: {state:#}");
    }
    assert!(state["test"]["key"].is_string(), "{state:#}");
    let work = env.git(&["for-each-ref", "refs/vitrify/work"]);
    assert_eq!(work, "", "the work branch is deleted");
    let report = env.report();
    assert!(report.starts_with("Complete.\n"), "{report}");
    assert!(report.contains("calc   published"), "{report}");
}

#[test]
fn a_second_run_is_complete_at_once() {
    let env = Env::calc();
    run(&env, 0);
    let started = Instant::now();
    let out = run(&env, 0);
    let took = started.elapsed();
    assert!(
        stdout(&out).trim_end().ends_with("Complete."),
        "{}",
        stdout(&out)
    );
    assert!(took < bound(Duration::from_secs(1)), "took {took:?}");
    let events = env.events();
    assert!(named(&events, "dispatched").is_empty(), "{events:#?}");
    assert!(named(&events, "test-started").is_empty(), "{events:#?}");
}

// ---- 3, 4, 5: what an edit regenerates and re-tests ----------------------

#[test]
fn an_edited_contract_regenerates_only_its_consumers() {
    let mut env = Env::calc();
    run(&env, 0);
    let added = "- A token's text SHALL never be empty.";
    append(&env, "specs/calc/contracts/C-002-token-stream.md", added);
    env.commit_all("tighten C-002");
    // the tokenizer's second session changes its code; copying the same
    // reference again would leave the key, and so the recorded pass, as is
    env.script("calc:U-002#2=copy+exec:echo '# regenerated' >> calc/tokenizer.py");
    run(&env, 0);
    let events = env.events();
    assert_eq!(
        units_of(&named(&events, "dispatched")),
        ["calc:U-002", "calc:U-003", "calc:U-004"]
    );
    for (name, prompt) in env.prompts() {
        assert!(prompt.contains("```diff"), "{name} shows a diff");
        assert!(prompt.contains(&format!("+{added}")), "{name}:\n{prompt}");
    }
    assert_eq!(named(&events, "test-started").len(), 1);
    assert_eq!(tested(&events), ["calc"]);
}

#[test]
fn a_regeneration_that_changes_no_code_keeps_the_recorded_pass() {
    let env = Env::calc();
    run(&env, 0);
    append(
        &env,
        "specs/calc/contracts/C-002-token-stream.md",
        "- A token's text SHALL never be empty.",
    );
    env.commit_all("tighten C-002");
    run(&env, 0);
    let events = env.events();
    assert_eq!(named(&events, "dispatched").len(), 3);
    assert!(named(&events, "test-started").is_empty(), "{events:#?}");
    // the new traces are published all the same
    assert_eq!(named(&events, "published").len(), 1);
    assert!(env.read("specs/calc/state.json").is_some());
}

#[test]
fn an_edit_that_changes_no_behavior_then_stamp_runs_nothing() {
    let env = Env::calc();
    run(&env, 0);
    append(
        &env,
        "specs/calc/units/U-002-tokenizer.md",
        "\nThe tokenizer is the first stage of evaluation.",
    );
    env.vitrify(&["stamp", "calc:U-002"]).assert().success();
    env.commit_all("explain the tokenizer, stamped");
    let out = run(&env, 0);
    assert!(
        stdout(&out).trim_end().ends_with("Complete."),
        "{}",
        stdout(&out)
    );
    let events = env.events();
    assert!(named(&events, "dispatched").is_empty(), "{events:#?}");
    assert!(named(&events, "test-started").is_empty(), "{events:#?}");
}

#[test]
fn code_edited_by_hand_is_tested_with_its_rows_and_no_session() {
    let env = Env::calc();
    run(&env, 0);
    append(&env, "calc/tokenizer.py", "# edited by hand");
    env.commit_all("a hand edit");
    run(&env, 0);
    let events = env.events();
    assert!(named(&events, "dispatched").is_empty(), "{events:#?}");
    assert_eq!(named(&events, "test-started").len(), 1);
    assert_eq!(rows(&events, "calc"), [TOKENIZER_ROW]);
    assert_eq!(named(&events, "published").len(), 1);
}

// ---- 9: writes outside a unit's owns -------------------------------------

#[test]
fn paths_outside_the_units_owns_do_not_land() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=copy+outside:tests/test_cli.py,specs/calc/sdd.md");
    let test_before = env.git(&["show", "main:tests/test_cli.py"]);
    let sdd_before = env.git(&["show", "main:specs/calc/sdd.md"]);
    run(&env, 0);
    let events = env.events();
    let landed = named(&events, "landed");
    let u4 = landed.iter().find(|e| e["unit"] == "U-004").unwrap();
    let mut dropped: Vec<&str> = u4["dropped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    dropped.sort();
    assert_eq!(dropped, ["specs/calc/sdd.md", "tests/test_cli.py"]);
    assert_eq!(env.git(&["show", "main:tests/test_cli.py"]), test_before);
    assert_eq!(env.git(&["show", "main:specs/calc/sdd.md"]), sdd_before);
}

// ---- 15, 16: publishing ----------------------------------------------------

#[test]
fn a_publish_through_origin_is_rebuilt_on_a_foreign_commit() {
    let mut env = Env::calc().with_origin();
    let origin = env.origin.clone().unwrap();
    let other = env.tmp.path().join("other");
    let (origin_s, other_s) = (origin.display().to_string(), other.display().to_string());
    env.git(&["clone", "-q", &origin_s, &other_s]);
    std::fs::write(other.join("NOTES.md"), "notes\n").unwrap();
    env.git(&["-C", &other_s, "add", "NOTES.md"]);
    env.git(&["-C", &other_s, "commit", "-q", "-m", "an unrelated commit"]);
    let foreign = env.git(&["-C", &other_s, "rev-parse", "HEAD"]);
    // a session pushes the foreign commit while the run is under way
    env.script(&format!(
        "calc:U-004#1=copy+exec:git -C {other_s} push -q origin main"
    ));
    run(&env, 0);
    assert_eq!(named(&env.events(), "published").len(), 1);
    let on_origin = env.git(&["--git-dir", &origin_s, "rev-parse", "main"]);
    let parent = env.git(&["--git-dir", &origin_s, "log", "-1", "--format=%P", "main"]);
    assert_eq!(
        parent, foreign,
        "the publish was rebuilt on the foreign commit"
    );
    let subject = env.git(&["--git-dir", &origin_s, "log", "-1", "--format=%s", "main"]);
    assert!(subject.starts_with("vitrify: publish calc"), "{subject}");
    assert_eq!(
        env.git(&["rev-parse", "main"]),
        on_origin,
        "the local branch follows"
    );
}

#[test]
fn the_primary_checkout_follows_each_publish() {
    let env = Env::calc();
    run(&env, 0);
    let reference =
        std::fs::read_to_string(env.fixture.join("reference/calc/tokenizer.py")).unwrap();
    assert_eq!(
        env.read("calc/tokenizer.py").as_deref(),
        Some(reference.as_str())
    );
    assert_eq!(env.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_local_file_in_the_way_is_left_and_the_report_says_so() {
    let env = Env::calc();
    env.write("calc/tokenizer.py", "mine\n");
    run(&env, 0);
    assert_eq!(env.read("calc/tokenizer.py").as_deref(), Some("mine\n"));
    // said when it happens, on the published event …
    let events = env.events();
    let published = named(&events, "published");
    let behind = published[0]["behind"].as_str().unwrap_or_default();
    assert!(
        behind.contains("calc/tokenizer.py in the way"),
        "{events:#?}"
    );
    // … and again in the report
    let report = env.report();
    assert!(report.contains("note"), "{report}");
    assert!(report.contains("calc/tokenizer.py in the way"), "{report}");
}

#[test]
fn a_run_with_nothing_to_do_catches_a_primary_checkout_left_behind_up() {
    let env = Env::calc();
    env.write("calc/tokenizer.py", "mine\n");
    run(&env, 0);
    // still in the way: the checkout's files lag mainline, so the next run
    // refuses, naming what is in the way rather than the lag
    let out = run(&env, 3);
    let last = stderr(&out)
        .trim_end()
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        last.starts_with("error: the primary checkout still holds"),
        "{last}"
    );
    assert!(last.contains("calc/tokenizer.py in the way →"), "{last}");
    // moved aside: the next run, with nothing to do, brings it up to mainline
    std::fs::remove_file(env.repo.join("calc/tokenizer.py")).unwrap();
    let out = run(&env, 0);
    assert!(
        stdout(&out).trim_end().ends_with("Complete."),
        "{}",
        stdout(&out)
    );
    assert!(!stderr(&out).contains("in the way"), "{}", stderr(&out));
    let reference =
        std::fs::read_to_string(env.fixture.join("reference/calc/tokenizer.py")).unwrap();
    assert_eq!(
        env.read("calc/tokenizer.py").as_deref(),
        Some(reference.as_str())
    );
    assert_eq!(env.git(&["status", "--porcelain"]), "");
}

// ---- 17: a harness that stopped working ------------------------------------

#[test]
fn a_harness_that_fails_stops_the_run_naming_probe() {
    let mut env = Env::calc();
    env.script("calc:U-001#*=crash;calc:U-002#*=crash;calc:U-003#*=crash;calc:U-004#*=crash");
    env.set("VITRIFY_RUN_WORKERS", "3");
    let out = run(&env, 1);
    let last = stderr(&out)
        .trim_end()
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(last.contains("the harness fails"), "{last}");
    assert!(last.contains("→ vitrify probe"), "{last}");
    let events = env.events();
    let first: Vec<&Value> = named(&events, "dispatched")
        .into_iter()
        .filter(|e| e["attempt"] == 1)
        .collect();
    assert!(first.len() <= 3, "{events:#?}");
    let ended = named(&events, "run-ended");
    assert_eq!(ended[0]["state"], "failed");
    assert!(env.report().starts_with("Failed.\n"), "{}", env.report());
}

// ---- 18, 19, 26: refusals ------------------------------------------------------

#[test]
fn an_sdd_at_another_schema_is_refused() {
    let env = Env::calc();
    let sdd = env.read("specs/calc/sdd.md").unwrap();
    env.write(
        "specs/calc/sdd.md",
        &sdd.replace("schema_version: 3.0", "schema_version: 2.2"),
    );
    env.commit_all("an old schema");
    let out = run(&env, 3);
    assert!(
        stderr(&out).contains("specs/calc/sdd.md"),
        "{}",
        stderr(&out)
    );
    assert!(env.events().is_empty());
}

#[test]
fn an_uncommitted_spec_edit_is_refused_and_plan_shows_it() {
    let env = Env::calc();
    run(&env, 0);
    append(
        &env,
        "specs/calc/units/U-003-evaluator.md",
        "\n- WHEN the result is an integer, `evaluate` SHALL return it with denominator 1.",
    );
    let out = run(&env, 3);
    assert!(
        stderr(&out).contains("specs/calc/units/U-003-evaluator.md"),
        "{}",
        stderr(&out)
    );
    let plan = env.vitrify(&["plan"]).assert().success();
    let text = String::from_utf8_lossy(&plan.get_output().stdout).into_owned();
    assert!(text.contains("generate U-003"), "{text}");
}

#[test]
fn sdds_that_depend_on_each_other_are_refused() {
    let env = Env::trio();
    let a = env.read("specs/a/sdd.md").unwrap();
    env.write(
        "specs/a/sdd.md",
        &a.replace("inputs: []\n", "depends_on: [b]\ninputs: []\n"),
    );
    env.commit_all("a cycle");
    for dir in ["specs/a", "specs/b"] {
        let lint = env
            .vitrify(&["lint"])
            .current_dir(env.repo.join(dir))
            .assert();
        let out = lint.get_output();
        assert_eq!(out.status.code(), Some(2), "{}", stdout(out));
        let text = stdout(out);
        assert!(
            text.contains("a → b → a") || text.contains("b → a → b"),
            "{text}"
        );
    }
    let plan = env.vitrify(&["plan"]).assert().success();
    let text = stdout(plan.get_output());
    assert!(
        text.contains("a → b → a") || text.contains("b → a → b"),
        "{text}"
    );
    let out = run(&env, 3);
    assert!(
        stderr(&out).contains("depend on each other"),
        "{}",
        stderr(&out)
    );
    assert!(named(&env.events(), "dispatched").is_empty());
}

// ---- 27, 28: test edits in the three-SDD fixture ---------------------------------

#[test]
fn an_edited_pre_written_test_regenerates_the_units_whose_rows_name_it() {
    let env = Env::trio();
    run(&env, 0);
    let added = "# the command line prints words before the slug";
    append(&env, "tests/b/test_cli.py", added);
    env.commit_all("edit a pre-written test");
    run(&env, 0);
    let events = env.events();
    assert_eq!(units_of(&named(&events, "dispatched")), ["b:U-002"]);
    let prompts = env.prompts();
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    assert!(
        prompts[0].1.contains(&format!("+{added}")),
        "{}",
        prompts[0].1
    );
    assert_eq!(tested(&events), ["b"]);
    assert!(steps(&events, "b").contains(&"test".to_string()));
    assert!(
        rows(&events, "b")
            .iter()
            .any(|r| r.contains("tests/b/test_cli.py"))
    );
}

#[test]
fn a_generated_test_edited_by_hand_runs_its_rows_in_its_sdd_only() {
    let env = Env::trio();
    run(&env, 0);
    append(&env, "tests/a/test_words.py", "# edited by hand");
    env.commit_all("a hand edit of a generated test");
    run(&env, 0);
    let events = env.events();
    assert!(named(&events, "dispatched").is_empty(), "{events:#?}");
    assert_eq!(tested(&events), ["a"]);
    assert_eq!(
        rows(&events, "a"),
        ["TRIO_STRICT=1 python3 -m unittest tests/a/test_words.py"]
    );
    assert!(steps(&events, "a").contains(&"test".to_string()));
}
