//! `vitrify brief`: the index, each brief in its frame, parts, and refusals.

use assert_cmd::Command;
use vitrify_core::content::{BRIEFS, Settings};

/// The binary, with a home `vitrify init` has set up.
fn vitrify(home: &tempfile::TempDir) -> Command {
    std::fs::write(
        home.path().join("config.toml"),
        vitrify_cli::config::DEFAULT_CONFIG,
    )
    .unwrap();
    let mut cmd = Command::cargo_bin("vitrify").unwrap();
    cmd.env("VITRIFY_HOME", home.path());
    cmd
}

fn stdout_of(args: &[&str]) -> String {
    let home = tempfile::tempdir().unwrap();
    let out = vitrify(&home)
        .args(args)
        .assert()
        .success()
        .get_output()
        .clone();
    String::from_utf8(out.stdout).unwrap()
}

fn stdout_with_approval(args: &[&str], approval: &str) -> String {
    let home = tempfile::tempdir().unwrap();
    let out = vitrify(&home)
        .env("VITRIFY_AUTHORING_APPROVAL", approval)
        .args(args)
        .assert()
        .success()
        .get_output()
        .clone();
    String::from_utf8(out.stdout).unwrap()
}

/// Every part of one brief or schema, with `authoring.approval` in force.
fn all_parts_with_approval(args: &[&str], approval: &str) -> String {
    let first = stdout_with_approval(args, approval);
    let line = first.lines().next().unwrap();
    let total: usize = match line.split(" — part 1 of ").nth(1) {
        Some(rest) => rest.split(',').next().unwrap().parse().unwrap(),
        None => 1,
    };
    let mut parts = vec![first];
    for k in 2..=total {
        let k = k.to_string();
        let mut part_args = args.to_vec();
        part_args.extend(["--part", k.as_str()]);
        parts.push(stdout_with_approval(&part_args, approval));
    }
    parts.join("\n")
}

/// The frame's first and last lines agree with the real output.
fn assert_framed(command: &str, out: &str) {
    let lines: Vec<&str> = out.lines().collect();
    let n = lines.len();
    assert!(out.ends_with('\n'));
    assert!(lines[0].starts_with(command), "{}", lines[0]);
    assert!(
        lines[0].contains(&format!("{n} lines, {} bytes;", out.len())),
        "{} for {n} lines, {} bytes",
        lines[0],
        out.len()
    );
    assert!(lines[0].ends_with(&format!("ends with \"{}\"", lines[n - 1])));
    assert!(lines[n - 1].starts_with("— end of "));
    assert!(out.len() <= 10 * 1024 && n <= 250);
}

#[test]
fn the_index_lists_the_five_briefs_and_who_reads_each() {
    let out = stdout_of(&["brief"]);
    assert_framed("vitrify brief", &out);
    for b in &BRIEFS {
        assert!(out.contains(&format!("| `{}` |", b.task)), "{}", b.task);
    }
    assert_eq!(BRIEFS.len(), 5);
}

#[test]
fn every_brief_prints_in_its_frame_with_its_settings_filled() {
    for b in &BRIEFS {
        let command = format!("vitrify brief {}", b.task);
        let first = stdout_of(&["brief", b.task]);
        assert_framed_part(&command, &first);
        assert!(
            !first.contains("{{run.") && !first.contains("{{approval:"),
            "{}: setting left unfilled",
            b.task
        );
    }
}

#[test]
fn authoring_approval_selects_the_sign_off_wording_in_briefs_and_schemas() {
    for task in ["author", "change"] {
        let args = ["brief", task];
        let human = all_parts_with_approval(&args, "human");
        let agent = all_parts_with_approval(&args, "agent");
        assert!(!human.contains("{{approval:"), "{task}: {human}");
        assert!(!agent.contains("{{approval:"), "{task}: {agent}");
        assert!(
            human.contains("Set `status: Approved` only when the human says it is approved."),
            "{task}: {human}"
        );
        assert!(
            agent.contains(
                "Set `status: Approved` yourself once the TDD meets every readiness criterion"
            ),
            "{task}: {agent}"
        );
        assert!(
            !agent.contains("only when the human says it is approved"),
            "{agent}"
        );
    }

    let human = all_parts_with_approval(&["schema", "tdd"], "human");
    let agent = all_parts_with_approval(&["schema", "tdd"], "agent");
    assert!(!human.contains("{{approval:"), "{human}");
    assert!(!agent.contains("{{approval:"), "{agent}");
    assert!(human.contains("Only the human who owns the design sets `Approved`."));
    assert!(agent.contains("Approved again by the agent"));
}

/// `assert_framed` for a document that may print in parts.
fn assert_framed_part(command: &str, out: &str) {
    let first = out.lines().next().unwrap();
    if first.contains(" — part 1 of ") {
        let lines: Vec<&str> = out.lines().collect();
        assert!(first.contains(&format!("{} lines, {} bytes;", lines.len(), out.len())));
        assert!(lines.last().unwrap().contains("next: "), "{command}");
    } else {
        assert_framed(command, out);
    }
}

#[test]
fn a_brief_prints_the_same_with_or_without_part_one() {
    for b in &BRIEFS {
        assert_eq!(
            stdout_of(&["brief", b.task]),
            stdout_of(&["brief", b.task, "--part", "1"])
        );
    }
}

#[test]
fn every_part_of_the_author_brief_prints_and_names_the_next() {
    let first = stdout_of(&["brief", "author"]);
    let line = first.lines().next().unwrap();
    let total: usize = match line.split(" — part 1 of ").nth(1) {
        Some(rest) => rest.split(',').next().unwrap().parse().unwrap(),
        None => 1,
    };
    for k in 1..=total {
        let out = stdout_of(&["brief", "author", "--part", &k.to_string()]);
        assert!(out.len() <= 10 * 1024 && out.lines().count() <= 250);
        let last = out.lines().last().unwrap();
        if k < total {
            assert!(last.ends_with(&format!("next: vitrify brief author --part {} —", k + 1)));
        }
    }
}

#[test]
fn an_unknown_task_is_refused_naming_the_index() {
    let home = tempfile::tempdir().unwrap();
    let assert = vitrify(&home).args(["brief", "onboard"]).assert().code(3);
    let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();
    let last = stderr.lines().last().unwrap();
    assert_eq!(last, "error: no brief is named `onboard` → vitrify brief");
    assert!(assert.get_output().stdout.is_empty());
}

#[test]
fn a_part_that_does_not_exist_is_refused_naming_the_first_part() {
    let home = tempfile::tempdir().unwrap();
    for part in ["0", "99"] {
        let assert = vitrify(&home)
            .args(["brief", "generate", "--part", part])
            .assert()
            .code(3);
        let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();
        let last = stderr.lines().last().unwrap();
        assert!(
            last.starts_with("error: `vitrify brief generate` prints in one part"),
            "{last}"
        );
        assert!(last.ends_with("→ vitrify brief generate"), "{last}");
    }
    vitrify(&home)
        .args(["brief", "--part", "2"])
        .assert()
        .code(3);
}

#[test]
fn the_settings_the_briefs_are_filled_from_are_every_setting() {
    let defaults = vitrify_cli::config::Settings::default();
    let settings: Settings = vitrify_cli::cmd::brief::settings_of(&defaults);
    let keys: Vec<&str> = settings.keys().map(String::as_str).collect();
    let mut expected = vitrify_core::content::SETTING_KEYS.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected);
    assert_eq!(settings["run.workers"], "20");
    assert_eq!(settings["lint.readset_budget_bytes"], "65536");
    assert_eq!(settings["authoring.approval"], "human");
}

#[test]
fn a_session_brief_prints_lean_by_default_and_strict_on_request_with_every_tools_text() {
    for task in ["generate", "repair"] {
        let lean = stdout_of(&["brief", task]);
        let strict = stdout_of(&["brief", task, "--variant", "strict"]);
        assert_eq!(stdout_of(&["brief", task, "--variant", "lean"]), lean);
        assert_ne!(lean, strict, "{task}");
        for out in [&lean, &strict] {
            assert!(
                out.contains("vitrify check"),
                "{task}: the check tool's text"
            );
            assert!(out.contains("subagents"), "{task}: the agents tool's text");
            assert!(
                !out.contains("Run nothing"),
                "{task}: printed with every tool"
            );
            for tag in ["{{#", "{{^", "{{/", "{{run."] {
                assert!(!out.contains(tag), "{task}: {tag}");
            }
        }
        assert!(
            strict.contains("follow the Approach unless it contradicts something binding")
                || strict.contains("Follow the Approach unless it contradicts something binding"),
            "{task}: {strict}"
        );
    }
}

#[test]
fn a_variant_of_a_brief_without_variants_is_refused() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        vec!["brief", "run", "--variant", "strict"],
        vec!["brief", "--variant", "lean"],
    ] {
        let assert = vitrify(&home).args(&args).assert().code(3);
        let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();
        assert!(
            stderr
                .lines()
                .last()
                .unwrap()
                .ends_with("→ vitrify brief generate --variant strict"),
            "{stderr}"
        );
    }
}
