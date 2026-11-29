//! `vitrify plan` on the calc fixture: goldens for a fresh repository, after
//! stamping, after a passing run, and after each kind of edit (scenarios 3,
//! 5, 19, 27 and 28, their plan halves); the JSON shape; the harness line;
//! and the refusals.

mod plan_kit;

use plan_kit::{CLAUDE_WORKS, Calc, stderr, stdout};

#[test]
fn a_fresh_repository_generates_every_unit_and_was_never_tested() {
    let c = Calc::new();
    insta::assert_snapshot!("fresh", c.plan());
}

#[test]
fn the_json_carries_the_same_content_deterministically() {
    let c = Calc::new();
    let out = c.run(&["plan", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let json = stdout(&out);
    insta::assert_snapshot!("fresh_json", json);
    assert_eq!(stdout(&c.run(&["plan", "--json"])), json);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["counts"]["generate"], 4);
    assert_eq!(v["sdds"][0]["test"], "never tested");
}

#[test]
fn stamped_and_committed_units_need_no_code() {
    let c = Calc::new();
    c.add_code();
    let out = c.run(&["stamp", "--sdd", "calc"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    c.commit("calc: hand-written code");
    insta::assert_snapshot!("stamped", c.plan());
}

#[test]
fn edits_after_a_passing_run_regenerate_and_test_what_they_touch() {
    let c = Calc::new();
    c.publish();
    let base = c.head();
    let mut out = String::new();
    let mut case = |name: &str, edit: &dyn Fn(&Calc), commit: bool| {
        edit(&c);
        if commit {
            c.commit(name);
        }
        out.push_str(&format!("== {name}\n{}", c.plan()));
        c.reset(&base);
    };
    case("after a passing run", &|_| {}, true);
    // scenario 3: only the contract's consumers regenerate
    case(
        "a contract edited",
        &|c| {
            c.append(
                "specs/calc/contracts/C-002-token-stream.md",
                "\nA new rule.\n",
            )
        },
        true,
    );
    // scenario 27: the units whose rows name the pre-written test
    case(
        "a pre-written test edited",
        &|c| c.append("tests/test_cli.py", "\n# one more check\n"),
        true,
    );
    // scenarios 5 and 28: no session, a test pass with the unit's rows
    case(
        "an owned file edited by hand",
        &|c| c.append("calc/evaluator.py", "\n# tidied by hand\n"),
        true,
    );
    // scenario 19: the plan shows an edit that is not committed yet
    case(
        "an uncommitted unit edit",
        &|c| c.append("specs/calc/units/U-001-errors.md", "\nOne more sentence.\n"),
        false,
    );
    // scenario 4: an edit that changes no behavior, then stamp
    case(
        "a unit edited and stamped",
        &|c| {
            c.append("specs/calc/units/U-001-errors.md", "\nOne more sentence.\n");
            let out = c.run(&["stamp", "calc:U-001"]);
            assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        },
        true,
    );
    case(
        "an edit outside every reading set",
        &|c| {
            c.append(
                "specs/calc/sdd.md",
                "\n## Notes\n\nNo session reads this.\n",
            )
        },
        true,
    );
    insta::assert_snapshot!("after_edits", out);
}

#[test]
fn the_harness_comes_from_the_probe_record() {
    let c = Calc::new();
    assert!(
        c.plan()
            .lines()
            .next()
            .unwrap()
            .ends_with("· harness none → vitrify probe")
    );
    c.with_probe(CLAUDE_WORKS);
    let plan = c.plan();
    assert_eq!(
        plan.lines().next().unwrap(),
        "1 SDD · generate 4 units · test 1 SDD · 0 blocked · harness claude"
    );
}

#[test]
fn a_higher_run_workers_is_suggested_when_units_wait() {
    let c = Calc::new();
    let out = c
        .vitrify()
        .arg("plan")
        .env("VITRIFY_RUN_WORKERS", "2")
        .output()
        .unwrap();
    assert!(
        stdout(&out).contains(
            "  note     4 units need code and run.workers is 2: set run.workers to 4 to start them all at once\n"
        ),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_state_json_that_does_not_parse_refuses_naming_it() {
    let c = Calc::new();
    c.write("specs/calc/state.json", "{ not json\n");
    let out = c.run(&["plan"]);
    assert_eq!(out.status.code(), Some(3));
    let err = stderr(&out);
    let last = err.lines().last().unwrap();
    assert!(last.starts_with("error: specs/calc/state.json"), "{err}");
    assert!(last.contains("→ fix the file"), "{err}");
}

#[test]
fn an_sdd_at_another_schema_refuses_naming_it() {
    let c = Calc::new();
    let sdd = c
        .read("specs/calc/sdd.md")
        .replace("schema_version: 3.0", "schema_version: 2.2");
    c.write("specs/calc/sdd.md", &sdd);
    let out = c.run(&["plan"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("error: specs/calc/sdd.md: schema_version `2.2` is not 3.0 →"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn outside_a_git_repository_plan_refuses_naming_git_init() {
    let c = Calc::new();
    let outside = c.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let out = c
        .vitrify()
        .arg("plan")
        .current_dir(&outside)
        .env("GIT_CEILING_DIRECTORIES", c.tmp.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(stderr(&out).contains("git init"), "{}", stderr(&out));
}

#[test]
fn every_command_that_needs_a_repository_refuses_alike_outside_one() {
    let c = Calc::new();
    let outside = c.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let want =
        " is not in a git repository → run vitrify inside a git repository (`git init` makes one)";
    for args in [
        &["plan"][..],
        &["lint"],
        &["stamp", "--sdd", "calc"],
        &["status"],
        &["run"],
    ] {
        let out = c
            .vitrify()
            .args(args)
            .current_dir(&outside)
            .env("GIT_CEILING_DIRECTORIES", c.tmp.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3), "{args:?}: {}", stderr(&out));
        let err = stderr(&out);
        let last = err.trim_end().lines().last().unwrap_or("");
        assert!(last.starts_with("error: "), "{args:?}: {last}");
        assert!(last.ends_with(want), "{args:?}: {last}");
        assert!(last.contains("outside"), "{args:?}: {last}");
    }
}
