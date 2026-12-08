//! `vitrify lint` over temporary git repositories made from the calc
//! fixture: clean, findings, notes, the working tree, JSON, and refusals.

mod git_util;

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use git_util::{commit_all, git, write};

/// The settings variables a developer's shell might set.
const SETTING_VARS: [&str; 10] = [
    "VITRIFY_MAINLINE",
    "VITRIFY_AUTHORING_APPROVAL",
    "VITRIFY_RUN_WORKERS",
    "VITRIFY_RUN_JOBS",
    "VITRIFY_RUN_SESSION_TIMEOUT_MINUTES",
    "VITRIFY_RUN_REPAIR_ATTEMPTS",
    "VITRIFY_RUN_REPAIR_CYCLES",
    "VITRIFY_RUN_WORKTREE_DIR",
    "VITRIFY_LINT_READSET_BUDGET_BYTES",
    "VITRIFY_HARNESS_PREFERRED",
];

struct Machine {
    tmp: tempfile::TempDir,
}

impl Machine {
    /// A set-up home and a commit of the calc fixture at `<tmp>/repo`.
    fn calc() -> Machine {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::write(
            home.join("config.toml"),
            vitrify_cli::config::DEFAULT_CONFIG,
        )
        .unwrap();
        let m = Machine { tmp };
        let root = m.root();
        std::fs::create_dir(&root).unwrap();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/calc/repo"),
            &root,
        );
        git(&root, &["init", "-q", "-b", "main"]);
        commit_all(&root, "calc");
        m
    }

    fn root(&self) -> PathBuf {
        self.tmp.path().join("repo")
    }

    /// `vitrify lint <args>` in `dir`.
    fn lint_in(&self, dir: &Path, args: &[&str]) -> std::process::Output {
        let mut cmd = Command::cargo_bin("vitrify").unwrap();
        for v in SETTING_VARS {
            cmd.env_remove(v);
        }
        cmd.env("VITRIFY_HOME", self.tmp.path().join("home"))
            .current_dir(dir)
            .arg("lint")
            .args(args)
            .output()
            .unwrap()
    }

    fn lint(&self, args: &[&str]) -> (i32, String) {
        let out = self.lint_in(&self.root(), args);
        let stdout = String::from_utf8(out.stdout).unwrap();
        (out.status.code().unwrap(), stdout)
    }

    fn edit(&self, rel: &str, from: &str, to: &str) {
        let path = self.root().join(rel);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{rel} has no {from:?}");
        std::fs::write(path, text.replacen(from, to, 1)).unwrap();
    }
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

const SDD: &str = "specs/calc/sdd.md";

#[test]
fn calc_is_clean() {
    let m = Machine::calc();
    assert_eq!(m.lint(&[]), (0, "lint clean: 1 SDD\n".to_string()));
}

#[test]
fn an_uncommitted_edit_is_seen_and_ignored_files_are_not() {
    let m = Machine::calc();
    write(&m.root(), "calc/stray.py", "x = 1\n");
    write(&m.root(), "calc/__pycache__/errors.cpython-312.pyc", "");
    let (code, out) = m.lint(&[]);
    assert_eq!(code, 2);
    assert_eq!(
        out,
        "calc: [L3] calc/stray.py: is under a scope root, but no unit owns it and it is neither a test nor unmanaged → add it to a unit's `owns`, to `tests:` or to `unmanaged:`, or delete it\n"
    );
}

#[test]
fn notes_alone_are_clean() {
    let m = Machine::calc();
    m.edit(SDD, "inputs: []\n", "");
    let (code, out) = m.lint(&[]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "calc: [note] inputs: is left out: any change outside the scope roots re-tests this SDD → list what the commands read outside the scope roots in `inputs:`, or write `inputs: []` for nothing\nlint clean: 1 SDD\n"
    );
}

#[test]
fn the_budget_comes_from_the_settings() {
    let m = Machine::calc();
    let out = {
        let mut cmd = Command::cargo_bin("vitrify").unwrap();
        for v in SETTING_VARS {
            cmd.env_remove(v);
        }
        cmd.env("VITRIFY_HOME", m.tmp.path().join("home"))
            .env("VITRIFY_LINT_READSET_BUDGET_BYTES", "1024")
            .current_dir(m.root())
            .arg("lint")
            .output()
            .unwrap()
    };
    assert_eq!(out.status.code(), Some(2));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    for (line, unit) in stdout.lines().zip(["U-001", "U-002", "U-003", "U-004"]) {
        assert!(
            line.starts_with(&format!("calc: [L5] {unit} reading set: is ")),
            "{line}"
        );
        assert!(line.contains("over the budget of 1024 by"), "{line}");
    }
}

#[test]
fn two_sdds_that_depend_on_each_other_are_an_error_in_both() {
    // scenario 26, the lint half
    let m = Machine::calc();
    let other = std::fs::read_to_string(m.root().join(SDD))
        .unwrap()
        .replace("sdd: calc", "sdd: ops")
        .replace("scope_roots: [calc/, tests/]", "scope_roots: [ops/]")
        .replace("tests: [tests/]\n", "")
        .replace("unmanaged: [calc/__init__.py]\n", "")
        .replace("inputs: []\n", "inputs: []\ndepends_on: [calc]\n");
    write(&m.root(), "specs/ops/sdd.md", &other);
    m.edit(SDD, "inputs: []\n", "inputs: []\ndepends_on: [ops]\n");
    let (code, out) = m.lint(&[]);
    assert_eq!(code, 2);
    let fix = "break the cycle: move the shared code into an SDD they all depend on, or read the other side through a contract only";
    assert_eq!(
        out,
        format!(
            "calc: [L4] cycle calc → ops → calc: SDDs may not depend on each other in a cycle → {fix}\n\
             ops: [L4] cycle calc → ops → calc: SDDs may not depend on each other in a cycle → {fix}\n"
        )
    );
}

#[test]
fn an_sdd_at_schema_2_2_is_refused_by_name() {
    // scenario 18, the lint half
    let m = Machine::calc();
    write(
        &m.root(),
        "specs/old/sdd.md",
        "---\nsdd: old\nschema_version: 2.2\nversion: 1.0.0\n---\n",
    );
    let (code, out) = m.lint(&[]);
    assert_eq!(code, 2);
    assert_eq!(
        out,
        "old: [L1] specs/old/sdd.md:3: schema_version `2.2` is not 3.0 → rewrite the SDD in schema 3.0 and set `schema_version: 3.0` (`vitrify schema sdd`)\n"
    );
}

#[test]
fn json_is_one_object_with_every_finding() {
    let m = Machine::calc();
    m.edit(SDD, "inputs: []\n", "");
    write(&m.root(), "calc/stray.py", "x = 1\n");
    let (code, out) = m.lint(&["--json"]);
    assert_eq!(code, 2);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "clean": false,
            "sdds": 1,
            "errors": 1,
            "notes": 1,
            "findings": [
                {
                    "slug": "calc",
                    "check": "L3",
                    "subject": "calc/stray.py",
                    "cause": "is under a scope root, but no unit owns it and it is neither a test nor unmanaged",
                    "fix": "add it to a unit's `owns`, to `tests:` or to `unmanaged:`, or delete it",
                    "severity": "error"
                },
                {
                    "slug": "calc",
                    "check": "note",
                    "subject": "inputs",
                    "cause": "is left out: any change outside the scope roots re-tests this SDD",
                    "fix": "list what the commands read outside the scope roots in `inputs:`, or write `inputs: []` for nothing",
                    "severity": "note"
                }
            ]
        })
    );
    // keys in a fixed order, and the same bytes every time
    assert!(out.starts_with("{\n  \"clean\": false,\n  \"sdds\": 1,\n  \"errors\": 1,\n  \"notes\": 1,\n  \"findings\": ["));
    assert!(out.ends_with("}\n"));
    assert_eq!(m.lint(&["--json"]).1, out);
}

#[test]
fn json_of_a_clean_spec() {
    let m = Machine::calc();
    let (code, out) = m.lint(&["--json"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "{\n  \"clean\": true,\n  \"sdds\": 1,\n  \"errors\": 0,\n  \"notes\": 0,\n  \"findings\": []\n}\n"
    );
}

#[test]
fn outside_a_git_repository_lint_refuses_naming_the_fix() {
    let m = Machine::calc();
    let outside = m.tmp.path().join("plain");
    std::fs::create_dir(&outside).unwrap();
    let out = m.lint_in(&outside, &[]);
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    let last = stderr.lines().last().unwrap();
    assert!(
        last.starts_with("error: ") && last.contains("is not in a git repository → run vitrify inside a git repository (`git init` makes one)"),
        "{stderr}"
    );
}
