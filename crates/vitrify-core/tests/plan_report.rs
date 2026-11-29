//! The plan report on an in-memory repository with every kind of line:
//! units to generate, a unit blocked on a question, a cycle between two SDDs
//! (scenario 26) and an SDD downstream of it, a Draft SDD, notes for
//! reading-set headroom, a missing `inputs` and `run.workers`, the graph, a
//! unit the work branch supplies, and an uncommitted file. Text and JSON.

mod common;

use common::{files, repo_of};
use vitrify_core::graph::Graph;
use vitrify_core::hash::GlobalRegions;
use vitrify_core::plan::{self, Context, Report, SddBlock};
use vitrify_core::spec::Repo;

fn sdd_md(slug: &str, status: &str, extra: &str) -> String {
    format!(
        "---\nsdd: {slug}\ntitle: {slug}\nschema_version: 3.0\nstatus: {status}\ntdd: ../../docs/{slug}.md\nscope_roots: [{slug}/]\n{extra}commands:\n  bootstrap: none\n  build: none\n  lint: none\n  test: make test-{slug}\n---\n## Overview\no\n## Ground Rules\ng\n## Technology Decisions\nt\n"
    )
}

fn unit(id: &str, owns: &str, body: &str) -> String {
    format!(
        "---\nunit: {id}\ntitle: {id}\nowns: [{owns}]\nconsumes: []\n---\n## Requirements\n- **{id}.R1** — {body}\n## Implementation\n- x\n## Verification\n| Covers | Command |\n| --- | --- |\n| all | `true` |\n"
    )
}

fn repo() -> (Repo, vitrify_core::tree::MemoryLoader) {
    let long = "w".repeat(1600);
    let owned: Vec<(String, String)> = vec![
        (
            "specs/lib/sdd.md".into(),
            sdd_md("lib", "Active", "inputs: []\n"),
        ),
        (
            "specs/lib/units/U-001-core.md".into(),
            unit("U-001", "lib/core.py", "core"),
        ),
        (
            "specs/lib/units/U-002-open.md".into(),
            unit("U-002", "lib/open.py", "OPEN(Q-001) undecided"),
        ),
        (
            "specs/lib/units/U-003-big.md".into(),
            unit("U-003", "lib/big.py", &long),
        ),
        (
            "specs/lib/units/U-004-carried.md".into(),
            unit("U-004", "lib/carried.py", "carried"),
        ),
        (
            "specs/lib/decisions.md".into(),
            "- **Q-001** (2026-11-01, open) — ?\n".into(),
        ),
        (
            "specs/app/sdd.md".into(),
            sdd_md("app", "Active", "depends_on: [lib]\n"),
        ),
        (
            "specs/app/units/U-001-main.md".into(),
            unit("U-001", "app/main.py", "main"),
        ),
        (
            "specs/a/sdd.md".into(),
            sdd_md("a", "Active", "inputs: []\ndepends_on: [b]\n"),
        ),
        (
            "specs/b/sdd.md".into(),
            sdd_md("b", "Active", "inputs: []\ndepends_on: [a]\n"),
        ),
        (
            "specs/c/sdd.md".into(),
            sdd_md("c", "Active", "inputs: []\ndepends_on: [a]\n"),
        ),
        (
            "specs/later/sdd.md".into(),
            sdd_md("later", "Draft", "inputs: []\n"),
        ),
        (
            "specs/later/units/U-001-x.md".into(),
            unit("U-001", "later/x.py", "x"),
        ),
    ];
    let mut fs = files(&[("README.md", "readme")]);
    for (p, t) in owned {
        fs.insert(p, t.into_bytes());
    }
    repo_of(&fs)
}

fn report(ctx: Context) -> Report {
    let (repo, mut loader) = repo();
    let graph = Graph::from_repo(&repo);
    let regions = GlobalRegions::load(&repo, &mut loader).unwrap();
    let p = plan::plan(&repo, &graph, &regions);
    let blocked = plan::lint_blocked(&repo, &graph);
    Report::build(&repo, &graph, &p, Context { blocked, ..ctx })
}

fn context() -> Context {
    Context {
        harness: Some("claude".into()),
        workers: 1,
        budget: 2048,
        blocked: Vec::new(),
        supplied: vec![("lib".into(), "U-004".into())],
        uncommitted: vec!["specs/lib/units/U-001-core.md".into()],
    }
}

#[test]
fn a_cycle_blocks_every_sdd_on_it_and_downstream() {
    let (repo, _) = repo();
    let graph = Graph::from_repo(&repo);
    assert_eq!(
        plan::lint_blocked(&repo, &graph),
        [
            SddBlock {
                sdd: "a".into(),
                cause: "cycle a → b → a".into()
            },
            SddBlock {
                sdd: "b".into(),
                cause: "cycle a → b → a".into()
            },
        ]
    );
}

#[test]
fn every_kind_of_line_renders() {
    let r = report(context());
    insta::assert_snapshot!("report_text", r.render());
    insta::assert_snapshot!("report_json", r.to_json());
    assert!(!r.is_complete());
}

#[test]
fn without_a_harness_the_headline_names_vitrify_probe() {
    let r = report(Context {
        harness: None,
        workers: 20,
        budget: 65536,
        ..Context::default()
    });
    let text = r.render();
    assert_eq!(
        text.lines().next().unwrap(),
        "6 SDDs · generate 4 units · test 2 SDDs · 4 blocked · harness none → vitrify probe"
    );
    assert!(!text.contains("reading set"), "{text}");
    assert!(!text.contains("run.workers"), "{text}");
}

#[test]
fn a_bundle_file_that_cannot_be_read_keeps_the_plan_from_being_made() {
    let (repo, _) = repo();
    assert!(plan::unreadable(&repo).is_empty());
    let mut fs = files(&[
        ("specs/x/sdd.md", &sdd_md("x", "Active", "")),
        ("specs/x/units/U-001-a.md", "no front matter\n"),
        ("specs/x/state.json", "{"),
        ("specs/y/sdd.md", "---\nsdd: y\nschema_version: 2.2\n---\n"),
    ]);
    fs.insert("README.md".into(), b"r".to_vec());
    let (repo, _) = repo_of(&fs);
    let found: Vec<String> = plan::unreadable(&repo)
        .into_iter()
        .map(|u| format!("{}: {} → {}", u.file.path, u.file.message, u.fix))
        .collect();
    insta::assert_snapshot!("unreadable", found.join("\n"));
}
