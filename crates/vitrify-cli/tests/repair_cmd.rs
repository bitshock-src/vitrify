//! `vitrify repair`: repair sessions on the work branch's head, delegated by
//! the agent, outside a run.

mod support;

use std::path::PathBuf;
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

/// The newest `repair-…` job directory.
fn repair_job(env: &Env) -> PathBuf {
    let runs = PathBuf::from(env.git(&["rev-parse", "--show-toplevel"])).join(".vitrify/runs");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&runs)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("repair-"))
        })
        .collect();
    dirs.sort();
    dirs.pop().expect("a repair job")
}

/// A handoff run that leaves calc blocked with U-004's row defect.
fn handed_off(env: &mut Env, script: &str) {
    env.script(script);
    run(env, &["run", "--handoff"], 2);
}

#[test]
fn repair_without_a_work_branch_or_with_an_unknown_target_is_refused() {
    let mut env = Env::calc();
    let out = run(&env, &["repair", "calc"], 3);
    assert!(
        last_stderr_line(&out).contains("there is no work branch"),
        "{}",
        last_stderr_line(&out)
    );
    handed_off(&mut env, "calc:U-004#1=defect:row");
    let out = run(&env, &["repair", "nosuch"], 3);
    assert!(
        last_stderr_line(&out).contains("no SDD `nosuch` on the work branch"),
        "{}",
        last_stderr_line(&out)
    );
    run(&env, &["repair", "calc:U-099"], 3);
}

#[test]
fn repair_of_an_sdd_reads_its_bundle_and_lands_on_the_work_branch() {
    let mut env = Env::calc();
    handed_off(&mut env, "calc:U-004#1=defect:row");
    let work = env.git(&["rev-parse", "refs/vitrify/work"]);
    let main = env.git(&["rev-parse", "main"]);
    let out = run(
        &env,
        &["repair", "calc", "--hint", "usage goes to stderr"],
        0,
    );
    let stdout = text(&out.stdout);
    assert!(stdout.contains("calc (repair): done"), "{stdout}");
    assert!(stdout.contains("  landed:   calc/__main__.py"), "{stdout}");
    let head = env.git(&["rev-parse", "refs/vitrify/work"]);
    assert_eq!(env.git(&["rev-parse", &format!("{head}^")]), work);
    assert_eq!(
        env.git(&["log", "-1", "--format=%s", &head]),
        "vitrify: repair calc (U-004)"
    );
    // its records: the prompt holds the bundle's failure and the hint
    let job = repair_job(&env);
    let prompt = std::fs::read_to_string(job.join("sessions/calc-repair-1.prompt")).unwrap();
    assert!(prompt.starts_with("vitrify repair calc\n"), "{prompt}");
    assert!(prompt.contains("unittest"), "the failing step:\n{prompt}");
    assert!(prompt.contains("usage goes to stderr"), "{prompt}");
    assert!(
        !prompt.contains("## Budget"),
        "outside a run there is no budget:\n{prompt}"
    );
    let events = std::fs::read_to_string(job.join("events.jsonl")).unwrap();
    assert!(events.contains("\"event\":\"landed\""), "{events}");
    // mainline is untouched: the next run tests and publishes
    assert_eq!(env.git(&["rev-parse", "main"]), main);
    run(&env, &["run"], 0);
    assert!(env.report().starts_with("Complete.\n"), "{}", env.report());
}

#[test]
fn repair_of_one_unit_lands_its_owned_paths() {
    let mut env = Env::calc();
    handed_off(&mut env, "calc:U-004#1=defect:row");
    let out = run(&env, &["repair", "calc:U-004"], 0);
    assert!(
        text(&out.stdout).contains("calc:U-004 (repair): done"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(
        env.git(&["log", "-1", "--format=%s", "refs/vitrify/work"]),
        "vitrify: repair calc:U-004"
    );
}

#[test]
fn a_question_is_printed_for_the_agent_to_relay_not_appended() {
    let mut env = Env::calc();
    handed_off(
        &mut env,
        "calc:U-004#1=defect:row;calc:repair#*=question:calc:U-004 Should usage go to stderr?",
    );
    let decisions = env.git(&["show", "main:specs/calc/decisions.md"]);
    let out = run(&env, &["repair", "calc"], 2);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("calc (repair): blocked on questions"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  question: calc:U-004: Should usage go to stderr?"),
        "{stdout}"
    );
    assert_eq!(
        env.git(&["show", "main:specs/calc/decisions.md"]),
        decisions
    );
}
