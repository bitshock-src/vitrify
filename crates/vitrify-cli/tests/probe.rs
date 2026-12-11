//! `vitrify probe`: it prints each change to the record and asks first; a
//! closed stdin or a "no" changes nothing, and `-y` applies. A role whose
//! flags the harness rejects fails it.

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
    // the harness rejects a flag after an upgrade
    let mut m = Machine::new(&["claude"]);
    m.set_up();
    m.with_env("STUB_REJECT", "--effort=medium");
    let out = m.run_with_stdin(&["probe", "-y"], None);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("FAIL: claude generate:"), "{text}");
    assert!(
        text.contains("error: option '--effort <value>' argument 'medium' is invalid."),
        "{text}"
    );
    assert!(
        text.contains("ok: claude repair:"),
        "repair passes another effort: {text}"
    );
    assert!(
        text.contains("change: probe.claude.generate.works: true → false"),
        "{text}"
    );
    let generate = &m.config()["probe"]["claude"]["generate"];
    assert_eq!(generate["works"].as_bool(), Some(false));
}

#[test]
fn an_opencode_older_than_the_floor_fails_and_is_not_probed_further() {
    let mut m = Machine::new(&["opencode"]);
    m.set_up();
    m.with_env("STUB_VERSION_OPENCODE", "2.4.2");
    let out = m.run_with_stdin(&["probe", "-y"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(
            "FAIL: opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs → opencode upgrade, then vitrify probe\n"
        ),
        "{text}"
    );
    // no session ran on it
    assert!(!text.contains("ok: opencode"), "{text}");
    assert!(!text.contains("opencode generate:"), "{text}");
    let record = &m.config()["probe"]["opencode"];
    assert_eq!(
        record["failure"].as_str(),
        Some("opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs")
    );
    assert!(record.get("headless").is_none());
}

#[test]
fn an_opencode_profile_that_spells_variant_is_refused() {
    let m = Machine::new(&["opencode"]);
    m.set_up();
    let edited = m.config_text().replace(
        "effort_flag = [\"--model\", \"{model}#{effort}\"]",
        "effort_flag = [\"--variant\", \"{effort}\"]",
    );
    assert_ne!(edited, m.config_text());
    std::fs::write(m.config_path(), &edited).unwrap();
    let out = m.run_with_stdin(&["probe", "-y"], None);
    assert_eq!(out.status.code(), Some(3));
    let err = stderr(&out);
    assert!(
        err.contains(
            "`harness.opencode.effort_flag` spells `--variant`, a flag OpenCode does not have"
        ),
        "{err}"
    );
    assert_eq!(m.config_text(), edited);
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

#[test]
fn a_check_tool_whose_shell_runs_anything_is_recorded_off() {
    // a CLI that ignores --permission-mode lets the refused call run: the
    // boundary does not hold, so runs give the role no check tool
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_IGNORE", "--permission-mode");
    let out = m.vitrify().arg("init").output().unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("· check tool off: its shell ran `touch vitrify-probe-denied`, so it is not confined to vitrify check"),
        "{text}"
    );
    let generate = &m.config()["probe"]["claude"]["generate"];
    assert_eq!(generate["works"].as_bool(), Some(true));
    assert_eq!(generate["check"].as_bool(), Some(false));
    // the run then gives generate no check tool: no Bash at all
    let cfg = vitrify_cli::config::load(&m.home, None, &[]).unwrap();
    let selected = vitrify_cli::harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap();
    let cmd = selected.command(
        vitrify_cli::harness::Role::Generate,
        "p",
        std::path::Path::new("/tmp"),
    );
    assert!(
        !cmd.args.iter().any(|a| a.contains("Bash")),
        "{:?}",
        cmd.args
    );
}
