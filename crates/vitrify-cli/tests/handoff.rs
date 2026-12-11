//! `vitrify run --handoff`: a failing SDD gets no repair session; it is
//! blocked with its handoff bundle, which a later plain run or `vitrify
//! repair` picks up from.

mod support;

use std::process::Output;

use serde_json::Value;
use support::Env;

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn run(env: &Env, args: &[&str], code: i32) -> Output {
    let out = env.vitrify(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "stdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    out
}

#[test]
fn a_handoff_run_blocks_a_failing_sdd_with_its_bundle_and_no_repair() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:row");
    let out = run(&env, &["run", "--handoff"], 2);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("· mode handoff ·"), "{stdout}");
    let events = env.events();
    assert_eq!(events[0]["mode"], "handoff");
    assert!(
        !events
            .iter()
            .any(|e| e["event"] == "dispatched" && e["role"] == "repair"),
        "no repair session in a handoff run"
    );
    let report = env.report();
    let line = report
        .lines()
        .find(|l| l.starts_with("  calc"))
        .unwrap()
        .to_string();
    assert!(line.contains("blocked    handed off: row `"), "{report}");
    assert!(line.contains(" · leads U-004 · "), "{line}");
    assert!(line.ends_with("/handoff/calc.md"), "{line}");
    assert!(
        report.contains("  work   refs/vitrify/work at "),
        "the work branch is kept: {report}"
    );

    // the bundle, as Markdown and as JSON
    let dir = env.last_run().unwrap();
    let md = std::fs::read_to_string(dir.join("handoff/calc.md")).unwrap();
    for heading in [
        "# Handoff: calc",
        "## Failing steps",
        "## Leads",
        "## Units in scope",
        "## Sessions",
    ] {
        assert!(md.contains(heading), "{heading}:\n{md}");
    }
    assert!(md.contains("- Reproduce: `cd "), "{md}");
    assert!(md.contains("calc:U-004"), "{md}");
    assert!(md.contains("vitrify repair calc"), "the next steps:\n{md}");
    assert!(md.contains("vitrify edit"), "{md}");
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("handoff/calc.json")).unwrap())
            .unwrap();
    assert_eq!(json["format"], 1);
    assert_eq!(json["sdd"], "calc");
    assert_eq!(json["pass"], 1);
    assert!(
        json["cause"].as_str().unwrap().starts_with("handed off: "),
        "{json:#}"
    );
    let step = &json["steps"][0];
    assert!(
        step["command"].as_str().unwrap().contains("unittest"),
        "{step}"
    );
    let reproduce = step["reproduce"].as_str().unwrap();
    assert!(
        reproduce.starts_with("cd ") && reproduce.ends_with(step["command"].as_str().unwrap()),
        "{reproduce}"
    );
    assert!(!step["tail"].as_str().unwrap().is_empty());
    let scope: Vec<&str> = json["scope"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["unit"].as_str().unwrap())
        .collect();
    assert_eq!(
        scope,
        ["calc:U-001", "calc:U-002", "calc:U-003", "calc:U-004"]
    );
    // each generate session, with the diff of what it landed
    let sessions = json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 4);
    let u004 = sessions
        .iter()
        .find(|a| a["subject"] == "calc:U-004")
        .unwrap();
    assert!(
        u004["diff"].as_str().unwrap().contains("calc/__main__.py"),
        "{u004:#}"
    );
    let run_json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run_json["mode"], "handoff");
    // each role's model, effort, brief and tools, in the records and the header
    let roles: Vec<&str> = run_json["roles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["generate", "repair"]);
    assert_eq!(events[0]["roles"], run_json["roles"]);
    assert!(stdout.contains("Roles: generate "), "{stdout}");
    assert!(
        env.report().contains("\nroles       generate "),
        "{}",
        env.report()
    );
    assert!(
        run_json["handoff"]["calc"]
            .as_str()
            .unwrap()
            .ends_with("/handoff/calc.md")
    );
}

#[test]
fn a_plain_run_after_a_handoff_repairs_from_the_work_branch() {
    let mut env = Env::calc();
    env.script("calc:U-004#1=defect:row");
    run(&env, &["run", "--handoff"], 2);
    run(&env, &["run"], 0);
    let events = env.events();
    assert_eq!(events[0]["mode"], "repair");
    // the units landed in the handoff run are carried, not generated again
    assert!(
        !events
            .iter()
            .any(|e| e["event"] == "dispatched" && e["role"] == "generate"),
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e["event"] == "dispatched" && e["role"] == "repair" && e["sdd"] == "calc")
    );
    assert!(env.report().starts_with("Complete.\n"), "{}", env.report());
}
