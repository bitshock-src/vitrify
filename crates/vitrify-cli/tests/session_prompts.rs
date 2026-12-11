//! Sessions over the calc fixture: the prompts they are filled with, and
//! the real executors' session threads.

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use support::Env;
use vitrify_cli::engine::exec::RealExec;
use vitrify_cli::engine::job::{
    Cancel, Exec, Msg, RepairInput, Role, SessionEnd, SessionInput, StepKind, StepRecord, Subject,
    UnitRef,
};
use vitrify_cli::engine::session;
use vitrify_cli::harness::Tool;
use vitrify_core::hash;
use vitrify_core::state::State;

fn input(env: &Env, unit: &str, role: Role, n: u32) -> SessionInput {
    SessionInput {
        subject: Subject::Unit(UnitRef::new("calc", unit)),
        role,
        n,
        slot: 0,
        base: env.git(&["rev-parse", "main"]),
        repair: None,
        previous: None,
        unlanded: Default::default(),
        prio: Default::default(),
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
    let text = session::prompt(&ctx, &input(&env, "U-002", Role::Generate, 1), None).unwrap();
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
    let text = session::prompt(&ctx, &input(&env, "U-002", Role::Generate, 1), None).unwrap();
    let changes = text.split("## Changes").nth(1).expect("a Changes section");
    let changes = changes.split("## Reading set").next().unwrap();
    assert!(changes.contains(&format!("### `{contract}`")), "{changes}");
    assert!(changes.contains("+A new line of the token stream contract."));
    assert!(
        !changes.contains("U-002-tokenizer.md"),
        "the unit file did not change"
    );
    // a unit that does not consume it sees nothing
    let text = session::prompt(&ctx, &input(&env, "U-001", Role::Generate, 1), None).unwrap();
    assert!(!text.contains("## Changes"));
}

#[test]
fn a_unit_repair_prompt_carries_the_failure_and_the_hint() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let mut i = input(&env, "U-002", Role::Repair, 2);
    i.repair = Some(RepairInput {
        steps: vec![row_failure()],
        hint: Some("negative numbers lose their sign".into()),
        ..RepairInput::default()
    });
    let text = session::prompt(&ctx, &i, None).unwrap();
    assert!(text.starts_with("vitrify repair calc:U-002\n"));
    assert!(text.contains("FAIL: test_negative"));
    assert!(text.contains("negative numbers lose their sign"));
    assert!(text.contains("=== specs/calc/units/U-002-tokenizer.md ==="));
}

#[test]
fn a_role_with_a_whole_shell_gets_the_checks_and_one_with_files_only_runs_nothing() {
    let env = Env::calc();
    let mut ctx = env.ctx("run-test");
    let mut i = input(&env, "U-002", Role::Repair, 1);
    i.repair = Some(RepairInput {
        steps: vec![row_failure()],
        ..RepairInput::default()
    });
    // Codex's shipped repair role: files and an unconfined shell
    ctx.harness.profile.repair.tools = vec![Tool::Files, Tool::Shell];
    let text = session::prompt(&ctx, &i, None).unwrap();
    assert!(
        text.contains("- `vitrify check <label>`: runs one of these commands:"),
        "{text}"
    );
    assert!(!text.contains("Run nothing"), "{text}");
    // Codex's shipped generate role: files only
    ctx.harness.profile.repair.tools = vec![Tool::Files];
    let text = session::prompt(&ctx, &i, None).unwrap();
    assert!(text.contains("This session has no check tool"), "{text}");
    assert!(text.contains("Run nothing"), "{text}");
}

#[test]
fn an_sdd_repair_prompt_names_its_scope_by_path_and_its_leads() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let mut i = input(&env, "U-002", Role::Repair, 1);
    i.subject = Subject::Sdd("calc".into());
    i.repair = Some(RepairInput {
        steps: vec![row_failure()],
        leads: vec![("row-1".into(), vec![UnitRef::new("calc", "U-002")])],
        cycle: 1,
        cycles: 5,
        ..RepairInput::default()
    });
    let text = session::prompt(&ctx, &i, None).unwrap();
    assert!(text.starts_with("vitrify repair calc\n"), "{text}");
    assert!(text.contains("- row-1: calc:U-002"));
    assert!(text.contains("- TDD: `docs/tdd/calc.md`"));
    assert!(text.contains(
        "- `calc:U-002` — Tokenizer: owns `calc/tokenizer.py`; reading set `specs/calc/sdd.md`"
    ));
    assert!(text.contains("This is repair session 1 of 5"));
    // the scope's text is not inline: the session reads it in its worktree
    assert!(!text.contains("=== specs/calc/units/U-002-tokenizer.md ==="));
}

#[test]
fn a_session_of_the_run_writes_its_prompt_and_its_files() {
    let env = Env::calc();
    let ctx = env.ctx("run-test");
    let i = input(&env, "U-002", Role::Generate, 1);
    let wt = ctx.pool.checkout(&ctx, 0, &i.base).unwrap();
    let (tx, rx) = mpsc::channel();
    let r = session::run(&ctx, &wt, &i, None, Vec::new(), &Cancel::new(), &tx, 1);
    assert!(
        matches!(r.end, SessionEnd::Done),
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
    bad.subject = Subject::Unit(UnitRef::new("calc", "U-099"));
    let (tx, _rx) = mpsc::channel();
    let r = session::run(&ctx, &wt, &bad, None, Vec::new(), &Cancel::new(), &tx, 2);
    let SessionEnd::NoReport { cause } = r.end else {
        panic!("{:?}", r.end)
    };
    assert!(cause.contains("U-099"), "{cause}");
}

#[test]
fn the_real_executors_reply_once_per_job() {
    let mut env = Env::calc();
    env.script("calc:U-003#*=question:Is division by zero an error?");
    let exec = RealExec(Arc::new(env.ctx("run-test")));
    let (tx, rx) = mpsc::channel();
    let i = input(&env, "U-003", Role::Generate, 1);
    exec.spawn_session(7, i, Cancel::new(), tx.clone());
    drop(tx);
    let mut session = None;
    while let Ok(msg) = rx.recv_timeout(Duration::from_secs(30)) {
        match msg {
            Msg::SessionDone { job, out, slot, .. } => {
                assert_eq!((job, slot), (7, 0));
                assert!(session.replace(out.unwrap()).is_none());
            }
            Msg::Group { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    let session = session.unwrap();
    assert_eq!(
        session.end,
        SessionEnd::Questions {
            questions: vec![(
                UnitRef::new("calc", "U-003"),
                "Is division by zero an error?".into()
            )]
        }
    );
    // a blocked session's work is kept for its next session: it wrote nothing
    // here, so nothing is kept
    assert_eq!(session.kept, None);
    assert!(exec.now_ms() < 60_000);
}
