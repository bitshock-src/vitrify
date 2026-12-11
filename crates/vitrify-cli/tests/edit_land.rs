//! `vitrify edit` and `vitrify land`: a hand fix of code that exists only
//! on the work branch, and the run that publishes it.

mod support;

use std::path::{Path, PathBuf};
use std::process::Output;

use support::Env;

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn run(env: &Env, args: &[&str], code: i32) -> Output {
    let out = env.vitrify(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "vitrify {args:?}\nstdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    out
}

fn last_stderr_line(out: &Output) -> String {
    text(&out.stderr).lines().last().unwrap_or("").to_string()
}

/// A file of calc's reference implementation.
fn reference(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/calc/reference");
    std::fs::read_to_string(root.join(path)).unwrap()
}

/// A handoff run that leaves calc blocked with U-004's row defect, then
/// `vitrify edit`: the edit worktree's path.
fn blocked_then_edit(env: &mut Env) -> PathBuf {
    env.script("calc:U-004#1=defect:row");
    run(env, &["run", "--handoff"], 2);
    let out = run(env, &["edit"], 0);
    let path = PathBuf::from(text(&out.stdout).trim());
    assert!(path.join("calc/__main__.py").exists(), "{}", path.display());
    path
}

#[test]
fn edit_and_land_without_a_work_branch_are_refused() {
    let env = Env::calc();
    let out = run(&env, &["edit"], 3);
    assert_eq!(
        last_stderr_line(&out),
        "error: there is no work branch (refs/vitrify/work): no run left code to fix → vitrify run --handoff"
    );
    run(&env, &["land"], 3);
}

#[test]
fn a_hand_fix_lands_on_the_work_branch_and_the_next_run_publishes_it() {
    let mut env = Env::calc();
    let edit = blocked_then_edit(&mut env);
    let work = env.git(&["rev-parse", "refs/vitrify/work"]);
    assert_eq!(
        env.git(&["-C", &edit.display().to_string(), "rev-parse", "HEAD"]),
        work
    );
    assert_ne!(
        std::fs::read_to_string(edit.join("calc/__main__.py")).unwrap(),
        reference("calc/__main__.py"),
        "the work branch holds the defect"
    );
    std::fs::write(edit.join("calc/__main__.py"), reference("calc/__main__.py")).unwrap();

    // a dry run lands nothing
    let out = run(&env, &["land", "--dry-run"], 0);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("would land: calc/__main__.py (calc:U-004)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("as: vitrify: hand fix calc:U-004"),
        "{stdout}"
    );
    assert_eq!(env.git(&["rev-parse", "refs/vitrify/work"]), work);

    let out = run(&env, &["land", "-m", "usage went to stdout"], 0);
    assert!(
        text(&out.stdout).contains("landed: calc/__main__.py (calc:U-004)"),
        "{}",
        text(&out.stdout)
    );
    let head = env.git(&["rev-parse", "refs/vitrify/work"]);
    assert_eq!(env.git(&["rev-parse", &format!("{head}^")]), work);
    let message = env.git(&["log", "-1", "--format=%B", &head]);
    assert!(
        message.starts_with("vitrify: hand fix calc:U-004\n\nusage went to stdout\n"),
        "{message}"
    );
    assert!(message.contains("Vitrify-Base: "), "{message}");
    assert_eq!(
        env.git(&["show", &format!("{head}:calc/__main__.py")])
            .trim_end(),
        reference("calc/__main__.py").trim_end()
    );
    // the edit worktree moved to the new head, clean
    let edit_dir = edit.display().to_string();
    assert_eq!(env.git(&["-C", &edit_dir, "rev-parse", "HEAD"]), head);
    assert_eq!(env.git(&["-C", &edit_dir, "status", "--porcelain"]), "");

    // the next run tests what landed and publishes the hand fix
    run(&env, &["run"], 0);
    let events = env.events();
    assert!(
        !events.iter().any(|e| e["event"] == "dispatched"),
        "nothing needs a session: {events:#?}"
    );
    let subject = env.git(&["log", "-1", "--format=%s", "main"]);
    assert!(subject.contains("fixed by hand U-004"), "{subject}");
}

#[test]
fn a_path_no_unit_may_land_refuses_the_whole_landing() {
    let mut env = Env::calc();
    let edit = blocked_then_edit(&mut env);
    let work = env.git(&["rev-parse", "refs/vitrify/work"]);
    std::fs::write(edit.join("calc/__main__.py"), reference("calc/__main__.py")).unwrap();
    std::fs::write(edit.join("tests/test_cli.py"), "# weakened\n").unwrap();
    let out = run(&env, &["land"], 3);
    let last = last_stderr_line(&out);
    assert!(
        last.contains("tests/test_cli.py (a pre-written test of calc)"),
        "{last}"
    );
    assert!(last.contains("vitrify brief change"), "{last}");
    assert_eq!(
        env.git(&["rev-parse", "refs/vitrify/work"]),
        work,
        "all or nothing"
    );
}

#[test]
fn edit_keeps_changes_that_did_not_land_unless_told_to_discard_them() {
    let mut env = Env::calc();
    let edit = blocked_then_edit(&mut env);
    std::fs::write(edit.join("calc/__main__.py"), "# half done\n").unwrap();
    let out = run(&env, &["edit"], 3);
    let last = last_stderr_line(&out);
    assert!(
        last.contains("holds changes that did not land: calc/__main__.py"),
        "{last}"
    );
    assert!(
        last.ends_with("vitrify edit --discard drops them"),
        "{last}"
    );
    run(&env, &["edit", "--discard"], 0);
    assert_ne!(
        std::fs::read_to_string(edit.join("calc/__main__.py")).unwrap(),
        "# half done\n"
    );
}

#[test]
fn a_path_another_landing_changed_since_edit_is_a_conflict() {
    let mut env = Env::calc();
    let edit = blocked_then_edit(&mut env);
    let edit_dir = edit.display().to_string();
    let before = env.git(&["rev-parse", "refs/vitrify/work"]);
    std::fs::write(edit.join("calc/__main__.py"), reference("calc/__main__.py")).unwrap();
    run(&env, &["land"], 0);
    // an edit made from the old head touches the same file
    env.git(&["-C", &edit_dir, "checkout", "-q", "--detach", &before]);
    std::fs::write(edit.join("calc/__main__.py"), "# another fix\n").unwrap();
    let out = run(&env, &["land"], 3);
    let last = last_stderr_line(&out);
    assert!(
        last.contains(
            "another landing changed calc/__main__.py on the work branch since vitrify edit"
        ),
        "{last}"
    );
}
