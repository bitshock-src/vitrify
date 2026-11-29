//! `vitrify run` end to end, milestone 4: repair. Planted defects whose
//! failures name a path or none, the judge, questions, repair budgets, and a
//! failure that waits for its upstream SDD. The stub worker plants the
//! defects (`fixtures/<fx>/defects/<kind>/…`) and answers as the judge.

mod support;

use std::process::Output;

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

fn position(events: &[Value], pred: impl Fn(&Value) -> bool) -> Option<usize> {
    events.iter().position(pred)
}

/// The units each repair was dispatched for, `<sdd>:<unit>`, sorted, once each.
fn repaired(events: &[Value]) -> Vec<String> {
    let mut units: Vec<String> = named(events, "dispatched")
        .iter()
        .filter(|e| e["role"] == "repair")
        .map(|e| {
            format!(
                "{}:{}",
                e["sdd"].as_str().unwrap(),
                e["unit"].as_str().unwrap()
            )
        })
        .collect();
    units.sort();
    units.dedup();
    units
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// A judge rule that repairs `unit` with a hint.
fn judge_repairs(sdd: &str, unit: &str) -> String {
    format!(
        r#"judge:{sdd}#*=verdict:{{"actions":[{{"unit":"{unit}","do":"repair","hint":"look at the failing check"}}],"environment":null}}"#
    )
}

/// The line of the report that starts with `label`.
fn report_line(report: &str, label: &str) -> String {
    report
        .lines()
        .find(|l| l.starts_with(label))
        .unwrap_or_else(|| panic!("no `{label}` line in:\n{report}"))
        .to_string()
}

// ---- 6, 7, 8: calc's planted defects ---------------------------------------

#[test]
fn a_failing_row_gets_one_repair_that_fixes_it() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:row");
    let out = run(&env, 0);
    assert!(stdout(&out).contains("Complete."));
    let events = env.events();
    assert_eq!(repaired(&events), ["calc:U-004"]);
    assert_eq!(
        named(&events, "dispatched")
            .iter()
            .filter(|e| e["role"] == "repair")
            .count(),
        1
    );
    let prompts = env.prompts();
    let (_, prompt) = prompts
        .iter()
        .find(|(name, _)| name == "calc-U-004-2")
        .expect("the repair's prompt");
    assert!(
        prompt.contains("SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_cli.py"),
        "{prompt}"
    );
    assert!(prompt.contains("FAIL"), "the failing row's tail:\n{prompt}");
    let report = env.report();
    assert!(
        report.contains("repairs that fixed their failure: 1 of 1"),
        "{report}"
    );
}

#[test]
fn a_build_failure_naming_a_path_goes_to_its_owner() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:named");
    run(&env, 0);
    let events = env.events();
    let attributed = named(&events, "attributed");
    assert!(!attributed.is_empty(), "{events:#?}");
    for a in &attributed {
        assert_eq!(a["placed"], "path", "{a}");
        assert_eq!(strings(&a["units"]), ["calc:U-004"], "{a}");
    }
    assert_eq!(attributed[0]["step"], "build");
    assert_eq!(repaired(&events), ["calc:U-004"]);
}

#[test]
fn a_failure_no_path_explains_goes_to_the_judge_and_blocks_when_unreadable() {
    let mut env = Env::calc();
    env.script("calc:U-003#1=defect:anon;judge:calc#*=unreadable");
    run(&env, 2);
    let judge: Vec<String> = env
        .prompts()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("calc-judge-"))
        .collect();
    assert_eq!(judge, ["calc-judge-1", "calc-judge-2"]);
    let report = env.report();
    assert!(report.starts_with("Blocked.\n"), "{report}");
    assert!(
        report.contains("calc   blocked    the judge's reply is unreadable"),
        "{report}"
    );
    let events = env.events();
    assert!(
        named(&events, "attributed")
            .iter()
            .any(|a| a["placed"] == "judge")
    );
}

#[test]
fn a_judge_that_names_a_repair_lets_the_run_complete() {
    let mut env = Env::calc();
    env.script(&format!(
        "calc:U-003#1=defect:anon;{}",
        judge_repairs("calc", "calc:U-003")
    ));
    run(&env, 0);
    let events = env.events();
    let judged = named(&events, "judged");
    assert_eq!(judged.len(), 1);
    assert_eq!(strings(&judged[0]["repair"]), ["calc:U-003"]);
    assert!(repaired(&events).contains(&"calc:U-003".to_string()));
    assert_eq!(named(&events, "published").len(), 1);
}

// ---- 10: a question --------------------------------------------------------

#[test]
fn a_question_is_published_and_parks_its_unit_until_it_is_resolved() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=question:Should calc print usage on stdout or stderr?");
    run(&env, 2);
    let decisions = env.git(&["show", "main:specs/calc/decisions.md"]);
    let line = decisions
        .lines()
        .find(|l| l.starts_with("- **Q-001**"))
        .unwrap_or_else(|| panic!("{decisions}"));
    assert!(line.contains("open"), "{line}");
    assert!(line.contains("on U-004"), "{line}");
    assert!(
        line.contains("Should calc print usage on stdout or stderr?"),
        "{line}"
    );
    let state = env.state("calc");
    assert_eq!(state["units"]["U-004"]["blocked"], "Q-001", "{state:#}");
    assert!(
        state["test"]["key"].is_string(),
        "calc was tested and published"
    );
    assert!(
        env.read("calc/__main__.py").is_none(),
        "published without U-004"
    );
    assert!(
        env.report().contains("U-004 asks Q-001"),
        "{}",
        env.report()
    );

    // the next run leaves the unit parked
    run(&env, 0);
    assert!(named(&env.events(), "dispatched").is_empty());

    // resolving the question gives it a session
    let text = env.read("specs/calc/decisions.md").unwrap();
    let resolved = text.replacen(", open)", ", resolved 2026-11-28)", 1);
    assert_ne!(resolved, text);
    env.write("specs/calc/decisions.md", &resolved);
    env.commit_all("resolve Q-001: usage goes to stderr");
    run(&env, 0);
    let dispatched = named(&env.events(), "dispatched")
        .iter()
        .map(|e| e["unit"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(dispatched, ["U-004"]);
    assert!(env.read("calc/__main__.py").is_some());
    assert!(env.state("calc")["units"]["U-004"]["blocked"].is_null());
}

// ---- 11, 12, 24, 29: the three-SDD fixture ---------------------------------

#[test]
fn a_downstream_failure_waits_for_its_upstream_to_pass() {
    let mut env = Env::trio();
    env.script("a:U-001#1=defect:row;b:U-001#1=defect:row");
    run(&env, 0);
    let events = env.events();
    let a_passed = position(&events, |e| {
        e["event"] == "test-finished" && e["sdd"] == "a" && e["passed"] == true
    })
    .expect("a passes");
    let b_attributed = position(&events, |e| e["event"] == "attributed" && e["sdd"] == "b")
        .expect("b's own failure is repaired");
    assert!(a_passed < b_attributed, "{events:#?}");
    let b_tested_after = events[a_passed..]
        .iter()
        .any(|e| e["event"] == "test-started" && e["sdd"] == "b");
    assert!(b_tested_after, "b is tested again after a passed");
    let published =
        |slug: &str| position(&events, |e| e["event"] == "published" && e["sdd"] == slug).unwrap();
    assert!(published("a") < published("b"));
    // b's summary defect also fails the rows of b:U-002, which uses it
    let repairs = repaired(&events);
    assert!(repairs.contains(&"a:U-001".to_string()), "{repairs:?}");
    assert!(repairs.contains(&"b:U-001".to_string()), "{repairs:?}");
}

#[test]
fn a_unit_that_exhausts_its_repairs_blocks_its_sdd_and_the_others_publish() {
    let mut env = Env::trio();
    // each attempt plants a defect again, a different one each time, so
    // every repair changes the file and none fixes it
    let rules: Vec<String> = (1..=6)
        .map(|n| {
            let kind = if n % 2 == 1 { "row" } else { "anon" };
            format!("pkg:U-001#{n}=defect:{kind}")
        })
        .chain([judge_repairs("pkg", "pkg:U-001")])
        .collect();
    env.script(&rules.join(";"));
    env.set("VITRIFY_RUN_REPAIR_ATTEMPTS", "1");
    env.set("VITRIFY_RUN_REPAIR_CYCLES", "2");
    run(&env, 2);
    let report = env.report();
    let pkg = report_line(&report, "  pkg");
    assert!(
        pkg.contains("blocked    repair budget spent after 3 test passes"),
        "{report}"
    );
    assert!(
        report_line(&report, "  a ").contains("published"),
        "{report}"
    );
    assert!(
        report_line(&report, "  b ").contains("published"),
        "{report}"
    );
    let events = env.events();
    assert!(
        !named(&events, "judged").is_empty(),
        "over budget, the judge decides"
    );
    let pkg_passes = named(&events, "test-finished")
        .iter()
        .filter(|e| e["sdd"] == "pkg" && e.get("cancelled").is_none())
        .count();
    assert_eq!(pkg_passes, 3);
}

#[test]
fn planted_defects_of_every_kind_each_reach_their_unit() {
    let mut env = Env::trio();
    env.script(&format!(
        "a:U-002#1=defect:named;b:U-001#1=defect:row;pkg:U-002#1=defect:anon;{}",
        judge_repairs("pkg", "pkg:U-002")
    ));
    run(&env, 0);
    let events = env.events();
    let repairs = repaired(&events);
    for planted in ["a:U-002", "b:U-001", "pkg:U-002"] {
        assert!(repairs.contains(&planted.to_string()), "{repairs:?}");
    }
    let attributed = named(&events, "attributed");
    let count = |pred: &dyn Fn(&Value) -> bool| attributed.iter().filter(|a| pred(a)).count();
    let total = attributed.len();
    let by_path = count(&|a| a["placed"] == "path");
    let by_judge = count(&|a| a["placed"] == "judge");
    let across = count(&|a| a["across_units"] == true);
    assert!(by_path > 0 && by_judge > 0, "{attributed:#?}");
    let report = env.report();
    let failures = report_line(&report, "failures");
    assert!(
        failures.starts_with(&format!(
            "failures    {total}: {by_path} attributed by path, {by_judge} by the judge · {across} across units"
        )),
        "{failures}\n{attributed:#?}"
    );
    let ended = named(&events, "run-ended");
    let figures = &ended[0]["figures"]["failures"];
    assert_eq!(figures["total"], total);
    assert_eq!(figures["by_path"], by_path);
    assert_eq!(figures["by_judge"], by_judge);
}

#[test]
fn a_failure_naming_a_test_by_its_tail_goes_to_the_unit_whose_rows_name_it() {
    let mut env = Env::trio();
    // `count` keeps its name and raises, so the whole suite, run from
    // pkg/, fails inside the pre-written pkg/tests/test_count.py
    env.script(
        r"pkg:U-001#1=copy+exec:printf '\ndef count(text):\n    raise ValueError(text)\n' >> pkg/tally/count.py",
    );
    run(&env, 0);
    let events = env.events();
    let suite = named(&events, "attributed")
        .into_iter()
        .find(|a| a["sdd"] == "pkg" && a["step"] == "test")
        .unwrap_or_else(|| panic!("{events:#?}"));
    assert_eq!(suite["placed"], "path");
    assert_eq!(strings(&suite["units"]), ["pkg:U-001"]);
    assert_eq!(repaired(&events), ["pkg:U-001"]);
}

#[test]
fn a_failure_naming_a_file_under_the_package_goes_to_its_owner() {
    let mut env = Env::trio();
    env.script("pkg:U-001#1=defect:named");
    run(&env, 0);
    let events = env.events();
    let attributed: Vec<&Value> = named(&events, "attributed")
        .into_iter()
        .filter(|a| a["sdd"] == "pkg")
        .collect();
    assert!(!attributed.is_empty(), "{events:#?}");
    for a in attributed {
        assert_eq!(a["placed"], "path", "{a}");
        assert_eq!(strings(&a["units"]), ["pkg:U-001"], "{a}");
    }
}
