//! `vitrify stamp` on the calc fixture: it writes each unit's trace into
//! `state.json` in the working tree, byte for byte as `vitrify run` would,
//! commits nothing, and refuses units that own no file and names that
//! resolve to nothing.

mod plan_kit;

use plan_kit::{Calc, git, stderr, stdout};
use vitrify_core::hash;
use vitrify_core::state::State;

const STATE: &str = "specs/calc/state.json";

#[test]
fn stamping_a_unit_writes_its_trace_and_plan_no_longer_generates_it() {
    let c = Calc::new();
    c.add_code();
    let head = c.head();
    let out = c.run(&["stamp", "calc:U-002", "calc:U-001"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "stamped calc U-002, U-001 in specs/calc/state.json\n\
         next: commit specs/calc/state.json with the edits it records; vitrify plan shows what is left\n"
    );
    assert_eq!(c.head(), head, "stamp commits nothing");

    let text = c.read(STATE);
    let st = State::parse(&text).unwrap();
    assert_eq!(st.to_json(), text, "byte-exact");
    assert_eq!(
        st.units.keys().collect::<Vec<_>>(),
        ["U-001", "U-002"],
        "only the named units"
    );
    let repo = vitrify_cli::git::Repo::open(&c.root).unwrap();
    let (model, _) = vitrify_cli::specs::working_tree(&repo).unwrap();
    let sdd = model.sdd("calc").unwrap();
    for id in ["U-001", "U-002"] {
        let trace = hash::trace(&model, sdd, sdd.unit(id).unwrap());
        assert_eq!(st.unit(id).unwrap().trace.as_ref(), Some(&trace), "{id}");
        assert!(
            st.unit(id).unwrap().code.is_none(),
            "stamp records no code hash"
        );
    }

    let plan = c.plan();
    assert!(
        plan.contains("  calc   generate U-003 (new), U-004 (new)\n"),
        "{plan}"
    );
    assert!(
        plan.contains("  uncommitted: specs/calc/state.json → commit before vitrify run\n"),
        "{plan}"
    );
}

#[test]
fn stamping_an_sdd_stamps_every_unit_and_keeps_what_state_json_had() {
    let c = Calc::new();
    c.add_code();
    let mut st = State::default();
    st.set_code("U-004", "a1b2c3d4e5f6");
    st.set_blocked("U-003", Some("Q-007".into()));
    c.write(STATE, &st.to_json());
    let out = c.run(&["stamp", "--sdd", "calc"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out)
            .starts_with("stamped calc U-001, U-002, U-003, U-004 in specs/calc/state.json\n")
    );
    let st = State::parse(&c.read(STATE)).unwrap();
    assert_eq!(st.units.len(), 4);
    assert!(st.units.values().all(|u| u.trace.is_some()));
    assert_eq!(
        st.unit("U-004").unwrap().code.as_deref(),
        Some("a1b2c3d4e5f6")
    );
    assert_eq!(
        st.unit("U-003").unwrap().blocked,
        None,
        "the stamp clears a raised question"
    );
    c.commit("calc: hand-written code");
    assert!(
        c.plan()
            .contains("\n  calc   test: never tested · dirty U-001, U-002, U-003, U-004\n")
    );
}

#[test]
fn a_unit_that_owns_no_file_yet_stamps_nothing_and_exits_2() {
    let c = Calc::new();
    c.write("calc/errors.py", "class CalcError(Exception): pass\n");
    let out = c.run(&["stamp", "calc:U-001", "calc:U-002"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("error: calc:U-002 owns no file yet"), "{err}");
    assert!(!c.root.join(STATE).exists(), "nothing written");
}

#[test]
fn unknown_sdds_and_units_refuse_naming_vitrify_plan() {
    let c = Calc::new();
    c.add_code();
    for args in [
        vec!["stamp", "nope:U-001"],
        vec!["stamp", "calc:U-099"],
        vec!["stamp", "--sdd", "nope"],
    ] {
        let out = c.run(&args);
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        assert!(
            stderr(&out).contains("vitrify plan"),
            "{args:?}: {}",
            stderr(&out)
        );
    }
    let out = c.run(&["stamp", "U-001"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("<slug>:U-###"), "{}", stderr(&out));
    assert!(!c.root.join(STATE).exists());
    assert_eq!(git(&c.root, &["status", "--porcelain", "--", "specs"]), "");
}
