//! Golden tests for lint: calc is clean, and each check finds a defect
//! planted in a copy of calc or in a small hand-made bundle, printed as the
//! CLI prints it. Then the run's helpers over the findings.

mod common;

use std::collections::BTreeMap;

use common::{calc_dir, read_dirs, repo_of};
use vitrify_core::graph::Graph;
use vitrify_core::lint::{self, Check, Finding, Severity};

const BUDGET: usize = 65536;

type Files = BTreeMap<String, Vec<u8>>;

fn calc() -> Files {
    read_dirs(&[calc_dir().join("repo")])
}

fn lint_with(files: &Files, budget: usize) -> Vec<Finding> {
    let (repo, _) = repo_of(files);
    let graph = Graph::from_repo(&repo);
    lint::lint(&repo, &graph, budget)
}

/// The findings as `vitrify lint` prints them.
fn lines(files: &Files) -> Vec<String> {
    lint_with(files, BUDGET)
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn text(files: &Files, path: &str) -> String {
    String::from_utf8(files[path].clone()).unwrap()
}

fn put(files: &mut Files, path: &str, content: &str) {
    files.insert(path.to_string(), content.as_bytes().to_vec());
}

/// Replaces `from` with `to` in one file; `from` must be there.
fn edit(files: &mut Files, path: &str, from: &str, to: &str) {
    let t = text(files, path);
    assert!(t.contains(from), "{path} has no {from:?}");
    put(files, path, &t.replacen(from, to, 1));
}

const SDD: &str = "specs/calc/sdd.md";
const U1: &str = "specs/calc/units/U-001-errors.md";
const U3: &str = "specs/calc/units/U-003-evaluator.md";
const C2: &str = "specs/calc/contracts/C-002-token-stream.md";

/// A second SDD, `lib`, governing `lib/`, with one unit and one contract.
fn with_lib(files: &mut Files, front: &str) {
    put(
        files,
        "specs/lib/sdd.md",
        &format!(
            "---\nsdd: lib\ntitle: Lib\nschema_version: 4.0\nstatus: Active\ntdd: ../../docs/tdd/calc.md\nscope_roots: [lib/]\ninputs: []\n{front}commands:\n  bootstrap: none\n  build: none\n  lint: none\n  test: none\n---\n## Overview\no\n## Ground Rules\ng\n## Technology Decisions\nt\n"
        ),
    );
    put(
        files,
        "specs/lib/units/U-001-core.md",
        "---\nunit: U-001\ntitle: Core\nowns: [lib/core.py]\nconsumes: [C-001]\n---\n## Requirements\n- **U-001.R1** — THE SYSTEM SHALL be.\n## Approach\n- Write it.\n## Verification\n| Covers | Command |\n| --- | --- |\n| R1 | `true` |\n",
    );
    put(
        files,
        "specs/lib/contracts/C-001-core.md",
        "# C-001 — Core\n\n- Producer: U-001\n\n## Surface\ns\n## Semantics\nm\n",
    );
}

#[test]
fn calc_is_clean() {
    assert_eq!(lines(&calc()), Vec::<String>::new());
}

#[test]
fn l1_format() {
    let mut f = calc();
    edit(&mut f, U1, "unit: U-001\n", "unit: U-01\n");
    edit(&mut f, SDD, "title: calc", "titel: calc");
    put(&mut f, "specs/calc/contracts/C-9-bad.md", "# C-9 — Bad\n");
    put(&mut f, "specs/calc/state.json", "{\"format\": 3,}\n");
    assert_eq!(
        lines(&f),
        [
            "calc: [L1] specs/calc/contracts/C-9-bad.md: a contract file is named `C-###-<name>.md` → rename the file to `C-###-<name>.md`",
            "calc: [L1] specs/calc/sdd.md: missing key `title` → add `title:` to the front matter (`vitrify schema sdd`, §2)",
            "calc: [L1] specs/calc/sdd.md:3: unknown key `titel` → remove the key, or correct its spelling (`vitrify schema sdd`, §2)",
            "calc: [L1] specs/calc/state.json:1: state.json: trailing comma at line 1 column 14 → restore it from git (`git checkout -- specs/calc/state.json`): only vitrify writes `state.json`",
            "calc: [L1] specs/calc/units/U-001-errors.md:2: unit `U-01` is not U-### → write `unit:` as the `U-###` of the file name",
        ]
    );
}

#[test]
fn l1_a_shared_slug_and_a_duplicate_id() {
    let mut f = calc();
    let (unit, sdd) = (text(&f, U1), text(&f, SDD));
    put(&mut f, "specs/calc/units/U-001-again.md", &unit);
    put(&mut f, "other/calc/sdd.md", &sdd);
    let out = lines(&f);
    assert!(out.contains(&"calc: [L1] specs/calc/units/U-001-errors.md: unit U-001 is also defined in specs/calc/units/U-001-again.md → give one of them the next free id; ids are never reused".to_string()), "{out:#?}");
    assert!(out.contains(&"calc: [L1] specs/calc/sdd.md: slug `calc` is also the slug of other/calc/sdd.md → give one of the two SDDs another slug".to_string()), "{out:#?}");
}

#[test]
fn l1_refuses_schema_2_2_by_name() {
    let mut f = calc();
    put(
        &mut f,
        "specs/old/sdd.md",
        "---\nsdd: old\nschema_version: 2.2\nversion: 1.0.0\n---\n",
    );
    assert_eq!(
        lines(&f),
        [
            "old: [L1] specs/old/sdd.md:3: schema_version `2.2` is not 4.0 → rewrite the SDD in schema 4.0 and set `schema_version: 4.0` (`vitrify schema sdd`)"
        ]
    );
}

#[test]
fn l2_scope() {
    let mut f = calc();
    with_lib(
        &mut f,
        "tests: [lib/tests/, other/]\nunmanaged: [lib/tests/vendored/]\n",
    );
    edit(
        &mut f,
        "specs/lib/sdd.md",
        "scope_roots: [lib/]",
        "scope_roots: [lib/, calc/x/, specs/]",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L2] scope_roots calc/: overlaps `calc/x/`, a scope root of lib → make the scope roots of calc and lib disjoint",
            "lib: [L2] scope_roots calc/x/: overlaps `calc/`, a scope root of calc → make the scope roots of lib and calc disjoint",
            "lib: [L2] scope_roots specs/: contains the SDD directory of calc (specs/calc/) → move the SDD directory out of every scope root, or narrow the root",
            "lib: [L2] scope_roots specs/: contains the SDD directory of lib (specs/lib/) → move the SDD directory out of every scope root, or narrow the root",
            "lib: [L2] tests other/: is outside the scope roots → list only paths inside `scope_roots` in `tests:`, or widen `scope_roots` to cover it",
            "lib: [L2] unmanaged lib/tests/vendored/: overlaps `lib/tests/` of `tests:` → a path is a test or unmanaged, never both: narrow one of the two",
        ]
    );
}

#[test]
fn l3_ownership() {
    let mut f = calc();
    // U-003 also claims every module, which U-001 owns, and one outside
    edit(
        &mut f,
        U3,
        "  - calc/evaluator.py\n",
        "  - calc/evaluator.py\n  - calc/e*.py\n  - docs/x.md\n  - calc/__init__.py\n",
    );
    // a file nobody accounts for
    put(&mut f, "calc/stray.py", "x = 1\n");
    assert_eq!(
        lines(&f),
        [
            "calc: [L3] U-001 owns calc/errors.py: can match a path that calc:U-003 owns through `calc/e*.py` → give every path one owner: narrow one of the two globs",
            "calc: [L3] U-003 owns calc/__init__.py: overlaps `calc/__init__.py` of `unmanaged:` → a path is owned or unmanaged, never both: narrow one of the two",
            "calc: [L3] U-003 owns calc/e*.py: can match a path that calc:U-001 owns through `calc/errors.py` → give every path one owner: narrow one of the two globs",
            "calc: [L3] U-003 owns docs/x.md: is outside the scope roots → own only paths inside `scope_roots`, or widen `scope_roots` to cover it",
            "calc: [L3] calc/stray.py: is under a scope root, but no unit owns it and it is neither a test nor unmanaged → add it to a unit's `owns`, to `tests:` or to `unmanaged:`, or delete it",
        ]
    );
}

#[test]
fn l3_owns_overlap_across_sdds() {
    let mut f = calc();
    with_lib(&mut f, "");
    edit(
        &mut f,
        "specs/lib/units/U-001-core.md",
        "owns: [lib/core.py]",
        "owns: [lib/core.py, calc/**]",
    );
    let out = lines(&f);
    assert!(out.contains(&"lib: [L3] U-001 owns calc/**: can match a path that calc:U-002 owns through `calc/tokenizer.py` → give every path one owner: narrow one of the two globs".to_string()), "{out:#?}");
    assert!(out.contains(&"calc: [L3] U-002 owns calc/tokenizer.py: can match a path that lib:U-001 owns through `calc/**` → give every path one owner: narrow one of the two globs".to_string()), "{out:#?}");
}

#[test]
fn l4_references() {
    let mut f = calc();
    with_lib(&mut f, "depends_on: [nope, calc]\n");
    edit(&mut f, SDD, "status: Active", "status: Draft");
    edit(
        &mut f,
        "specs/lib/units/U-001-core.md",
        "consumes: [C-001]",
        "consumes: [C-001, C-009, calc:C-002, zzz:C-001]",
    );
    edit(&mut f, C2, "- Producer: U-002", "- Producer: U-042");
    assert_eq!(
        lines(&f),
        [
            "calc: [L4] C-002 Producer U-042: names no unit of calc → name the unit of this SDD that implements the surface, or write `external — <what it transcribes>`",
            "lib: [L4] U-001 consumes C-009: lib has no contract C-009 → correct the entry, or write the contract (`vitrify new contract <name> --sdd lib`)",
            "lib: [L4] U-001 consumes calc:C-002: calc is Draft, and an Active SDD consumes no Draft SDD's contract → set calc to `status: Active`, or this SDD to `status: Draft`",
            "lib: [L4] U-001 consumes zzz:C-001: names no SDD `zzz` → correct the slug, or remove the entry",
            "lib: [L4] depends_on calc: calc is Draft, and an Active SDD depends on no Draft SDD → set calc to `status: Active`, or this SDD to `status: Draft`",
            "lib: [L4] depends_on nope: names no SDD → correct the slug, or remove it from `depends_on`",
        ]
    );
}

#[test]
fn l4_a_cycle_is_an_error_in_every_sdd_on_it() {
    // two SDDs that depend on each other
    let mut f = calc();
    with_lib(&mut f, "depends_on: [calc]\n");
    edit(
        &mut f,
        SDD,
        "inputs: []\n",
        "inputs: []\ndepends_on: [lib]\n",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L4] cycle calc → lib → calc: SDDs may not depend on each other in a cycle → break the cycle: move the shared code into an SDD they all depend on, or read the other side through a contract only",
            "lib: [L4] cycle calc → lib → calc: SDDs may not depend on each other in a cycle → break the cycle: move the shared code into an SDD they all depend on, or read the other side through a contract only",
        ]
    );
}

#[test]
fn l4_an_sdd_that_depends_on_itself() {
    let mut f = calc();
    edit(
        &mut f,
        SDD,
        "inputs: []\n",
        "inputs: []\ndepends_on: [calc]\n",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L4] cycle calc → calc: an SDD may not depend on itself → remove calc from its own `depends_on`"
        ]
    );
}

#[test]
fn l5_reading_set() {
    let f = calc();
    let (repo, _) = repo_of(&f);
    let sdd = repo.sdd("calc").unwrap();
    let size =
        |id: &str| vitrify_core::hash::reading_set(&repo, sdd, sdd.unit(id).unwrap(), BUDGET).bytes;
    // a budget U-004 is over and U-003 is 95% of
    let (u3, u4) = (size("U-003"), size("U-004"));
    assert!(u4 > u3);
    let budget = u3 * 100 / 95;
    assert!(u4 > budget);
    let out: Vec<String> = lint_with(&f, budget)
        .iter()
        .filter(|x| x.subject.starts_with("U-003") || x.subject.starts_with("U-004"))
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        out,
        [
            format!(
                "calc: [L5 note] U-003 reading set: is {u3} of {budget} bytes (95%): {} bytes of headroom → keep the unit and its contracts within the budget, or split the unit before it outgrows it",
                budget - u3
            ),
            format!(
                "calc: [L5] U-004 reading set: is {u4} bytes, over the budget of {budget} by {} → cut the unit's text or what it consumes, or split the unit (`lint.readset_budget_bytes` sets the budget)",
                u4 - budget
            ),
        ]
    );
}

#[test]
fn l6_coverage() {
    let mut f = calc();
    edit(&mut f, U3, "| R1-R4, R5–R8 |", "| R1-R3, R5–R8 |");
    edit(&mut f, U1, "## Requirements", "## Needs");
    // Constraints and Approach are optional
    edit(&mut f, U1, "## Approach", "## Notes");
    edit(&mut f, C2, "## Semantics", "## Meaning");
    assert_eq!(
        lines(&f),
        [
            "calc: [L6] C-002: has no `## Semantics` region → give the contract `## Surface` and `## Semantics` (`vitrify schema sdd`, §5)",
            "calc: [L6] U-001: has no `## Requirements` region → give the unit `## Requirements` and `## Verification`, with `## Constraints` and `## Approach` where it needs them (`vitrify schema sdd`, §4)",
            "calc: [L6] U-003.R4: is covered by no Verification row → add R4 to a row's Covers, or add a row that covers it",
        ]
    );
}

#[test]
fn l1_refuses_the_3_0_implementation_region() {
    let mut f = calc();
    edit(&mut f, U1, "## Approach", "## Implementation");
    let found = lines(&f);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("calc: [L1] specs/calc/units/U-001-errors.md:"),
        "{found:?}"
    );
    assert!(
        found[0].ends_with(": schema 4.0 splits Implementation into Constraints and Approach → move each binding line (an exact surface or a prohibition, with its reason) to `## Constraints` and the rest to `## Approach` (`vitrify schema sdd`, §4)"),
        "{found:?}"
    );
}

#[test]
fn l7_questions() {
    let mut f = calc();
    edit(
        &mut f,
        "specs/calc/decisions.md",
        "## Questions\n",
        "## Questions\n\n- **Q-001** (2026-11-01, open) — Which base? Blocks U-002.\n- **Q-002** (2026-11-01, resolved 2026-11-02) — Done. Blocks U-001.\n",
    );
    edit(
        &mut f,
        "specs/calc/units/U-002-tokenizer.md",
        "## Approach\n",
        "## Approach\n- The base is OPEN(Q-001).\n",
    );
    edit(
        &mut f,
        U3,
        "## Approach\n",
        "## Approach\n- Rounding is OPEN(Q-007).\n",
    );
    edit(
        &mut f,
        U1,
        "## Approach\n",
        "## Approach\n- Settled by OPEN(Q-002).\n",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L7 note] U-002: is not built while Q-001 is open → answer Q-001 in the text it decides, remove its `OPEN(Q-001)` markers, and mark it `(<date>, resolved <date>)` in specs/calc/decisions.md",
            "calc: [L7] U-003 OPEN(Q-007): names no entry of specs/calc/decisions.md → add `- **Q-007** (<date>, open) — <question>. Blocks U-003.` to specs/calc/decisions.md, or correct the id",
        ]
    );
}

#[test]
fn l7_a_question_a_session_raised() {
    let mut f = calc();
    edit(
        &mut f,
        "specs/calc/decisions.md",
        "## Questions\n",
        "## Questions\n\n- **Q-001** (2026-11-01, open) — reported by run-x on U-004: Which exit code? Blocks U-004.\n",
    );
    put(
        &mut f,
        "specs/calc/state.json",
        "{\n  \"format\": 4,\n  \"units\": {\n    \"U-004\": {\n      \"blocked\": [\"Q-001\", \"Q-002\"]\n    }\n  }\n}\n",
    );
    edit(
        &mut f,
        "specs/calc/decisions.md",
        "Blocks U-004.\n",
        "Blocks U-004.\n- **Q-002** (2026-11-01, open) — reported by run-x on U-004: Which stream? Blocks U-004.\n",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L7 note] U-004: is not built while Q-001, which a session raised, is open and its spec is unchanged → answer Q-001 in the unit's spec, and mark it `(<date>, resolved <date>)` in specs/calc/decisions.md",
            "calc: [L7 note] U-004: is not built while Q-002, which a session raised, is open and its spec is unchanged → answer Q-002 in the unit's spec, and mark it `(<date>, resolved <date>)` in specs/calc/decisions.md",
        ]
    );
    // a state.json of 0.10.0 is refused by name, with the upgrade's fix
    put(
        &mut f,
        "specs/calc/state.json",
        "{\n  \"format\": 3,\n  \"units\": {\n    \"U-004\": {\n      \"blocked\": \"Q-001\"\n    }\n  }\n}\n",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L1] specs/calc/state.json: `state.json` is format 3; this vitrify reads format 4 → delete it (`git rm specs/calc/state.json`), after answering any open question a session raised, then run `vitrify stamp --sdd <slug>` if its code meets its spec (the 0.11.0 upgrade note)"
        ]
    );
}

#[test]
fn l8_tdd_and_commands() {
    let mut f = calc();
    edit(
        &mut f,
        "docs/tdd/calc.md",
        "status: Approved",
        "status: In Review",
    );
    edit(&mut f, SDD, "  bootstrap: none\n", "");
    with_lib(&mut f, "");
    edit(
        &mut f,
        "specs/lib/sdd.md",
        "tdd: ../../docs/tdd/calc.md",
        "tdd: ../../docs/tdd/lib.md",
    );
    assert_eq!(
        lines(&f),
        [
            "calc: [L8] commands.bootstrap: is missing → add `bootstrap: <command>` under `commands:`, or `bootstrap: none`",
            "calc: [L8] tdd ../../docs/tdd/calc.md: the TDD is In Review, and an Active SDD needs an Approved TDD → set `status: Approved` in docs/tdd/calc.md once it is approved, or this SDD to `status: Draft`",
            "lib: [L8] tdd ../../docs/tdd/lib.md: names no file (docs/tdd/lib.md) → point `tdd:` at the TDD's path from specs/lib/sdd.md, or write the TDD (`vitrify new tdd <slug>`)",
        ]
    );
}

#[test]
fn inputs_left_out_is_a_note() {
    let mut f = calc();
    edit(&mut f, SDD, "inputs: []\n", "");
    let found = lint_with(&f, BUDGET);
    assert_eq!(
        found.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "calc: [note] inputs: is left out: any change outside the scope roots re-tests this SDD → list what the commands read outside the scope roots in `inputs:`, or write `inputs: []` for nothing"
        ]
    );
    assert_eq!(found[0].severity, Severity::Note);
    assert_eq!(found[0].check, Check::Note);
}

#[test]
fn findings_serialize_in_field_order() {
    let mut f = calc();
    edit(&mut f, SDD, "inputs: []\n", "");
    let json = serde_json::to_string(&lint_with(&f, BUDGET)).unwrap();
    assert!(
        json.starts_with(r#"[{"slug":"calc","check":"note","subject":"inputs","cause":"#),
        "{json}"
    );
    assert!(json.ends_with(r#""severity":"note"}]"#), "{json}");
}

#[test]
fn the_run_refuses_a_cycle_and_blocks_downstream_of_an_error() {
    let mut f = calc();
    with_lib(&mut f, "depends_on: [calc]\n");
    let app = text(&f, "specs/lib/sdd.md")
        .replace("sdd: lib", "sdd: app")
        .replace("lib/", "app/")
        .replace("[calc]", "[lib]");
    put(&mut f, "specs/app/sdd.md", &app);
    // an error in calc blocks calc, lib and app; no cycle
    edit(&mut f, U3, "| R1-R4, R5–R8 |", "| R1-R3, R5–R8 |");
    let (repo, _) = repo_of(&f);
    let graph = Graph::from_repo(&repo);
    let found = lint::lint(&repo, &graph, BUDGET);
    assert!(lint::refuses_run(&found).is_empty());
    let blocked = lint::blocked_sdds(&found, &graph);
    assert_eq!(
        blocked.into_iter().collect::<Vec<_>>(),
        [
            (
                "app".to_string(),
                "depends on calc, which has lint errors".to_string()
            ),
            (
                "calc".to_string(),
                "lint [L6] U-003.R4: is covered by no Verification row".to_string()
            ),
            (
                "lib".to_string(),
                "depends on calc, which has lint errors".to_string()
            ),
        ]
    );

    // a cycle between lib and app refuses the run
    edit(
        &mut f,
        "specs/lib/sdd.md",
        "depends_on: [calc]",
        "depends_on: [calc, app]",
    );
    let (repo, _) = repo_of(&f);
    let graph = Graph::from_repo(&repo);
    let found = lint::lint(&repo, &graph, BUDGET);
    assert_eq!(lint::refuses_run(&found), ["app → lib → app"]);
}

#[test]
fn notes_block_nothing() {
    let mut f = calc();
    edit(&mut f, SDD, "inputs: []\n", "");
    let (repo, _) = repo_of(&f);
    let graph = Graph::from_repo(&repo);
    let found = lint::lint(&repo, &graph, BUDGET);
    assert_eq!(found.len(), 1);
    assert!(lint::blocked_sdds(&found, &graph).is_empty());
    assert!(lint::refuses_run(&found).is_empty());
}

#[test]
fn l1_notes_a_decisions_file_without_a_final_newline() {
    let mut f = calc();
    let path = "specs/calc/decisions.md";
    let text = String::from_utf8(f[path].clone()).unwrap();
    put(&mut f, path, text.trim_end());
    assert_eq!(
        lines(&f),
        [
            "calc: [L1 note] specs/calc/decisions.md: has no final newline, so the run's first appended question would add one to your last line → end the file with a newline, in your own commit"
        ]
    );
}
