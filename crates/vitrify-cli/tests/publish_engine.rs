//! Publishing an SDD onto mainline, with and without a bare `origin`:
//! the commit and its state, mainline moving meanwhile, questions, the
//! primary checkout following, and the end of the run.

mod land_kit;

use std::path::Path;

use land_kit::{Fx, JOB, reference, write};
use vitrify_cli::engine::job::{Follow, PublishInput, PublishOut, Role, TreeFacts};
use vitrify_cli::engine::land;
use vitrify_cli::engine::publish::{self, append_questions, subject};
use vitrify_cli::specs;
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, GlobalRegions};
use vitrify_core::plan;

const ALL: [&str; 4] = ["U-001", "U-002", "U-003", "U-004"];

fn ids(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A code publish of calc's work head after a pass at `facts`'s key.
fn input(fx: &Fx, facts: &TreeFacts, generated: &[&str]) -> PublishInput {
    PublishInput {
        sdd: "calc".into(),
        commit: fx.work(),
        pass: Some((facts.sdds["calc"].key.clone(), 7)),
        code: true,
        generated: ids(generated),
        repaired: Vec::new(),
        hand_fixed: Vec::new(),
        questions: Vec::new(),
    }
}

fn published(out: PublishOut) -> (String, Follow, u32, Vec<String>) {
    match out {
        PublishOut::Published {
            commit,
            follow,
            rejections,
            asked,
        } => (commit, follow, rejections, asked),
        other => panic!("not published: {other:?}"),
    }
}

/// The plan of calc at a mainline commit, as the next run would make it.
fn next_plan(fx: &Fx, rev: &str) -> plan::SddPlan {
    let (model, mut loader) = specs::at_commit(&fx.repo, rev).unwrap();
    let regions = GlobalRegions::load(&model, &mut loader).unwrap();
    let p = plan::plan(&model, &Graph::from_repo(&model), &regions);
    p.sdd("calc").unwrap().clone()
}

#[test]
fn a_publish_without_origin_moves_mainline_and_records_the_state() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    let work = fx.work();
    let (commit, follow, rejections, asked) =
        published(publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap());
    assert_eq!((rejections, asked.len()), (0, 0));
    assert_eq!(follow, Follow::Followed);
    assert_eq!(fx.main(), commit);
    assert_eq!(fx.git(&["rev-parse", &format!("{commit}^")]), fx.run_base);
    assert_eq!(
        fx.message(&commit),
        format!(
            "vitrify: publish calc — generated U-001, U-002, U-003, U-004\n\nVitrify-Run: {JOB}"
        )
    );
    // the owned files and state.json, nothing else
    let changed = fx.git(&["diff", "--name-only", &fx.run_base, &commit]);
    assert_eq!(
        changed,
        "calc/__main__.py\ncalc/errors.py\ncalc/evaluator.py\ncalc/tokenizer.py\nspecs/calc/state.json"
    );
    let state = fx.state_at(&commit);
    let test = state.test.as_ref().unwrap();
    assert_eq!(
        (test.key.as_str(), test.run.as_str(), test.seconds),
        (landed.facts.sdds["calc"].key.as_str(), JOB, 7)
    );
    let (model, _) = specs::at_commit(&fx.repo, &commit).unwrap();
    let sdd = model.sdd("calc").unwrap();
    let on_work = fx.state_at(&work);
    for id in ALL {
        let rec = state.unit(id).unwrap();
        assert_eq!(rec.trace, on_work.unit(id).unwrap().trace, "{id}");
        assert_eq!(
            rec.code.as_deref(),
            Some(hash::code_hash(&model.tree, sdd.unit(id).unwrap()).as_str())
        );
        assert!(rec.blocked.is_empty());
    }
    assert_eq!(fx.recorded.lock().unwrap()["calc"], state);
    assert_eq!(fx.lock.lock().unwrap().tip, commit);

    // the next run has nothing to do
    let next = next_plan(&fx, &commit);
    assert!(next.test.is_none(), "{:?}", next.test);
    assert!(next.units.iter().all(|u| !u.is_dirty()));

    // the primary checkout followed, and is clean
    let on_disk = std::fs::read_to_string(fx.root.join("calc/__main__.py")).unwrap();
    assert_eq!(on_disk, reference("calc/__main__.py"));
    assert_eq!(fx.git(&["status", "--porcelain"]), "");

    // the work branch goes after Complete
    assert_eq!(publish::finish(&fx.ctx(), true).unwrap(), None);
    assert_eq!(fx.repo.rev_parse(land::WORK_REF).unwrap(), None);
}

#[test]
fn the_work_branch_stays_after_a_blocked_run() {
    let fx = Fx::calc();
    let landed = fx.land_reference("U-001", "calc/errors.py");
    assert_eq!(publish::finish(&fx.ctx(), false).unwrap(), None);
    assert_eq!(fx.work(), landed.head);
}

#[test]
fn a_publish_with_nothing_landed_is_tested() {
    assert_eq!(
        subject("calc", &[], &[], &[], &[]),
        "vitrify: publish calc — tested"
    );
    assert_eq!(
        subject(
            "calc",
            &ids(&["U-004", "U-005"]),
            &ids(&["U-004"]),
            &ids(&["U-003"]),
            &ids(&["Q-012"])
        ),
        "vitrify: publish calc — generated U-004, U-005; repaired U-004; fixed by hand U-003; asked Q-012"
    );
    let fx = Fx::calc();
    let facts = land::facts_at(&fx.ctx(), &fx.work(), 0).unwrap();
    let (commit, ..) = published(publish::publish(&fx.ctx(), &input(&fx, &facts, &[])).unwrap());
    assert!(
        fx.message(&commit)
            .starts_with("vitrify: publish calc — tested\n")
    );
}

#[test]
fn a_publish_through_origin_is_pushed_and_the_local_branch_follows() {
    let fx = Fx::calc_with_origin();
    let landed = fx.land_all();
    let (commit, follow, rejections, _) =
        published(publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap());
    assert_eq!((follow, rejections), (Follow::Followed, 0));
    let origin = fx.origin.as_ref().unwrap();
    assert_eq!(land_kit::git(origin, &["rev-parse", "main"]), commit);
    assert_eq!(fx.main(), commit);
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}

/// A `reference-transaction` hook that, when a fetch moves
/// `refs/remotes/origin/main`, has someone else push an unrelated commit
/// to origin: once, or every time.
fn race_on_fetch(fx: &Fx, other: &Path, once: bool) {
    let marker = fx.tmp.path().join("raced");
    let guard = if once {
        format!("[ -e '{m}' ] && exit 0\n: > '{m}'\n", m = marker.display())
    } else {
        String::new()
    };
    let hook = format!(
        "#!/bin/sh\n[ \"$1\" = committed ] || exit 0\ninput=$(cat)\ncase \"$input\" in *refs/remotes/origin/main*) ;; *) exit 0 ;; esac\n{guard}unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_QUARANTINE_PATH\ncd '{other}' || exit 0\ngit -c user.name=Other -c user.email=other@example.com commit -q --allow-empty -m race\ngit push -q origin HEAD:main\nexit 0\n",
        other = other.display()
    );
    let path = fx.root.join(".git/hooks/reference-transaction");
    write(&fx.root, ".git/hooks/reference-transaction", &hook);
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_rejected_push_is_rebuilt_on_the_new_tip() {
    let fx = Fx::calc_with_origin();
    let landed = fx.land_all();
    let other = fx.other_clone();
    fx.push_foreign(&other, "NOTES.md", "someone else's\n");
    race_on_fetch(&fx, &other, true);
    let out = publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap();
    let (commit, follow, rejections, _) = published(out);
    assert_eq!(rejections, 1);
    let foreign = land_kit::git(&other, &["rev-parse", "HEAD"]);
    assert_eq!(fx.git(&["rev-parse", &format!("{commit}^")]), foreign);
    let origin = fx.origin.as_ref().unwrap();
    assert_eq!(land_kit::git(origin, &["rev-parse", "main"]), commit);
    // the local branch and the primary checkout caught up past both
    assert_eq!(fx.main(), commit);
    assert_eq!(follow, Follow::Followed);
    assert!(fx.root.join("NOTES.md").exists());
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}

#[test]
fn five_lost_races_block_the_sdd() {
    let fx = Fx::calc_with_origin();
    let landed = fx.land_all();
    let other = fx.other_clone();
    fx.push_foreign(&other, "NOTES.md", "someone else's\n");
    race_on_fetch(&fx, &other, false);
    let before = fx.main();
    match publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap() {
        PublishOut::Blocked { cause } => assert_eq!(cause, "mainline keeps moving"),
        other => panic!("{other:?}"),
    }
    assert_eq!(fx.main(), before);
    let origin = fx.origin.as_ref().unwrap();
    let tip = land_kit::git(origin, &["log", "-1", "--format=%s", "main"]);
    assert_eq!(tip, "race");
}

#[test]
fn an_input_change_on_mainline_is_merged_and_tested_again() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    let old_work = fx.work();
    let moved = fx.commit_on_main("tests/__init__.py", "# shared test helpers\n");
    let out = publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap();
    let PublishOut::Retest { facts } = out else {
        panic!("{out:?}")
    };
    let head = fx.work();
    assert_eq!((facts.head.as_str(), facts.seq), (head.as_str(), 5));
    assert_eq!(
        fx.git(&["rev-parse", &format!("{head}^1"), &format!("{head}^2")]),
        format!("{old_work}\n{moved}")
    );
    assert_eq!(
        fx.message(&head),
        format!("vitrify: merge main\n\nVitrify-Base: {moved}")
    );
    assert_ne!(facts.sdds["calc"].key, landed.facts.sdds["calc"].key);
    assert!(facts.sdds["calc"].needs_code.is_empty());
    assert_eq!(fx.main(), moved, "mainline is not moved by a retest");
    assert_eq!(fx.lock.lock().unwrap().tip, moved);
    let model = fx.specs.read().unwrap().clone();
    assert_eq!(
        model.tree.get("tests/__init__.py").unwrap().oid,
        fx.git(&["rev-parse", &format!("{moved}:tests/__init__.py")])
    );

    // tested again, it publishes on the moved tip
    let (commit, ..) = published(publish::publish(&fx.ctx(), &input(&fx, &facts, &ALL)).unwrap());
    assert_eq!(fx.git(&["rev-parse", &format!("{commit}^")]), moved);
    assert_eq!(
        fx.state_at(&commit).test.unwrap().key,
        facts.sdds["calc"].key
    );
}

#[test]
fn a_mainline_change_to_a_generated_file_blocks_the_sdd() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    let moved = fx.commit_on_main("calc/__main__.py", "# by hand\n");
    match publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap() {
        PublishOut::Blocked { cause } => {
            assert_eq!(cause, "mainline changed generated files: calc/__main__.py")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fx.main(), moved);
}

#[test]
fn state_json_changed_on_both_sides_merges_by_record() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    let (first, ..) =
        published(publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap());
    // a repair lands after the publish, then mainline moves an input
    let again = fx.land("U-004", Role::Repair, &[]);
    fx.commit_on_main("tests/__init__.py", "# shared test helpers\n");
    let out = publish::publish(&fx.ctx(), &input(&fx, &again.facts, &[])).unwrap();
    let PublishOut::Retest { facts } = out else {
        panic!("{out:?}")
    };
    let merged = fx.state_at(&facts.head);
    let published_state = fx.state_at(&first);
    assert_eq!(merged.test, published_state.test);
    for id in ALL {
        assert_eq!(
            merged.unit(id).unwrap().code,
            published_state.unit(id).unwrap().code
        );
        assert_eq!(
            merged.unit(id).unwrap().trace,
            fx.state_at(&again.head).unit(id).unwrap().trace
        );
    }
}

#[test]
fn a_question_is_appended_to_decisions_and_recorded() {
    let fx = Fx::calc();
    fx.land_reference("U-001", "calc/errors.py");
    fx.land_reference("U-002", "calc/tokenizer.py");
    let landed = fx.land_reference("U-003", "calc/evaluator.py");
    let question = "Should a usage error\n print the program name?";
    let mut inp = input(&fx, &landed.facts, &["U-001", "U-002", "U-003"]);
    inp.questions = vec![("U-004".into(), question.into())];
    let (commit, _, _, asked) = published(publish::publish(&fx.ctx(), &inp).unwrap());
    assert_eq!(asked, ["Q-001"]);
    assert_eq!(
        fx.message(&commit).lines().next().unwrap(),
        "vitrify: publish calc — generated U-001, U-002, U-003; asked Q-001"
    );
    let decisions = fx.show(&commit, "specs/calc/decisions.md").unwrap();
    let today = &vitrify_cli::engine::events::now_utc()[..10];
    assert!(
        decisions.ends_with(&format!(
            "## Questions\n\n- **Q-001** ({today}, open) — reported by {JOB} on U-004: Should a usage error print the program name? Blocks U-004.\n"
        )),
        "{decisions}"
    );
    assert!(!decisions.contains("None."));
    let state = fx.state_at(&commit);
    let rec = state.unit("U-004").unwrap();
    assert_eq!(rec.blocked, ["Q-001"]);
    assert!(rec.trace.is_some());

    // the next run gives U-004 no session, until the question is resolved
    let next = next_plan(&fx, &commit);
    let u4 = next.unit("U-004").unwrap();
    assert!(!u4.wants_session() && u4.blocked.is_some(), "{u4:?}");
    let resolved = decisions.replace(
        &format!("({today}, open)"),
        &format!("({today}, resolved {today})"),
    );
    let head = fx.commit_on_main("specs/calc/decisions.md", &resolved);
    assert!(next_plan(&fx, &head).unit("U-004").unwrap().wants_session());
}

#[test]
fn a_questions_only_publish_changes_no_code() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    let inp = PublishInput {
        sdd: "calc".into(),
        commit: landed.head,
        pass: None,
        code: false,
        generated: ids(&ALL),
        repaired: Vec::new(),
        hand_fixed: Vec::new(),
        questions: vec![("U-004".into(), "Which exit code for a usage error".into())],
    };
    let (commit, _, _, asked) = published(publish::publish(&fx.ctx(), &inp).unwrap());
    assert_eq!(asked, ["Q-001"]);
    assert_eq!(
        fx.message(&commit),
        format!("vitrify: publish calc — asked Q-001\n\nVitrify-Run: {JOB}")
    );
    let changed = fx.git(&["diff", "--name-only", &fx.run_base, &commit]);
    assert_eq!(changed, "specs/calc/decisions.md\nspecs/calc/state.json");
    let state = fx.state_at(&commit);
    assert_eq!(state.test, None);
    assert_eq!(state.units.keys().collect::<Vec<_>>(), ["U-004"]);
    assert_eq!(state.unit("U-004").unwrap().code, None);
    assert!(
        fx.show(&commit, "specs/calc/decisions.md")
            .unwrap()
            .contains("on U-004: Which exit code for a usage error. Blocks U-004.")
    );
}

#[test]
fn questions_take_the_next_free_ids() {
    let text =
        "# D\n\n## Questions\n\n- **Q-007** (2026-01-01, resolved 2026-01-02) — old.\n".to_string();
    let qs = vec![
        ("U-001".to_string(), "One?".to_string()),
        ("U-002".to_string(), "Two".to_string()),
    ];
    let (out, ids) = append_questions(Some(text.clone()), "calc", "run-1", &qs, "2026-11-27");
    assert_eq!(ids, ["Q-008", "Q-009"]);
    assert_eq!(
        out,
        format!(
            "{text}- **Q-008** (2026-11-27, open) — reported by run-1 on U-001: One? Blocks U-001.\n- **Q-009** (2026-11-27, open) — reported by run-1 on U-002: Two. Blocks U-002.\n"
        )
    );
    let (fresh, ids) = append_questions(None, "calc", "run-1", &qs[..1], "2026-11-27");
    assert_eq!(ids, ["Q-001"]);
    assert_eq!(
        fresh,
        "# Decisions and questions — calc\n\n## Questions\n\n- **Q-001** (2026-11-27, open) — reported by run-1 on U-001: One? Blocks U-001.\n"
    );
}

#[test]
fn an_append_leaves_every_earlier_byte_of_decisions_as_it_was() {
    let qs = vec![
        ("U-003".to_string(), "Round half up?".to_string()),
        ("U-003".to_string(), "Signed zero?".to_string()),
    ];
    // trailing spaces, blank lines, and a placeholder an author wrote all
    // stay; entries follow them
    for text in [
        "# D\n\n## Questions\n\n- **Q-001** (2026-01-01, open) — old.  \n\n\n",
        "# D\n\n## Questions\n\nNone.\n",
        "# D\n\n## Questions\n- **Q-001** (2026-01-01, open) — old.\n",
    ] {
        let (out, ids) = append_questions(Some(text.into()), "calc", "run-1", &qs, "2026-11-27");
        assert!(out.starts_with(text), "{out:?}");
        assert_eq!(ids.len(), 2);
        assert!(
            out.ends_with("on U-003: Signed zero? Blocks U-003.\n"),
            "{out:?}"
        );
    }
    // the one byte it may add is the final newline a file lacks
    let text = "# D\n\n## Questions\n\n- **Q-001** (2026-01-01, open) — old.";
    let (out, _) = append_questions(Some(text.into()), "calc", "run-1", &qs, "2026-11-27");
    assert!(out.starts_with(&format!("{text}\n- **Q-002**")), "{out:?}");
}

#[test]
fn a_session_with_several_questions_parks_its_unit_on_each() {
    let fx = Fx::calc();
    fx.land_reference("U-001", "calc/errors.py");
    fx.land_reference("U-002", "calc/tokenizer.py");
    let landed = fx.land_reference("U-003", "calc/evaluator.py");
    let before = fx.show(&fx.main(), "specs/calc/decisions.md").unwrap();
    let mut inp = input(&fx, &landed.facts, &["U-001", "U-002", "U-003"]);
    inp.questions = vec![
        ("U-004".into(), "Usage on stdout or stderr?".into()),
        ("U-004".into(), "Exit 2 or 64?".into()),
    ];
    let (commit, _, _, asked) = published(publish::publish(&fx.ctx(), &inp).unwrap());
    assert_eq!(asked, ["Q-001", "Q-002"]);
    let decisions = fx.show(&commit, "specs/calc/decisions.md").unwrap();
    assert!(decisions.starts_with(&before), "{decisions}");
    let rec = fx.state_at(&commit);
    assert_eq!(rec.unit("U-004").unwrap().blocked, ["Q-001", "Q-002"]);
    // the unit stays parked while either is open
    let one = decisions.replacen("open)", "resolved 2026-12-01)", 1);
    let head = fx.commit_on_main("specs/calc/decisions.md", &one);
    let next = next_plan(&fx, &head);
    assert!(!next.unit("U-004").unwrap().wants_session());
    let both = one.replacen("open)", "resolved 2026-12-01)", 1);
    let head = fx.commit_on_main("specs/calc/decisions.md", &both);
    assert!(next_plan(&fx, &head).unit("U-004").unwrap().wants_session());
}

#[test]
fn the_primary_checkout_is_left_behind_when_a_local_file_is_in_the_way() {
    let fx = Fx::calc();
    let landed = fx.land_all();
    write(&fx.root, "calc/__main__.py", "mine\n");
    let from = fx.main();
    let (commit, follow, ..) =
        published(publish::publish(&fx.ctx(), &input(&fx, &landed.facts, &ALL)).unwrap());
    let Follow::Behind { warning } = follow else {
        panic!("{follow:?}")
    };
    assert!(warning.contains("calc/__main__.py"), "{warning}");
    assert!(warning.contains(" → "), "{warning}");
    assert_eq!(fx.main(), commit);
    assert_eq!(
        std::fs::read_to_string(fx.root.join("calc/__main__.py")).unwrap(),
        "mine\n"
    );
    let marker = fx.root.join(".vitrify/primary-behind");
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        format!("{from} {commit}\n")
    );

    // still in the way at the end: still behind
    assert!(publish::finish(&fx.ctx(), false).unwrap().is_some());
    // out of the way: the end of the run catches the checkout up
    std::fs::remove_file(fx.root.join("calc/__main__.py")).unwrap();
    assert_eq!(publish::finish(&fx.ctx(), true).unwrap(), None);
    assert!(!marker.exists());
    assert_eq!(
        std::fs::read_to_string(fx.root.join("calc/__main__.py")).unwrap(),
        reference("calc/__main__.py")
    );
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}
