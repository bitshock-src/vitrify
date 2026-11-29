//! Sessions and the judge over the calc fixture: the prompts they are
//! filled with, and the real executors' session and judge threads.

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use support::Env;
use vitrify_cli::engine::exec::RealExec;
use vitrify_cli::engine::job::{
    Cancel, Evidence, Exec, JudgeInput, Msg, Role, SessionEnd, SessionInput, StepKind, StepRecord,
    UnitRef, Verdict,
};
use vitrify_cli::engine::{judge, session};
use vitrify_core::hash;
use vitrify_core::state::State;

fn input(env: &Env, unit: &str, role: Role, n: u32) -> SessionInput {
    SessionInput {
        unit: UnitRef::new("calc", unit),
        role,
        n,
        slot: 0,
        base: env.git(&["rev-parse", "main"]),
        evidence: None,
    }
}

fn row_failure() -> StepRecord {
    StepRecord {
        kind: StepKind::Row,
        name: "row-1".into(),
        command: "python3 -m unittest tests.test_tokenizer".into(),
        row_units: vec!["U-002".into()],
        passed: false,
        exit: 1,
        millis: 40,
        log: PathBuf::from("tests/calc/1/row-1.log"),
        tail: "FAIL: test_negative (tests.test_tokenizer)".into(),
        flaky: false,
    }
}

#[test]
fn a_generate_prompt_holds_the_unit_its_reading_set_and_its_tests() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let text = session::prompt(&ctx, &input(&env, "U-002", Role::Generate, 1)).unwrap();
    assert!(text.starts_with("vitrify generate calc:U-002\n"), "{text}");
    for path in [
        "specs/calc/sdd.md",
        "specs/calc/units/U-002-tokenizer.md",
        "specs/calc/contracts/C-001-errors.md",
        "specs/calc/contracts/C-002-token-stream.md",
    ] {
        assert!(text.contains(&format!("=== {path} ===")), "{path}");
    }
    assert!(text.contains("`calc/tokenizer.py`"));
    assert!(text.contains("`tests/test_tokenizer.py`"), "its row's test");
    assert!(
        !text.contains("## Changes"),
        "a first generation shows no diff"
    );
}

#[test]
fn a_regenerated_unit_sees_the_diff_of_each_changed_trace_file() {
    let env = Env::calc();
    // record U-002's trace as it is now on main
    let ctx = env.ctx("run-one");
    let specs = ctx.specs();
    let sdd = specs.sdd("calc").unwrap();
    let mut state = State::default();
    state.set_trace(
        "U-002",
        hash::trace(&specs, sdd, sdd.unit("U-002").unwrap()),
    );
    env.write("specs/calc/state.json", &state.to_json());
    env.commit_all("record U-002");
    // then edit a contract it consumes
    let contract = "specs/calc/contracts/C-002-token-stream.md";
    let mut text = env.read(contract).unwrap();
    text.push_str("\nA new line of the token stream contract.\n");
    env.write(contract, &text);
    env.commit_all("edit C-002");

    let ctx = env.ctx("run-two");
    let text = session::prompt(&ctx, &input(&env, "U-002", Role::Generate, 1)).unwrap();
    let changes = text.split("## Changes").nth(1).expect("a Changes section");
    let changes = changes.split("## Reading set").next().unwrap();
    assert!(changes.contains(&format!("### `{contract}`")), "{changes}");
    assert!(changes.contains("+A new line of the token stream contract."));
    assert!(
        !changes.contains("U-002-tokenizer.md"),
        "the unit file did not change"
    );
    // a unit that does not consume it sees nothing
    let text = session::prompt(&ctx, &input(&env, "U-001", Role::Generate, 1)).unwrap();
    assert!(!text.contains("## Changes"));
}

#[test]
fn a_repair_prompt_carries_its_evidence() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let mut i = input(&env, "U-002", Role::Repair, 2);
    i.evidence = Some(Evidence {
        steps: vec![row_failure()],
        dropped: vec!["tests/test_cli.py".into()],
        hint: Some("negative numbers lose their sign".into()),
    });
    let text = session::prompt(&ctx, &i).unwrap();
    assert!(text.starts_with("vitrify repair calc:U-002\n"));
    assert!(text.contains("FAIL: test_negative"));
    assert!(text.contains("- `tests/test_cli.py`"));
    assert!(text.contains("negative numbers lose their sign"));
    assert!(text.contains("- row-1: `python3 -m unittest tests.test_tokenizer`"));
}

#[test]
fn a_session_of_the_run_writes_its_prompt_and_its_files() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let i = input(&env, "U-002", Role::Generate, 1);
    let wt = ctx.pool.checkout(&ctx, 0, &i.base).unwrap();
    let (tx, rx) = mpsc::channel();
    let r = session::run(&ctx, &wt, &i, &Cancel::new(), &tx, 1);
    assert!(
        matches!(r.end, SessionEnd::Done { .. }),
        "{:?} {}",
        r.end,
        r.stderr_tail
    );
    assert!(wt.join("calc/tokenizer.py").exists());
    let prompt = ctx.run_dir.join("sessions/calc-U-002-1.prompt");
    assert!(
        std::fs::read_to_string(prompt)
            .unwrap()
            .starts_with("vitrify generate")
    );
    drop(tx);
    assert_eq!(rx.iter().count(), 2, "the group's start and end");
    // a unit the specs do not have is no report, not a failed job
    let mut bad = i.clone();
    bad.unit = UnitRef::new("calc", "U-099");
    let (tx, _rx) = mpsc::channel();
    let r = session::run(&ctx, &wt, &bad, &Cancel::new(), &tx, 2);
    let SessionEnd::NoReport { cause } = r.end else {
        panic!("{:?}", r.end)
    };
    assert!(cause.contains("U-099"), "{cause}");
}

#[test]
fn the_judges_prompt_names_each_candidate_with_its_repairs() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let input = JudgeInput {
        sdd: "calc".into(),
        ask: 1,
        steps: vec![row_failure()],
        candidates: vec![(UnitRef::new("calc", "U-002"), 3)],
    };
    let p = judge::prompt_input(&ctx.specs(), &input);
    assert_eq!(p.units[0].title, "Tokenizer");
    assert_eq!(p.units[0].owns, ["calc/tokenizer.py"]);
    assert_eq!(p.units[0].attempts, 3);
    assert_eq!(p.failures[0].step, "row-1");
}

#[test]
fn the_real_executors_reply_once_per_job() {
    let mut env = Env::calc();
    env.script("calc:U-003#*=question:Is division by zero an error?");
    let exec = RealExec(Arc::new(env.ctx("run-test")));
    let (tx, rx) = mpsc::channel();
    let i = input(&env, "U-003", Role::Generate, 1);
    exec.spawn_session(7, i, Cancel::new(), tx.clone());
    exec.spawn_judge(
        8,
        JudgeInput {
            sdd: "calc".into(),
            ask: 1,
            steps: vec![row_failure()],
            candidates: vec![(UnitRef::new("calc", "U-002"), 0)],
        },
        Cancel::new(),
        tx.clone(),
    );
    drop(tx);
    let (mut session, mut judged) = (None, None);
    while let Ok(msg) = rx.recv_timeout(Duration::from_secs(30)) {
        match msg {
            Msg::SessionDone { job, out, slot, .. } => {
                assert_eq!((job, slot), (7, 0));
                assert!(session.replace(out.unwrap()).is_none());
            }
            Msg::Judged { job, out, .. } => {
                assert_eq!(job, 8);
                assert!(judged.replace(out.unwrap()).is_none());
            }
            Msg::Group { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        session.unwrap().end,
        SessionEnd::Question {
            question: "Is division by zero an error?".into()
        }
    );
    assert!(matches!(
        judged.unwrap().verdict,
        Verdict::Actions {
            environment: Some(_),
            ..
        }
    ));
    assert!(exec.now_ms() < 60_000);
}
