//! Unit states, SDD states and priority, on a two-SDD in-memory repository:
//! `app` depends on `lib`.

mod common;

use std::collections::BTreeMap;

use common::{files, repo_of};
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, DefaultInputs, GlobalRegions};
use vitrify_core::plan::{self, Blocked, Plan, TestReason, UnitStatus};
use vitrify_core::spec::Repo;
use vitrify_core::state::{State, TestRecord};

fn sdd_md(slug: &str, extra: &str, rules: &str) -> String {
    format!(
        "---\nsdd: {slug}\ntitle: {slug}\nschema_version: 3.0\nstatus: Active\ntdd: ../../docs/{slug}.md\n{extra}commands:\n  bootstrap: none\n  build: none\n  lint: none\n  test: make test-{slug}\n---\n## Overview\no\n## Ground Rules\n{rules}\n## Technology Decisions\nt\n"
    )
}

fn unit(id: &str, owns: &str, consumes: &str, body: &str, row: &str) -> String {
    format!(
        "---\nunit: {id}\ntitle: {id}\nowns: [{owns}]\nconsumes: [{consumes}]\n---\n## Requirements\n- **{id}.R1** — {body}\n## Implementation\n- x\n## Verification\n| Covers | Command |\n| --- | --- |\n| all | `{row}` |\n"
    )
}

/// The base repository.
fn base() -> BTreeMap<String, Vec<u8>> {
    let lib = sdd_md(
        "lib",
        "scope_roots: [lib/]\ntests: [lib/tests/]\ninputs: []\n",
        "g",
    );
    let app = sdd_md("app", "scope_roots: [app/]\ndepends_on: [lib]\n", "g");
    let units = [
        (
            "specs/lib/units/U-001-core.md",
            unit(
                "U-001",
                "lib/core.py",
                "C-001",
                "core",
                "python3 lib/tests/test_core.py",
            ),
        ),
        (
            "specs/lib/units/U-002-open.md",
            unit("U-002", "lib/open.py", "", "OPEN(Q-001) undecided", "true"),
        ),
        (
            "specs/lib/units/U-003-asked.md",
            unit("U-003", "lib/asked.py", "", "asked", "true"),
        ),
        (
            "specs/lib/units/U-004-raised.md",
            unit("U-004", "lib/raised.py", "", "raised", "true"),
        ),
        (
            "specs/app/units/U-001-main.md",
            unit("U-001", "app/main.py", "lib:C-001", "main", "make app"),
        ),
    ];
    let mut fs = files(&[
        ("specs/lib/sdd.md", lib.as_str()),
        (
            "specs/lib/contracts/C-001-api.md",
            "# C-001 — API\n- Producer: U-001\n## Surface\nf()\n## Semantics\ns\n",
        ),
        (
            "specs/lib/decisions.md",
            "- **Q-001** (2026-11-01, open) — ?\n- **Q-002** (2026-11-01, open) — ?\n- **Q-003** (2026-11-01, open) — ?\n",
        ),
        ("specs/app/sdd.md", app.as_str()),
        (
            "docs/lib.md",
            "---\ntdd: lib\ntitle: lib\nstatus: Approved\n---\n",
        ),
        (
            "docs/app.md",
            "---\ntdd: app\ntitle: app\nstatus: Approved\n---\n",
        ),
        ("lib/core.py", "core"),
        ("lib/asked.py", "asked"),
        ("lib/raised.py", "raised"),
        ("lib/tests/test_core.py", "test"),
        ("app/main.py", "main"),
        ("README.md", "readme"),
    ]);
    for (p, t) in units {
        fs.insert(p.to_string(), t.into_bytes());
    }
    fs
}

fn plan_of(repo: &Repo, loader: &mut vitrify_core::tree::MemoryLoader) -> Plan {
    let regions = GlobalRegions::load(repo, loader).unwrap();
    plan::plan(repo, &Graph::from_repo(repo), &regions)
}

/// `base()` after a passing run: every trace, code hash and test record
/// recorded, except for lib U-002, which `OPEN(Q-001)` kept from any
/// session; the sessions of lib U-003 and U-004 raised Q-002 and Q-003.
fn published() -> BTreeMap<String, Vec<u8>> {
    let mut fs = base();
    let (repo, mut loader) = repo_of(&fs);
    let p = plan_of(&repo, &mut loader);
    let defaults = DefaultInputs::new(&repo);
    let graph = Graph::from_repo(&repo);
    for (slug, seconds) in [("lib", 100), ("app", 50)] {
        let sdd = repo.sdd(slug).unwrap();
        let mut st = State::default();
        for u in p
            .sdd(slug)
            .unwrap()
            .units
            .iter()
            .filter(|u| u.blocked.is_none())
        {
            st.set_trace(&u.id, u.trace.clone());
            st.set_code(&u.id, u.code.clone());
        }
        if slug == "lib" {
            st.set_blocked("U-003", Some("Q-002".into()));
            st.set_blocked("U-004", Some("Q-003".into()));
        }
        st.set_test(TestRecord {
            key: hash::test_key(&repo, &graph, sdd, &defaults),
            run: "run-1".into(),
            seconds,
        });
        fs.insert(
            format!("specs/{slug}/state.json"),
            st.to_json().into_bytes(),
        );
    }
    fs
}

/// The plan of `published()` with edits, keeping the published objects in
/// the repository.
fn after(edits: &[(&str, &str)]) -> Plan {
    let before = published();
    let mut fs = before.clone();
    for (p, t) in edits {
        fs.insert(p.to_string(), t.as_bytes().to_vec());
    }
    let (repo, mut loader) = repo_of(&fs);
    for b in before.values() {
        loader.insert(common::blob_id(b), b.clone());
    }
    plan_of(&repo, &mut loader)
}

fn text(path: &str) -> String {
    String::from_utf8(base()[path].clone()).unwrap()
}

fn line(p: &Plan) -> String {
    p.sdds
        .iter()
        .map(|s| {
            let units: Vec<String> = s
                .units
                .iter()
                .map(|u| {
                    let why: Vec<String> = u.needs_code.iter().map(|r| r.to_string()).collect();
                    format!("{}={:?}({})", u.id, u.status(), why.join(","))
                })
                .collect();
            let test = s.test.as_ref().map_or("clean".into(), |t| t.to_string());
            format!("{} [{}] {}", s.slug, test, units.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn a_new_repository_needs_everything() {
    let (repo, mut loader) = repo_of(&base());
    let p = plan_of(&repo, &mut loader);
    assert_eq!(
        line(&p),
        "lib [never tested] U-001=NeedsCode(new) U-002=Blocked(new) U-003=NeedsCode(new) U-004=NeedsCode(new) | \
         app [never tested] U-001=NeedsCode(new)"
    );
    let lib = p.sdd("lib").unwrap();
    assert_eq!(
        lib.unit("U-002").unwrap().blocked,
        Some(Blocked::Open("Q-001".into()))
    );
    assert_eq!(
        p.dispatch_order(),
        vec![
            ("lib", "U-001"),
            ("lib", "U-003"),
            ("lib", "U-004"),
            ("app", "U-001")
        ]
    );
}

#[test]
fn after_a_run_only_the_open_questions_are_left() {
    let p = after(&[]);
    assert_eq!(
        line(&p),
        "lib [clean] U-001=Clean() U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | app [clean] U-001=Clean()"
    );
    let u4 = p.sdd("lib").unwrap().unit("U-004").unwrap();
    assert_eq!(u4.blocked, Some(Blocked::Raised("Q-003".into())));
    assert!(!u4.runs_rows());
}

/// A case: its name, the edits, the plan expected.
type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

#[test]
fn edits_reach_exactly_what_they_change() {
    let contract = format!("{}more\n", text("specs/lib/contracts/C-001-api.md"));
    let lib_md = text("specs/lib/sdd.md");
    let outside = lib_md.replace("## Overview\no", "## Overview\nedited");
    let inside = lib_md.replace("## Ground Rules\ng", "## Ground Rules\ng2");
    let unit_edit = text("specs/lib/units/U-001-core.md").replace("core\n", "core, edited\n");
    let resolved = "- **Q-001** (2026-11-01, resolved 2026-11-03) — ?\n- **Q-002** (2026-11-01, resolved 2026-11-02) — ?\n- **Q-003** (2026-11-01, resolved 2026-11-03) — ?\n";
    let cases: Vec<Case> = vec![
        (
            "a contract",
            vec![("specs/lib/contracts/C-001-api.md", contract.as_str())],
            "lib [code changes] U-001=NeedsCode(C-001 changed) U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | \
             app [code changes] U-001=NeedsCode(lib:C-001 changed)",
        ),
        (
            "sdd.md outside the global region",
            vec![("specs/lib/sdd.md", outside.as_str())],
            "lib [clean] U-001=Clean() U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | app [clean] U-001=Clean()",
        ),
        (
            "the global region",
            vec![("specs/lib/sdd.md", inside.as_str())],
            "lib [code changes] U-001=NeedsCode(sdd.md changed) U-002=Blocked(new) U-003=NeedsCode(sdd.md changed) \
             U-004=NeedsCode(sdd.md changed) | app [depends on lib] U-001=Clean()",
        ),
        (
            "a unit",
            vec![("specs/lib/units/U-001-core.md", unit_edit.as_str())],
            "lib [code changes] U-001=NeedsCode(unit changed) U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | \
             app [depends on lib] U-001=Clean()",
        ),
        (
            "a pre-written test",
            vec![("lib/tests/test_core.py", "test, edited")],
            "lib [code changes] U-001=NeedsCode(lib/tests/test_core.py changed) U-002=Blocked(new) U-003=Blocked() \
             U-004=Blocked() | app [depends on lib] U-001=Clean()",
        ),
        (
            "code by hand",
            vec![("lib/core.py", "core, edited")],
            "lib [code changes] U-001=Dirty() U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | \
             app [depends on lib] U-001=Clean()",
        ),
        (
            "an input of app",
            vec![("README.md", "readme, edited")],
            "lib [clean] U-001=Clean() U-002=Blocked(new) U-003=Blocked() U-004=Blocked() | \
             app [inputs changed] U-001=Clean()",
        ),
        (
            "every question resolved",
            vec![("specs/lib/decisions.md", resolved)],
            "lib [code changes] U-001=Clean() U-002=NeedsCode(new) U-003=NeedsCode(Q-002 resolved) U-004=NeedsCode(Q-003 resolved) | \
             app [depends on lib] U-001=Clean()",
        ),
    ];
    for (name, edits, want) in cases {
        assert_eq!(line(&after(&edits)), want, "{name}");
    }
}

#[test]
fn priority_is_the_longest_test_time_a_unit_holds_up() {
    let contract = format!("{}more\n", text("specs/lib/contracts/C-001-api.md"));
    let p = after(&[("specs/lib/contracts/C-001-api.md", contract.as_str())]);
    let lib = p.sdd("lib").unwrap();
    let app = p.sdd("app").unwrap();
    // lib's units hold up lib (100 s) and app (50 s); app's hold up app only
    assert_eq!(lib.unit("U-001").unwrap().priority, 100);
    assert_eq!(app.unit("U-001").unwrap().priority, 50);
    assert_eq!(p.dispatch_order(), vec![("lib", "U-001"), ("app", "U-001")]);
    assert_eq!(app.test, Some(TestReason::CodeChanges));
    assert_eq!(lib.unit("U-001").unwrap().status(), UnitStatus::NeedsCode);

    // with app's pass the longer, both SDDs' units rank by it: ties go
    // upstream first
    let mut st =
        State::parse(&String::from_utf8(published()["specs/app/state.json"].clone()).unwrap())
            .unwrap();
    st.test.as_mut().unwrap().seconds = 500;
    let json = st.to_json();
    let p = after(&[
        ("specs/lib/contracts/C-001-api.md", contract.as_str()),
        ("specs/app/state.json", json.as_str()),
    ]);
    assert_eq!(p.sdd("lib").unwrap().unit("U-001").unwrap().priority, 500);
    assert_eq!(p.sdd("app").unwrap().unit("U-001").unwrap().priority, 500);
    assert_eq!(p.dispatch_order(), vec![("lib", "U-001"), ("app", "U-001")]);
}
