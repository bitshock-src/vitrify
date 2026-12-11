//! `vitrify new`: each template with its placeholders filled, next free ids
//! that are never reused, the bundle a unit goes into, and refusals. Every
//! test runs in a temporary git repository and a temporary vitrify home.

mod git_util;

use std::path::Path;

use assert_cmd::Command;
use git_util::{Fixture, repo};

/// The binary with a home `vitrify init` has set up, run in `cwd`.
fn vitrify(home: &tempfile::TempDir, cwd: &Path) -> Command {
    std::fs::write(
        home.path().join("config.toml"),
        vitrify_cli::config::DEFAULT_CONFIG,
    )
    .unwrap();
    let mut cmd = Command::cargo_bin("vitrify").unwrap();
    cmd.env("VITRIFY_HOME", home.path()).current_dir(cwd);
    cmd
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn last_error(&self) -> &str {
        self.stderr.lines().last().unwrap_or("")
    }
}

fn run(home: &tempfile::TempDir, cwd: &Path, args: &[&str]) -> Out {
    let out = vitrify(home, cwd).args(args).output().unwrap();
    Out {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn new_ok(home: &tempfile::TempDir, cwd: &Path, args: &[&str]) -> Out {
    let mut full = vec!["new"];
    full.extend_from_slice(args);
    let out = run(home, cwd, &full);
    assert_eq!(out.code, 0, "vitrify new {args:?}: {}", out.stderr);
    out
}

fn new_refused(home: &tempfile::TempDir, cwd: &Path, args: &[&str]) -> Out {
    let mut full = vec!["new"];
    full.extend_from_slice(args);
    let out = run(home, cwd, &full);
    assert_eq!(out.code, 3, "vitrify new {args:?}: {}", out.stderr);
    assert!(out.stdout.is_empty(), "{}", out.stdout);
    assert!(out.last_error().starts_with("error: "), "{}", out.stderr);
    assert!(out.last_error().contains(" → "), "{}", out.stderr);
    out
}

#[test]
fn a_tdd_is_written_beside_the_working_directory() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    let out = new_ok(&home, &fx.root, &["tdd", "checkout-flow"]);
    assert_eq!(out.stdout, "checkout-flow.md\n");
    assert!(
        out.stderr
            .starts_with("next: fill checkout-flow.md per `vitrify schema tdd`")
    );
    assert!(out.stderr.contains("authoring.approval"), "{}", out.stderr);
    let text = fx.read("checkout-flow.md");
    assert!(
        text.starts_with("---\ntdd: checkout-flow\ntitle: Checkout Flow\nstatus: Draft\n---\n")
    );
    assert!(!text.contains("{{"));
}

#[test]
fn a_tdd_needs_no_repository() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    new_ok(&home, dir.path(), &["tdd", "alone"]);
    assert!(dir.path().join("alone.md").is_file());
}

#[test]
fn an_existing_file_is_refused_with_exit_3_and_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    fx.write("calc.md", "mine\n");
    let out = new_refused(&home, &fx.root, &["tdd", "calc"]);
    assert!(
        out.last_error().starts_with("error: calc.md exists → "),
        "{}",
        out.stderr
    );
    assert_eq!(fx.read("calc.md"), "mine\n");
}

#[test]
fn a_name_that_is_not_a_slug_is_refused_with_its_fix() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    for bad in ["Checkout_Core", "a.b", "UPPER"] {
        let out = new_refused(&home, &fx.root, &["tdd", bad]);
        assert!(
            out.last_error()
                .starts_with(&format!("error: `{bad}` is not a slug → use lowercase")),
            "{}",
            out.stderr
        );
    }
    let out = new_refused(&home, &fx.root, &["tdd", "Checkout_Core"]);
    assert!(
        out.last_error().ends_with("such as `checkout-core`"),
        "{}",
        out.stderr
    );
    assert!(!fx.root.join("Checkout_Core.md").exists());
}

#[test]
fn an_sdd_is_a_bundle_with_sdd_md_and_decisions_md() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    let out = new_ok(&home, &fx.root, &["sdd", "checkout-core"]);
    assert_eq!(
        out.stdout,
        "checkout-core/sdd.md\ncheckout-core/decisions.md\n"
    );
    assert!(
        out.stderr.contains("per `vitrify schema sdd`"),
        "{}",
        out.stderr
    );
    let sdd = fx.read("checkout-core/sdd.md");
    assert!(sdd.contains("sdd: checkout-core\n"));
    assert!(sdd.contains("schema_version: 4.0\n"));
    assert!(sdd.contains("scope_roots: [src/checkout-core/, tests/checkout-core/]"));
    assert!(sdd.contains("tdd: ../checkout-core.md\n"));
    assert!(!sdd.contains("{{"));
    let decisions = fx.read("checkout-core/decisions.md");
    assert!(decisions.starts_with("# Decisions and questions: Checkout Core\n"));
    assert!(!fx.root.join("checkout-core/units").exists());
}

#[test]
fn an_sdd_names_the_tdd_whose_slug_is_its_name_by_a_relative_path() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    fx.write(
        "docs/tdd/checkout.md",
        "---\ntdd: checkout\ntitle: Checkout\nstatus: Approved\n---\n\n# Checkout\n",
    );
    fx.write(
        "docs/tdd/ui.md",
        "---\ntdd: ui\ntitle: Ui\nstatus: Draft\n---\n",
    );
    new_ok(&home, &fx.root, &["sdd", "checkout"]);
    assert!(
        fx.read("checkout/sdd.md")
            .contains("tdd: ../docs/tdd/checkout.md\n")
    );

    // from a subdirectory: the path climbs out of it
    std::fs::create_dir_all(fx.root.join("specs/deep")).unwrap();
    let out = new_ok(&home, &fx.root.join("specs/deep"), &["sdd", "ui"]);
    assert_eq!(out.stdout, "ui/sdd.md\nui/decisions.md\n");
    assert!(
        fx.read("specs/deep/ui/sdd.md")
            .contains("tdd: ../../../docs/tdd/ui.md\n")
    );
}

#[test]
fn an_sdd_with_no_matching_tdd_names_the_sibling_file() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    fx.write(
        "docs/tdd/billing.md",
        "---\ntdd: billing\ntitle: B\nstatus: Draft\n---\n",
    );
    new_ok(&home, &fx.root, &["sdd", "checkout"]);
    assert!(fx.read("checkout/sdd.md").contains("tdd: ../checkout.md\n"));

    // and outside a repository
    let dir = tempfile::tempdir().unwrap();
    new_ok(&home, dir.path(), &["sdd", "lonely"]);
    let text = std::fs::read_to_string(dir.path().join("lonely/sdd.md")).unwrap();
    assert!(text.contains("tdd: ../lonely.md\n"));
}

#[test]
fn an_sdd_directory_that_exists_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    fx.write("calc/notes.md", "mine\n");
    let out = new_refused(&home, &fx.root, &["sdd", "calc"]);
    assert!(
        out.last_error().starts_with("error: calc exists → "),
        "{}",
        out.stderr
    );
    assert!(!fx.root.join("calc/sdd.md").exists());
}

#[test]
fn an_sdd_slug_another_sdd_has_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    new_ok(&home, &fx.root, &["sdd", "calc"]);
    std::fs::create_dir_all(fx.root.join("specs")).unwrap();
    let out = new_refused(&home, &fx.root.join("specs"), &["sdd", "calc"]);
    assert!(
        out.last_error()
            .starts_with("error: an SDD `calc` exists at calc → "),
        "{}",
        out.stderr
    );
    assert!(!fx.root.join("specs/calc").exists());
}

/// A repository with the SDD `calc`, not yet committed.
fn with_calc() -> (tempfile::TempDir, Fixture) {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    new_ok(&home, &fx.root, &["sdd", "calc"]);
    (home, fx)
}

#[test]
fn units_and_contracts_take_the_next_free_id_in_the_only_sdd() {
    let (home, fx) = with_calc();
    let out = new_ok(&home, &fx.root, &["unit", "token-stream"]);
    assert_eq!(out.stdout, "calc/units/U-001-token-stream.md\n");
    let out = new_ok(&home, &fx.root, &["unit", "parser"]);
    assert_eq!(out.stdout, "calc/units/U-002-parser.md\n");
    let out = new_ok(&home, &fx.root, &["contract", "token-surface"]);
    assert_eq!(out.stdout, "calc/contracts/C-001-token-surface.md\n");
    new_ok(&home, &fx.root, &["contract", "ast"]);
    assert!(fx.root.join("calc/contracts/C-002-ast.md").is_file());

    let unit = fx.read("calc/units/U-002-parser.md");
    assert!(unit.starts_with("---\nunit: U-002\ntitle: Parser\n"));
    assert!(unit.contains("**U-002.R1**"));
    assert!(!unit.contains("{{"));
    let contract = fx.read("calc/contracts/C-001-token-surface.md");
    assert!(contract.starts_with("# C-001 — Token Surface\n"));
    assert!(!contract.contains("{{"));
    assert!(out.stderr.contains("then vitrify lint"), "{}", out.stderr);
}

#[test]
fn ids_are_never_reused_after_a_file_is_deleted_or_a_unit_is_recorded() {
    let (home, fx) = with_calc();
    new_ok(&home, &fx.root, &["unit", "a"]);
    new_ok(&home, &fx.root, &["unit", "b"]);
    std::fs::remove_file(fx.root.join("calc/units/U-002-b.md")).unwrap();
    // U-002 is free in the files, but the highest is still U-001
    new_ok(&home, &fx.root, &["unit", "c"]);
    assert!(fx.root.join("calc/units/U-002-c.md").is_file());

    // a unit only state.json knows keeps its id
    fx.write(
        "calc/state.json",
        "{\n  \"format\": 4,\n  \"units\": {\n    \"U-009\": {\n      \"blocked\": [\"Q-001\"]\n    }\n  }\n}\n",
    );
    let out = new_ok(&home, &fx.root, &["unit", "d"]);
    assert_eq!(out.stdout, "calc/units/U-010-d.md\n");

    // a file whose name carries a higher id counts, parsed or not
    fx.write("calc/units/U-020-odd.md", "no front matter\n");
    let out = new_ok(&home, &fx.root, &["unit", "e"]);
    assert_eq!(out.stdout, "calc/units/U-021-e.md\n");

    // contracts count their own files only
    let out = new_ok(&home, &fx.root, &["contract", "first"]);
    assert_eq!(out.stdout, "calc/contracts/C-001-first.md\n");
}

#[test]
fn the_path_is_printed_relative_to_the_working_directory() {
    let (home, fx) = with_calc();
    std::fs::create_dir_all(fx.root.join("elsewhere/deep")).unwrap();
    let out = new_ok(&home, &fx.root.join("elsewhere/deep"), &["unit", "u"]);
    assert_eq!(out.stdout, "../../calc/units/U-001-u.md\n");
    let out = new_ok(&home, &fx.root.join("calc"), &["unit", "v"]);
    assert_eq!(out.stdout, "units/U-002-v.md\n");
}

#[test]
fn several_sdds_need_sdd_to_say_which() {
    let (home, fx) = with_calc();
    new_ok(&home, &fx.root, &["sdd", "web"]);
    let out = new_refused(&home, &fx.root, &["unit", "u"]);
    assert!(
        out.last_error()
            .starts_with("error: the working tree has several SDDs: calc, web → pass --sdd <slug>"),
        "{}",
        out.stderr
    );
    let out = new_ok(&home, &fx.root, &["unit", "u", "--sdd", "web"]);
    assert_eq!(out.stdout, "web/units/U-001-u.md\n");
    let out = new_ok(&home, &fx.root, &["contract", "c", "--sdd", "calc"]);
    assert_eq!(out.stdout, "calc/contracts/C-001-c.md\n");
}

#[test]
fn an_unknown_sdd_and_no_sdd_are_refused_with_their_fixes() {
    let (home, fx) = with_calc();
    let out = new_refused(&home, &fx.root, &["unit", "u", "--sdd", "nope"]);
    assert!(
        out.last_error()
            .starts_with("error: the working tree has no SDD `nope` → --sdd one of: calc"),
        "{}",
        out.stderr
    );
    let bare = repo();
    let out = new_refused(&home, &bare.root, &["unit", "u"]);
    assert!(
        out.last_error().ends_with("→ vitrify new sdd <slug>"),
        "{}",
        out.stderr
    );
    let out = new_refused(&home, &bare.root, &["contract", "c", "--sdd", "calc"]);
    assert!(
        out.last_error().ends_with("→ vitrify new sdd calc"),
        "{}",
        out.stderr
    );
}

#[test]
fn a_unit_outside_a_repository_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = new_refused(&home, dir.path(), &["unit", "u"]);
    assert!(
        out.last_error()
            .starts_with("error: cannot open the repository"),
        "{}",
        out.stderr
    );
}

#[test]
fn sdd_means_nothing_to_a_tdd_or_an_sdd() {
    let home = tempfile::tempdir().unwrap();
    let fx = repo();
    for kind in ["tdd", "sdd"] {
        let out = new_refused(&home, &fx.root, &[kind, "x", "--sdd", "y"]);
        assert!(out.last_error().ends_with("→ drop --sdd"), "{}", out.stderr);
    }
}

#[test]
fn an_sdd_of_another_schema_version_takes_no_units() {
    let (home, fx) = with_calc();
    let sdd = fx
        .read("calc/sdd.md")
        .replace("schema_version: 4.0", "schema_version: 2.2");
    fx.write("calc/sdd.md", &sdd);
    let out = new_refused(&home, &fx.root, &["unit", "u"]);
    assert!(
        out.last_error()
            .starts_with("error: SDD `calc` has schema_version 2.2, not 4.0 → "),
        "{}",
        out.stderr
    );
}

#[test]
fn a_repository_with_a_commit_and_a_clean_tree_works_the_same() {
    let (home, fx) = with_calc();
    fx.commit_all("add calc");
    let out = new_ok(&home, &fx.root, &["unit", "u"]);
    assert_eq!(out.stdout, "calc/units/U-001-u.md\n");
    // a unit that is committed counts as much as one that is not
    fx.commit_all("add u");
    let out = new_ok(&home, &fx.root, &["unit", "w"]);
    assert_eq!(out.stdout, "calc/units/U-002-w.md\n");
}
