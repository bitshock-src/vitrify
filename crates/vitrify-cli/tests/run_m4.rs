//! `vitrify run` end to end: repair. Planted defects whose
//! failures name a path or none, the one repair session a failing SDD gets
//! per pass, questions, the repair budget and its bundle, and a failure that
//! waits for its upstream SDD. The stub worker plants the defects
//! (`fixtures/<fx>/defects/<kind>/…`); a repair of an SDD copies the
//! reference files of its whole scope unless its rules say otherwise.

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

/// The SDDs a repair session was dispatched for, sorted, once each.
fn repaired(events: &[Value]) -> Vec<String> {
    let mut sdds: Vec<String> = named(events, "dispatched")
        .iter()
        .filter(|e| e["role"] == "repair")
        .map(|e| {
            assert!(e.get("unit").is_none(), "a repair is the SDD's: {e}");
            e["sdd"].as_str().unwrap().to_string()
        })
        .collect();
    sdds.sort();
    sdds.dedup();
    sdds
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// The units the attributed failures of `sdd` point to, with the step.
fn leads(events: &[Value], sdd: &str) -> Vec<(String, Vec<String>)> {
    named(events, "attributed")
        .iter()
        .filter(|a| a["sdd"] == sdd)
        .map(|a| {
            (
                a["step"].as_str().unwrap().to_string(),
                strings(&a["units"]),
            )
        })
        .collect()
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
fn a_failing_row_gets_one_repair_session_that_fixes_it() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:row");
    let out = run(&env, 0);
    assert!(stdout(&out).contains("Complete."));
    let events = env.events();
    assert_eq!(repaired(&events), ["calc"]);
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
        .find(|(name, _)| name == "calc-repair-1")
        .expect("the repair's prompt");
    assert!(prompt.starts_with("vitrify repair calc\n"), "{prompt}");
    assert!(
        prompt.contains("SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_cli.py"),
        "{prompt}"
    );
    assert!(prompt.contains("FAIL"), "the failing row's tail:\n{prompt}");
    let leads = prompt.split("## Leads").nth(1).expect("a Leads section");
    assert!(
        leads
            .lines()
            .any(|l| l.starts_with("- row-") && l.contains("calc:U-004")),
        "{leads}"
    );
    let report = env.report();
    assert!(
        report.contains("repairs that fixed their failure: 1 of 1"),
        "{report}"
    );
    // the publish names the unit whose files the repair landed
    let subject = env.git(&["log", "-1", "--format=%s", "main"]);
    assert!(subject.contains("repaired U-004"), "{subject}");
}

#[test]
fn a_build_failure_naming_a_path_is_placed_on_its_owner() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:named");
    run(&env, 0);
    let events = env.events();
    let leads = leads(&events, "calc");
    assert!(!leads.is_empty(), "{events:#?}");
    for (_, units) in &leads {
        assert_eq!(units, &["calc:U-004"], "{leads:?}");
    }
    assert_eq!(leads[0].0, "build");
    assert_eq!(repaired(&events), ["calc"]);
}

#[test]
fn a_failure_no_path_explains_is_unplaced_and_its_repair_reads_it_whole() {
    let mut env = Env::calc();
    env.script("calc:U-003#1=defect:anon");
    run(&env, 0);
    let events = env.events();
    assert!(
        leads(&events, "calc")
            .iter()
            .any(|(_, units)| units.is_empty()),
        "{events:#?}"
    );
    assert_eq!(repaired(&events), ["calc"]);
    let prompts = env.prompts();
    let (_, prompt) = prompts
        .iter()
        .find(|(name, _)| name == "calc-repair-1")
        .expect("the repair's prompt");
    assert!(prompt.contains("placed on no unit"), "{prompt}");
    // the scope is named by path: every unit of calc, with what it owns
    assert!(prompt.contains("- `calc:U-003`"), "{prompt}");
    let report = env.report();
    assert!(report.contains(" unplaced · "), "{report}");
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
    assert_eq!(
        state["units"]["U-004"]["blocked"],
        serde_json::json!(["Q-001"]),
        "{state:#}"
    );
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
    assert_eq!(repaired(&events), ["a", "b"]);
}

#[test]
fn an_sdd_that_spends_its_budget_is_blocked_with_its_bundle_and_the_others_publish() {
    let mut env = Env::trio();
    // the generate session plants a defect, and each repair plants another,
    // a different one each time: every repair changes a file, none fixes it
    env.script("pkg:U-001#1=defect:row;pkg:repair#1=defect:anon;pkg:repair#2=defect:row");
    env.set("VITRIFY_RUN_REPAIR_CYCLES", "2");
    run(&env, 2);
    let report = env.report();
    let pkg = report_line(&report, "  pkg");
    assert!(
        pkg.contains("blocked    repair budget spent after 3 test passes"),
        "{report}"
    );
    assert!(pkg.contains(" · leads "), "{pkg}");
    assert!(
        report_line(&report, "  a ").contains("published"),
        "{report}"
    );
    assert!(
        report_line(&report, "  b ").contains("published"),
        "{report}"
    );
    assert!(
        report_line(&report, "  work").contains("refs/vitrify/work at"),
        "{report}"
    );
    let events = env.events();
    assert_eq!(repaired(&events), ["pkg"]);
    let pkg_passes = named(&events, "test-finished")
        .iter()
        .filter(|e| e["sdd"] == "pkg" && e.get("cancelled").is_none())
        .count();
    assert_eq!(pkg_passes, 3);
    // the bundle: Markdown for the agent, JSON for `vitrify repair`
    let dir = env.last_run().unwrap();
    let md = std::fs::read_to_string(dir.join("handoff/pkg.md")).unwrap();
    assert!(pkg.ends_with("/handoff/pkg.md"), "{pkg}");
    assert!(
        md.contains("repair budget spent after 3 test passes"),
        "{md}"
    );
    assert!(md.contains("vitrify repair pkg"), "{md}");
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("handoff/pkg.json")).unwrap())
            .unwrap();
    assert_eq!(json["sdd"], "pkg");
    assert_eq!(json["pass"], 3);
    let sessions: Vec<&str> = json["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["subject"].as_str().unwrap())
        .collect();
    assert_eq!(
        sessions.iter().filter(|s| **s == "pkg").count(),
        2,
        "both repairs: {sessions:?}"
    );
    let run_json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("run.json")).unwrap()).unwrap();
    assert!(
        run_json["handoff"]["pkg"]
            .as_str()
            .unwrap()
            .ends_with("/handoff/pkg.md")
    );
    assert!(run_json["work"]["head"].is_string(), "{run_json:#}");
}

#[test]
fn planted_defects_of_every_kind_each_reach_their_unit() {
    let mut env = Env::trio();
    env.script("a:U-002#1=defect:named;b:U-001#1=defect:row;pkg:U-002#1=defect:anon");
    run(&env, 0);
    let events = env.events();
    assert_eq!(repaired(&events), ["a", "b", "pkg"]);
    let points = |sdd: &str, unit: &str| {
        leads(&events, sdd)
            .iter()
            .any(|(_, units)| units == &[unit.to_string()])
    };
    assert!(points("a", "a:U-002"), "{events:#?}");
    assert!(points("b", "b:U-001"), "{events:#?}");
    let attributed = named(&events, "attributed");
    let count = |pred: &dyn Fn(&Value) -> bool| attributed.iter().filter(|a| pred(a)).count();
    let total = attributed.len();
    let by_path = count(&|a| !a["units"].as_array().unwrap().is_empty());
    let unplaced = total - by_path;
    let across = count(&|a| a["across_units"] == true);
    assert!(by_path > 0 && unplaced > 0, "{attributed:#?}");
    let report = env.report();
    let failures = report_line(&report, "failures");
    assert!(
        failures.starts_with(&format!(
            "failures    {total}: {by_path} placed by path, {unplaced} unplaced · {across} across units"
        )),
        "{failures}\n{attributed:#?}"
    );
    let ended = named(&events, "run-ended");
    let figures = &ended[0]["figures"]["failures"];
    assert_eq!(figures["total"], total);
    assert_eq!(figures["by_path"], by_path);
    assert_eq!(figures["unplaced"], unplaced);
}

#[test]
fn a_failure_naming_a_test_by_its_tail_points_to_the_unit_whose_rows_name_it() {
    let mut env = Env::trio();
    // `count` keeps its name and raises, so the whole suite, run from
    // pkg/, fails inside the pre-written pkg/tests/test_count.py
    env.script(
        r"pkg:U-001#1=copy+exec:printf '\ndef count(text):\n    raise ValueError(text)\n' >> pkg/tally/count.py",
    );
    run(&env, 0);
    let events = env.events();
    let suite = leads(&events, "pkg")
        .into_iter()
        .find(|(step, _)| step == "test")
        .unwrap_or_else(|| panic!("{events:#?}"));
    assert_eq!(suite.1, ["pkg:U-001"]);
    assert_eq!(repaired(&events), ["pkg"]);
}

#[test]
fn a_failure_naming_a_file_under_the_package_points_to_its_owner() {
    let mut env = Env::trio();
    env.script("pkg:U-001#1=defect:named");
    run(&env, 0);
    let events = env.events();
    let leads = leads(&events, "pkg");
    assert!(!leads.is_empty(), "{events:#?}");
    for (_, units) in &leads {
        assert_eq!(units, &["pkg:U-001"], "{leads:?}");
    }
}
