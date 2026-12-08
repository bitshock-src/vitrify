//! `vitrify schema`: each schema in its frame, in parts, and refusals.

use assert_cmd::Command;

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

fn total_parts(first: &str) -> usize {
    let line = first.lines().next().unwrap();
    match line.split(" — part 1 of ").nth(1) {
        Some(rest) => rest.split(',').next().unwrap().parse().unwrap(),
        None => 1,
    }
}

/// Every part of the schema, checked against its frame.
fn check_parts(command: &str, args: &[&str]) {
    let first = stdout_of(args);
    let total = total_parts(&first);
    for k in 1..=total {
        let mut part_args = args.to_vec();
        let k_text = k.to_string();
        if total > 1 {
            part_args.extend(["--part", &k_text]);
        }
        let out = stdout_of(&part_args);
        let lines: Vec<&str> = out.lines().collect();
        let n = lines.len();
        assert!(out.len() <= 10 * 1024 && n <= 250, "{command} part {k}");
        assert!(lines[0].starts_with(command));
        assert!(lines[0].contains(&format!("{n} lines, {} bytes;", out.len())));
        assert!(lines[0].ends_with(&format!("ends with \"{}\"", lines[n - 1])));
        if total > 1 {
            assert!(lines[0].contains(&format!("part {k} of {total}")));
            let want = if k < total {
                format!("next: {command} --part {} —", k + 1)
            } else {
                "the last part —".to_string()
            };
            assert!(lines[n - 1].ends_with(&want), "{}", lines[n - 1]);
        } else {
            assert_eq!(lines[n - 1], format!("— end of {command} ({n} lines) —"));
        }
    }
}

#[test]
fn the_sdd_schema_is_the_default_and_prints_in_its_frame() {
    assert_eq!(stdout_of(&["schema"]), stdout_of(&["schema", "sdd"]));
    check_parts("vitrify schema sdd", &["schema", "sdd"]);
}

#[test]
fn the_tdd_schema_prints_in_its_frame() {
    check_parts("vitrify schema tdd", &["schema", "tdd"]);
    assert_ne!(stdout_of(&["schema", "tdd"]), stdout_of(&["schema", "sdd"]));
}

#[test]
fn settings_in_a_schema_are_filled() {
    for kind in ["sdd", "tdd"] {
        let out = stdout_of(&["schema", kind]);
        assert!(!out.contains("{{run."), "{kind}");
        assert!(!out.contains("{{lint."), "{kind}");
        assert!(!out.contains("{{mainline}}"), "{kind}");
        assert!(!out.contains("{{authoring."), "{kind}");
        assert!(!out.contains("{{approval:"), "{kind}");
    }
}

#[test]
fn a_part_that_does_not_exist_is_refused_with_exit_3() {
    let home = tempfile::tempdir().unwrap();
    let assert = vitrify(&home)
        .args(["schema", "tdd", "--part", "99"])
        .assert()
        .code(3);
    let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();
    let last = stderr.lines().last().unwrap();
    assert!(
        last.starts_with("error: `vitrify schema tdd` prints in "),
        "{last}"
    );
    assert!(last.contains("→ vitrify schema tdd"), "{last}");
    assert!(assert.get_output().stdout.is_empty());
}

#[test]
fn an_unknown_schema_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    vitrify(&home).args(["schema", "unit"]).assert().code(1);
}
