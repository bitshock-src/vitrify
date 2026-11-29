//! Speed: discovery plus every reading set, trace, code hash, test key and
//! state of a 22-SDD, 626-unit repository with recorded state, well under a
//! second in an optimized build.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, GlobalRegions};
use vitrify_core::plan;
use vitrify_core::state::{State, TestRecord};

const SDDS: usize = 22;
const UNITS: usize = 626;
const CONTRACTS: usize = 1179;
const OTHER_FILES: usize = 8000;

fn filler(n: usize, seed: usize) -> String {
    let line = format!(
        "- line {seed}: every decision is exact, cited and closed; nothing is left to the implementer.\n"
    );
    line.repeat(n)
}

fn synthetic() -> BTreeMap<String, Vec<u8>> {
    let mut fs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut put = |p: String, t: String| {
        fs.insert(p, t.into_bytes());
    };
    let slug = |i: usize| format!("sdd-{i:02}");
    for i in 0..SDDS {
        let deps: Vec<String> = (0..i)
            .filter(|j| (i + j) % 4 == 0)
            .map(slug)
            .take(3)
            .collect();
        put(
            format!("specs/{}/sdd.md", slug(i)),
            format!(
                "---\nsdd: {s}\ntitle: {s}\nschema_version: 3.0\nstatus: Active\ntdd: ../../docs/tdd.md\nscope_roots: [src/{s}/, tests/{s}/]\ndepends_on: [{d}]\n{inputs}tests: [tests/{s}/]\ncommands:\n  bootstrap: uv sync --frozen\n  build: none\n  lint: uv run ruff check src/{s}\n  test: uv run pytest -q tests/{s}\n---\n## Overview\n{o}## Ground Rules\n{g}## Technology Decisions\n{t}",
                s = slug(i),
                d = deps.join(", "),
                inputs = if i % 2 == 0 {
                    "inputs: [pyproject.toml, uv.lock]\n"
                } else {
                    ""
                },
                o = filler(10, i),
                g = filler(30, i),
                t = filler(20, i)
            ),
        );
        let contracts = CONTRACTS / SDDS + usize::from(i < CONTRACTS % SDDS);
        for c in 1..=contracts {
            put(
                format!("specs/{}/contracts/C-{c:03}-c.md", slug(i)),
                format!(
                    "# C-{c:03} — Contract\n\n- Producer: U-001\n\n## Surface\n{}## Semantics\n{}",
                    filler(8, c),
                    filler(8, c)
                ),
            );
        }
        put(
            format!("specs/{}/decisions.md", slug(i)),
            "- **D-001** (2026-11-01) — x.\n".into(),
        );
        let units = UNITS / SDDS + usize::from(i < UNITS % SDDS);
        for u in 1..=units {
            let other = (i + 1) % SDDS;
            put(
                format!("specs/{}/units/U-{u:03}-u.md", slug(i)),
                format!(
                    "---\nunit: U-{u:03}\ntitle: U\nowns:\n  - src/{s}/m{u}/\n  - tests/{s}/test_gen_{u}.py\nconsumes: [C-{a:03}, C-{b:03}, {o}:C-001]\n---\n## Requirements\n- **U-{u:03}.R1** — x\n- **U-{u:03}.R2** — y\n## Implementation\n{f}## Verification\n| Covers | Command |\n| --- | --- |\n| all | `uv run pytest tests/{s}/test_pre_{u}.py` |\n",
                    s = slug(i),
                    a = 1 + u % 50,
                    b = 1 + (u * 7 + 3) % 50,
                    o = slug(other),
                    f = filler(25, u)
                ),
            );
            for k in 0..4 {
                put(
                    format!("src/{}/m{u}/f{k}.py", slug(i)),
                    format!("code {i} {u} {k}\n"),
                );
            }
            put(
                format!("tests/{}/test_gen_{u}.py", slug(i)),
                format!("gen {u}\n"),
            );
            put(
                format!("tests/{}/test_pre_{u}.py", slug(i)),
                format!("pre {u}\n"),
            );
        }
    }
    for n in 0..OTHER_FILES {
        put(
            format!("vendor/pkg{}/file{n}.txt", n % 97),
            format!("other {n}\n"),
        );
    }
    put("pyproject.toml".into(), "[project]\n".into());
    put("uv.lock".into(), "lock\n".into());
    put(
        "docs/tdd.md".into(),
        "---\ntdd: x\ntitle: x\nstatus: Approved\n---\n".into(),
    );
    fs
}

/// Discovery, the recorded regions, the graph, every reading set and the
/// plan (every trace, code hash, test key and state).
/// `kept` holds objects the repository has beside the tree's.
fn everything(fs: &BTreeMap<String, Vec<u8>>, kept: &[Vec<u8>]) -> (Duration, plan::Plan) {
    let ids: BTreeMap<String, String> = fs
        .iter()
        .map(|(p, b)| (p.clone(), common::blob_id(b)))
        .collect();
    let (tree, mut loader) = common::tree_of(fs, &ids);
    for b in kept {
        loader.insert(common::blob_id(b), b.clone());
    }
    let start = Instant::now();
    let repo = vitrify_core::spec::discover(tree, &mut loader).unwrap();
    let regions = GlobalRegions::load(&repo, &mut loader).unwrap();
    let graph = Graph::from_repo(&repo);
    let mut bytes = 0;
    for sdd in &repo.sdds {
        for u in &sdd.units {
            bytes += hash::reading_set(&repo, sdd, u, 65536).bytes;
        }
    }
    let p = plan::plan(&repo, &graph, &regions);
    let took = start.elapsed();
    assert!(bytes > 0);
    assert_eq!(
        repo.sdds.iter().map(|s| s.units.len()).sum::<usize>(),
        UNITS
    );
    assert!(
        repo.sdds.iter().all(|s| s.diagnostics.is_empty()),
        "{:?}",
        repo.sdds[0].diagnostics
    );
    (took, p)
}

#[test]
fn a_large_repository_plans_well_under_a_second() {
    let mut fs = synthetic();
    let (_, first) = everything(&fs, &[]);
    // record every trace, code hash and test key, as after a passing run
    for s in &first.sdds {
        let mut st = State::default();
        for u in &s.units {
            st.set_trace(&u.id, u.trace.clone());
            st.set_code(&u.id, u.code.clone());
        }
        st.set_test(TestRecord {
            key: s.test_key.clone(),
            run: "run-1".into(),
            seconds: 60,
        });
        fs.insert(
            format!("specs/{}/state.json", s.slug),
            st.to_json().into_bytes(),
        );
    }
    // and edit one global region, so recorded sdd.md blobs are loaded
    let path = "specs/sdd-03/sdd.md";
    let old = fs[path].clone();
    let edited = String::from_utf8(old.clone())
        .unwrap()
        .replace("## Overview\n", "## Overview\nedited\n");
    fs.insert(path.into(), edited.into_bytes());

    let (took, p) = everything(&fs, &[old]);
    let clean = p.sdds.iter().filter(|s| s.test.is_none()).count();
    let sessions = p.dispatch_order().len();
    assert_eq!(
        sessions, 0,
        "an edit outside the global region regenerates nothing"
    );
    assert!(clean > 0);
    let limit = if cfg!(debug_assertions) {
        Duration::from_secs(3)
    } else {
        Duration::from_millis(500)
    };
    assert!(took < limit, "took {took:?}");
    eprintln!("22 SDDs, 626 units, {} files: {took:?}", fs.len());
}
