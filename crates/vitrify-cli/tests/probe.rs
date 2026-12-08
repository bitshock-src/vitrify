//! `vitrify probe`: it prints each change to the record and asks first; a
//! closed stdin or a "no" changes nothing, and `-y` applies (scenario 21).
//! A role whose flags the harness rejects fails it (scenario 22).

mod setup_kit;

use predicates::prelude::*;
use setup_kit::{Machine, stderr, stdout};

/// A set-up machine whose claude has been upgraded since `init`.
fn upgraded() -> Machine {
    let mut m = Machine::new(&["claude"]);
    m.set_up();
    m.with_env("STUB_VERSION_CLAUDE", "2.2.0 (Claude Code)");
    m
}

const CHANGE: &str = "change: probe.claude.version: 2.1.332 (Claude Code) → 2.2.0 (Claude Code)";

#[test]
fn probe_with_nothing_changed_says_so() {
    let m = Machine::new(&["claude"]);
    m.set_up();
    let before = m.config_text();
    let out = m.run_with_stdin(&["probe"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).ends_with(&format!("no changes to {}\n", m.config_path().display())));
    assert!(!stdout(&out).contains("change:"));
    assert_eq!(m.config_text(), before);
}

#[test]
fn a_closed_stdin_changes_nothing() {
    let m = upgraded();
    let before = m.config_text();
    let out = m.run_with_stdin(&["probe"], None);
    assert_eq!(out.status.code(), Some(2));
    let text = stdout(&out);
    assert!(text.contains(CHANGE), "{text}");
    assert!(
        text.ends_with(&format!(
            "nothing changed in {}\n",
            m.config_path().display()
        )),
        "{text}"
    );
    let err = stderr(&out);
    assert!(err.contains("apply 1 change to"), "the question: {err}");
    assert!(
        err.contains("vitrify probe -y applies without asking"),
        "{err}"
    );
    assert_eq!(m.config_text(), before);
}

#[test]
fn a_no_changes_nothing_and_a_yes_applies() {
    let m = upgraded();
    let before = m.config_text();
    let out = m.run_with_stdin(&["probe"], Some("n\n"));
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(m.config_text(), before);

    let out = m.run_with_stdin(&["probe"], Some("y\n"));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).ends_with("(1 change)\n"), "{}", stdout(&out));
    let after = m.config_text();
    assert_eq!(
        after,
        before.replace(
            "version = \"2.1.332 (Claude Code)\"",
            "version = \"2.2.0 (Claude Code)\""
        ),
        "only the record moved"
    );
}

#[test]
fn yes_applies_without_asking_and_keeps_the_users_edits() {
    let m = upgraded();
    // the file is the user's: an edited setting and a comment survive
    let edited = m
        .config_text()
        .replace("workers = 20 ", "workers = 4  # mine")
        .replace("[lint]", "# my note\n[lint]");
    std::fs::write(m.config_path(), &edited).unwrap();
    m.vitrify()
        .args(["probe", "-y"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains(CHANGE))
        .stderr(predicate::str::contains("apply").not());
    let after = m.config_text();
    assert!(after.contains("workers = 4  # mine"), "{after}");
    assert!(after.contains("# my note\n[lint]"), "{after}");
    assert!(
        after.contains("version = \"2.2.0 (Claude Code)\""),
        "{after}"
    );
    assert_eq!(after.matches("\n[probe]\n").count(), 1);
}

#[test]
fn probe_json_prints_the_record_and_the_changes() {
    let m = upgraded();
    let out = m.run_with_stdin(&["probe", "--json", "-y"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["applied"], true);
    assert_eq!(json["record"]["claude"]["version"], "2.2.0 (Claude Code)");
    assert_eq!(
        json["changes"],
        serde_json::json!([{"key": "probe.claude.version",
            "from": "2.1.332 (Claude Code)", "to": "2.2.0 (Claude Code)"}])
    );
    // with --json, stdout is the JSON alone
    assert!(stdout(&out).trim_start().starts_with('{'));
}

#[test]
fn a_role_whose_flags_the_harness_rejects_fails_probe() {
    // scenario 22: the harness rejects a flag after an upgrade
    let mut m = Machine::new(&["claude"]);
    m.set_up();
    m.with_env("STUB_REJECT", "--tools");
    let out = m.run_with_stdin(&["probe", "-y"], None);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("FAIL: claude generate:"), "{text}");
    assert!(text.contains("error: unknown option '--tools'"), "{text}");
    assert!(
        text.contains("ok: claude repair:"),
        "repair passes no --tools: {text}"
    );
    assert!(
        text.contains("change: probe.claude.generate.works: true → false"),
        "{text}"
    );
    let generate = &m.config()["probe"]["claude"]["generate"];
    assert_eq!(generate["works"].as_bool(), Some(false));
}

#[test]
fn a_legacy_opencode_profile_adapts_to_opencode_2() {
    let m = Machine::new(&["opencode"]);
    m.set_up();
    // a home file written by an older vitrify: OpenCode 1.x's --variant
    let edited = m.config_text().replace(
        "effort_flag = [\"--model\", \"{model}#{effort}\"]",
        "effort_flag = [\"--variant\", \"{effort}\"]",
    );
    assert_ne!(edited, m.config_text());
    std::fs::write(m.config_path(), edited).unwrap();

    let out = m.run_with_stdin(&["probe", "-y"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains("ok: opencode generate: --model opencode/deepseek-v4.1-flash-free#low"),
        "{text}"
    );
    assert!(!text.contains("--variant"), "{text}");
}

#[test]
fn probe_refuses_on_a_machine_init_has_not_set_up() {
    let m = Machine::new(&["claude"]);
    m.vitrify()
        .arg("probe")
        .assert()
        .code(3)
        .stderr(predicate::str::ends_with("→ vitrify init\n"));
    assert!(!m.config_path().exists());
}
