//! Landing sessions on the work branch, the facts at a head, and carrying
//! a previous work branch over, on real temporary copies of calc.

mod land_kit;

use std::collections::BTreeSet;
use std::sync::Arc;

use land_kit::{Fx, reference};
use vitrify_cli::engine::job::{Role, UnitRef};
use vitrify_cli::engine::land;
use vitrify_cli::specs;
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, DefaultInputs, GlobalRegions};

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// The current trace of a calc unit at `rev`.
fn trace_at(fx: &Fx, rev: &str, unit: &str) -> vitrify_core::state::Trace {
    let (model, _) = specs::at_commit(&fx.repo, rev).unwrap();
    let sdd = model.sdd("calc").unwrap();
    hash::trace(&model, sdd, sdd.unit(unit).unwrap())
}

#[test]
fn a_landing_keeps_the_owned_paths_and_drops_the_rest() {
    let fx = Fx::calc();
    let main_py = reference("calc/__main__.py");
    let out = fx.land(
        "U-004",
        Role::Generate,
        &[
            ("calc/__main__.py", Some(&main_py)),
            ("tests/test_cli.py", Some("# a pre-written test, edited\n")),
            ("specs/calc/sdd.md", Some("not a spec\n")),
            ("specs/calc/state.json", Some("{}\n")),
            ("calc/__init__.py", Some("# unmanaged\n")),
            ("calc/errors.py", Some("# U-001's file\n")),
            ("NOTES.md", Some("nobody's\n")),
        ],
    );
    assert_eq!(out.files, ["calc/__main__.py"]);
    assert_eq!(
        out.dropped,
        [
            "NOTES.md",
            "calc/__init__.py",
            "calc/errors.py",
            "specs/calc/sdd.md",
            "specs/calc/state.json",
            "tests/test_cli.py"
        ]
    );
    assert!(out.changed);
    assert_eq!(out.seq, 1);
    assert_eq!(out.head, fx.work());
    assert_eq!(fx.lock.lock().unwrap().work, out.head);
    assert_eq!(fx.lock.lock().unwrap().seq, 1);

    // only the owned file moved
    let changed = fx.git(&["diff", "--name-only", &fx.run_base, &out.head]);
    assert_eq!(changed, "calc/__main__.py\nspecs/calc/state.json");
    assert_eq!(fx.show(&out.head, "calc/__main__.py").unwrap(), main_py);
    assert_eq!(
        fx.git(&["rev-parse", &format!("{}^", out.head)]),
        fx.run_base
    );
    assert_eq!(
        fx.message(&out.head),
        format!(
            "vitrify: generate calc:U-004\n\nVitrify-Base: {}",
            fx.run_base
        )
    );

    // the trace is the unit's, and only its
    let state = fx.state_at(&out.head);
    assert_eq!(state.units.keys().collect::<Vec<_>>(), ["U-004"]);
    let rec = state.unit("U-004").unwrap();
    assert_eq!(rec.trace.as_ref(), Some(&trace_at(&fx, &out.head, "U-004")));
    assert!(
        rec.trace
            .as_ref()
            .unwrap()
            .contains_key("tests/test_cli.py")
    );
    assert_eq!(rec.code, None);

    // the facts at the new head
    let facts = &out.facts;
    assert_eq!((facts.head.as_str(), facts.seq), (out.head.as_str(), 1));
    let calc = &facts.sdds["calc"];
    assert_eq!(calc.needs_code, set(&["U-001", "U-002", "U-003"]));
    assert_eq!(calc.dirty, set(&["U-001", "U-002", "U-003", "U-004"]));
    let (model, _) = specs::at_commit(&fx.repo, &out.head).unwrap();
    let graph = Graph::from_repo(&model);
    let key = hash::test_key(
        &model,
        &graph,
        model.sdd("calc").unwrap(),
        &DefaultInputs::new(&model),
    );
    assert_eq!(calc.key, key);
}

#[test]
fn a_landing_that_changed_nothing_still_commits_the_trace() {
    let fx = Fx::calc();
    let out = fx.land("U-001", Role::Repair, &[]);
    assert!(out.files.is_empty() && out.dropped.is_empty());
    assert!(!out.changed);
    assert_ne!(out.head, fx.run_base);
    assert!(
        fx.message(&out.head)
            .starts_with("vitrify: repair calc:U-001\n")
    );
    assert!(
        fx.state_at(&out.head)
            .unit("U-001")
            .unwrap()
            .trace
            .is_some()
    );
    assert!(!out.facts.sdds["calc"].needs_code.contains("U-001"));
}

#[test]
fn a_deleted_owned_file_lands_as_a_deletion() {
    let fx = Fx::calc();
    fx.land_reference("U-001", "calc/errors.py");
    let out = fx.land("U-001", Role::Repair, &[("calc/errors.py", None)]);
    assert_eq!(out.files, ["calc/errors.py"]);
    assert!(out.changed);
    assert_eq!(fx.show(&out.head, "calc/errors.py"), None);
}

#[test]
fn landings_from_one_base_chain_one_after_the_other() {
    let fx = Fx::calc();
    let base = fx.work();
    let errors = reference("calc/errors.py");
    let tokenizer = reference("calc/tokenizer.py");
    let a = fx.session_at(0, &base, &[("calc/errors.py", Some(&errors))]);
    let b = fx.session_at(1, &base, &[("calc/tokenizer.py", Some(&tokenizer))]);
    let ctx = fx.ctx();
    let (one, two) = std::thread::scope(|s| {
        let one = s.spawn(|| {
            land::land(
                &ctx,
                &UnitRef::new("calc", "U-001"),
                Role::Generate,
                &a,
                &base,
            )
        });
        let two = s.spawn(|| {
            land::land(
                &ctx,
                &UnitRef::new("calc", "U-002"),
                Role::Generate,
                &b,
                &base,
            )
        });
        (one.join().unwrap().unwrap(), two.join().unwrap().unwrap())
    });
    let (first, last) = if one.seq < two.seq {
        (&one, &two)
    } else {
        (&two, &one)
    };
    assert_eq!((first.seq, last.seq), (1, 2));
    assert_eq!(
        fx.git(&["rev-parse", &format!("{}^", last.head)]),
        first.head
    );
    assert_eq!(fx.git(&["rev-parse", &format!("{}^", first.head)]), base);
    assert_eq!(fx.work(), last.head);
    assert_eq!(last.facts.seq, 2);
    // both files and both traces at the head; both commits name the run base
    assert_eq!(fx.show(&last.head, "calc/errors.py").unwrap(), errors);
    assert_eq!(fx.show(&last.head, "calc/tokenizer.py").unwrap(), tokenizer);
    let state = fx.state_at(&last.head);
    assert_eq!(state.units.keys().collect::<Vec<_>>(), ["U-001", "U-002"]);
    for head in [&first.head, &last.head] {
        assert!(fx.message(head).ends_with(&format!("Vitrify-Base: {base}")));
    }
}

#[test]
fn the_trace_holds_the_blobs_the_session_read() {
    let fx = Fx::calc();
    let base = fx.work();
    let old = trace_at(&fx, &base, "U-004");
    // the spec moves while the session runs (a merge of mainline)
    let unit = "specs/calc/units/U-004-cli.md";
    let text = std::fs::read_to_string(fx.root.join(unit)).unwrap();
    let moved = fx.commit_on_main(unit, &format!("{text}\n"));
    let (model, _) = specs::at_commit(&fx.repo, &moved).unwrap();
    *fx.specs.write().unwrap() = Arc::new(model);

    let wt = fx.session_at(0, &base, &[]);
    let out = land::land(
        &fx.ctx(),
        &UnitRef::new("calc", "U-004"),
        Role::Generate,
        &wt,
        &base,
    )
    .unwrap();
    let state = fx.state_at(&out.head);
    assert_eq!(state.unit("U-004").unwrap().trace.as_ref(), Some(&old));
    assert_ne!(old["unit"], trace_at(&fx, &moved, "U-004")["unit"]);
}

#[test]
fn a_previous_work_branch_supplies_the_units_mainline_left_alone() {
    let mut fx = Fx::calc();
    fx.land_reference("U-001", "calc/errors.py");
    let landed = fx.land_reference("U-002", "calc/tokenizer.py");
    let start = fx.run_base.clone();

    let prev = land::previous_work(&fx.repo).unwrap().unwrap();
    assert_eq!(prev.head, landed.head);
    assert_eq!(prev.base, start);
    let ids: Vec<String> = prev.traces.keys().map(UnitRef::to_string).collect();
    assert_eq!(ids, ["calc:U-001", "calc:U-002"]);

    let supplied_at = |fx: &Fx, head: &str| {
        let (model, _) = specs::at_commit(&fx.repo, head).unwrap();
        land::supplied(&model, &head.to_string(), &prev, &fx.repo)
            .unwrap()
            .iter()
            .map(UnitRef::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(supplied_at(&fx, &start), ["calc:U-001", "calc:U-002"]);

    // mainline touches U-001's file: only U-002 is supplied
    let touched = fx.commit_on_main("calc/errors.py", "# by hand\n");
    assert_eq!(supplied_at(&fx, &touched), ["calc:U-002"]);

    // the next run carries U-002 over onto the new head
    fx.reset_to_mainline();
    let units = [UnitRef::new("calc", "U-002")];
    let facts = land::carry_over(&fx.ctx(), Some(&prev), &units, None).unwrap();
    let head = fx.work();
    assert_eq!((facts.head.as_str(), facts.seq), (head.as_str(), 0));
    assert_eq!(
        fx.message(&head),
        format!("vitrify: carry over calc:U-002\n\nVitrify-Base: {touched}")
    );
    assert_eq!(fx.git(&["rev-parse", &format!("{head}^")]), touched);
    assert_eq!(
        fx.show(&head, "calc/tokenizer.py").unwrap(),
        reference("calc/tokenizer.py")
    );
    assert_eq!(fx.show(&head, "calc/errors.py").unwrap(), "# by hand\n");
    let state = fx.state_at(&head);
    assert_eq!(
        state.unit("U-002").unwrap().trace.as_ref(),
        Some(&prev.traces[&units[0]])
    );
    assert!(state.unit("U-001").is_none());
    let calc = &facts.sdds["calc"];
    assert_eq!(calc.needs_code, set(&["U-001", "U-003", "U-004"]));
    assert_eq!(land::base_of(&fx.repo, &head).unwrap(), touched);
    let lock = fx.lock.lock().unwrap().clone();
    assert_eq!((lock.work, lock.seq, lock.tip), (head, 0, touched));
}

#[test]
fn a_unit_whose_spec_changed_is_not_supplied() {
    let fx = Fx::calc();
    fx.land_reference("U-002", "calc/tokenizer.py");
    let prev = land::previous_work(&fx.repo).unwrap().unwrap();
    let unit = "specs/calc/units/U-002-tokenizer.md";
    let text = std::fs::read_to_string(fx.root.join(unit)).unwrap();
    let head = fx.commit_on_main(unit, &text.replace("Tokenizer", "Lexer"));
    let (model, _) = specs::at_commit(&fx.repo, &head).unwrap();
    assert!(
        land::supplied(&model, &head, &prev, &fx.repo)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn carrying_nothing_over_points_the_work_branch_at_the_head() {
    let mut fx = Fx::calc();
    fx.land_reference("U-001", "calc/errors.py");
    let prev = land::previous_work(&fx.repo).unwrap().unwrap();
    fx.reset_to_mainline();
    let facts = land::carry_over(&fx.ctx(), Some(&prev), &[], None).unwrap();
    assert_eq!(fx.work(), fx.run_base);
    assert_eq!(facts.head, fx.run_base);
    assert_eq!(land::base_of(&fx.repo, &fx.run_base).unwrap(), fx.run_base);
    let prev = land::previous_work(&fx.repo).unwrap().unwrap();
    assert!(prev.traces.is_empty());

    fx.git(&["update-ref", "-d", land::WORK_REF]);
    assert_eq!(land::previous_work(&fx.repo).unwrap(), None);
}

#[test]
fn the_facts_kept_from_the_model_match_a_full_read() {
    let mut fx = Fx::calc();
    // at the base, from the plan the start made
    let (model, mut loader) = specs::at_commit(&fx.repo, &fx.run_base).unwrap();
    let regions = GlobalRegions::load(&model, &mut loader).unwrap();
    let plan = vitrify_core::plan::plan(&model, &Graph::from_repo(&model), &regions);
    let prev = land::previous_work(&fx.repo).unwrap();
    let facts = land::carry_over(&fx.ctx(), prev.as_ref(), &[], Some(&plan)).unwrap();
    assert_eq!(facts, land::facts_at(&fx.ctx(), &fx.run_base, 0).unwrap());

    // after landings, a changed file and an unchanged one
    let out = fx.land_reference("U-001", "calc/errors.py");
    assert_eq!(
        out.facts,
        land::facts_at(&fx.ctx(), &out.head, out.seq).unwrap()
    );
    let out = fx.land("U-002", Role::Generate, &[]);
    assert_eq!(
        out.facts,
        land::facts_at(&fx.ctx(), &out.head, out.seq).unwrap()
    );
    assert!(out.facts.sdds["calc"].needs_code.contains("U-003"));
    assert!(!out.facts.sdds["calc"].needs_code.contains("U-002"));

    // a carry-over of what landed
    let prev = land::previous_work(&fx.repo).unwrap().unwrap();
    fx.reset_to_mainline();
    let units = [UnitRef::new("calc", "U-001"), UnitRef::new("calc", "U-002")];
    let facts = land::carry_over(&fx.ctx(), Some(&prev), &units, Some(&plan)).unwrap();
    assert_ne!(facts.head, fx.run_base);
    assert_eq!(facts, land::facts_at(&fx.ctx(), &facts.head, 0).unwrap());
}

// ---- a repair of a whole SDD -------------------------------------------------

#[test]
fn a_repair_of_an_sdd_lands_every_path_its_scope_owns_in_one_commit() {
    let fx = Fx::calc();
    let base = fx.work();
    let errors = reference("calc/errors.py");
    let tokenizer = reference("calc/tokenizer.py");
    let wt = fx.session_at(
        0,
        &base,
        &[
            ("calc/errors.py", Some(&errors)),
            ("calc/tokenizer.py", Some(&tokenizer)),
            ("tests/test_cli.py", Some("# a pre-written test, edited\n")),
            ("NOTES.md", Some("nobody's\n")),
        ],
    );
    let out = land::land_scope(&fx.ctx(), "calc", &["calc".to_string()], &wt, &base).unwrap();
    assert_eq!(out.files, ["calc/errors.py", "calc/tokenizer.py"]);
    assert_eq!(out.dropped, ["NOTES.md", "tests/test_cli.py"]);
    assert!(out.conflicts.is_empty());
    assert_eq!(
        out.units,
        [UnitRef::new("calc", "U-001"), UnitRef::new("calc", "U-002")]
    );
    assert!(out.changed);
    assert_eq!(out.head, fx.work());
    assert_eq!(
        fx.message(&out.head),
        format!("vitrify: repair calc (U-001, U-002)\n\nVitrify-Base: {base}")
    );
    // each unit whose files landed has its current trace
    let state = fx.state_at(&out.head);
    assert_eq!(state.units.keys().collect::<Vec<_>>(), ["U-001", "U-002"]);
    for unit in ["U-001", "U-002"] {
        assert_eq!(
            state.unit(unit).unwrap().trace.as_ref(),
            Some(&trace_at(&fx, &out.head, unit))
        );
    }
    assert_eq!(out.facts.seq, 1);
    assert!(!out.facts.sdds["calc"].needs_code.contains("U-001"));
}

#[test]
fn a_path_another_landing_changed_since_the_base_is_a_conflict_not_an_overwrite() {
    let fx = Fx::calc();
    let base = fx.work();
    let errors = reference("calc/errors.py");
    let tokenizer = reference("calc/tokenizer.py");
    let first = fx.session_at(0, &base, &[("calc/errors.py", Some(&errors))]);
    let repair = fx.session_at(
        1,
        &base,
        &[
            ("calc/errors.py", Some("# the repair's version\n")),
            ("calc/tokenizer.py", Some(&tokenizer)),
        ],
    );
    let ctx = fx.ctx();
    let landed = land::land(
        &ctx,
        &UnitRef::new("calc", "U-001"),
        Role::Generate,
        &first,
        &base,
    )
    .unwrap();
    let out = land::land_scope(&ctx, "calc", &["calc".to_string()], &repair, &base).unwrap();
    assert_eq!(out.conflicts, ["calc/errors.py"]);
    assert_eq!(out.files, ["calc/tokenizer.py"]);
    assert_eq!(out.units, [UnitRef::new("calc", "U-002")]);
    assert_eq!(
        fx.git(&["rev-parse", &format!("{}^", out.head)]),
        landed.head
    );
    // the other landing's file stands
    assert_eq!(fx.show(&out.head, "calc/errors.py").unwrap(), errors);
    assert_eq!(fx.show(&out.head, "calc/tokenizer.py").unwrap(), tokenizer);
    assert_eq!(
        fx.message(&out.head).lines().next(),
        Some("vitrify: repair calc (U-002)")
    );
}

#[test]
fn a_repair_whose_every_path_conflicts_lands_nothing() {
    let fx = Fx::calc();
    let base = fx.work();
    let errors = reference("calc/errors.py");
    let first = fx.session_at(0, &base, &[("calc/errors.py", Some(&errors))]);
    let repair = fx.session_at(1, &base, &[("calc/errors.py", Some("# mine\n"))]);
    let ctx = fx.ctx();
    let landed = land::land(
        &ctx,
        &UnitRef::new("calc", "U-001"),
        Role::Generate,
        &first,
        &base,
    )
    .unwrap();
    let out = land::land_scope(&ctx, "calc", &["calc".to_string()], &repair, &base).unwrap();
    assert!(!out.changed);
    assert!(out.files.is_empty() && out.units.is_empty());
    assert_eq!(out.conflicts, ["calc/errors.py"]);
    assert_eq!(fx.work(), landed.head, "the work branch did not move");
}
