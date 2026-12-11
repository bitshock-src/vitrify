//! Discovery and test-key inputs on small in-memory repositories.

mod common;

use common::{files, repo_of};
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, DefaultInputs};
use vitrify_core::spec::{SddStatus, TddStatus};

fn sdd_md(slug: &str, extra: &str) -> String {
    format!(
        "---\nsdd: {slug}\ntitle: {slug}\nschema_version: 4.0\nstatus: Active\ntdd: ../../docs/{slug}.md\n{extra}commands:\n  bootstrap: none\n  build: none\n  lint: none\n  test: make test-{slug}\n---\n## Overview\no\n## Ground Rules\ng\n## Technology Decisions\nt\n"
    )
}

#[test]
fn discovery_records_problems_per_file_and_keeps_going() {
    let lib = sdd_md("lib", "scope_roots: [lib/]\n");
    let fs = files(&[
        ("specs/lib/sdd.md", lib.as_str()),
        (
            "specs/lib/units/U-001-core.md",
            "---\nunit: U-001\ntitle: Core\nowns: [lib/core.py]\n---\n## Requirements\n- **U-001.R1** — x\n",
        ),
        ("specs/lib/units/notes.md", "anything"),
        ("specs/lib/units/U-002-broken.md", "no front matter"),
        (
            "specs/lib/contracts/C-001-api.md",
            "# C-001 — API\n- Producer: U-001\n## Surface\n## Semantics\n",
        ),
        ("specs/lib/state.json", "{\"format\": 2}"),
        (
            "docs/lib.md",
            "---\ntdd: lib\ntitle: Lib\nstatus: In Review\n---\n",
        ),
        (
            "specs/old/sdd.md",
            "---\nsdd: old\nschema_version: 2.2\nversion: 1.0.0\n---\n",
        ),
        (
            "specs/zdup/sdd.md",
            "---\nsdd: lib\nschema_version: 4.0\n---\n",
        ),
        ("notes/sdd.md", "# just a file named sdd.md\n"),
        ("other/sdd.md", "---\ntitle: no sdd key\n---\n"),
    ]);
    let (repo, loader) = repo_of(&fs);
    assert_eq!(loader.batches, 2);
    assert_eq!(repo.slugs(), vec!["lib", "old"]);
    assert_eq!(
        repo.sdds.len(),
        3,
        "the duplicate slug is kept and reported"
    );
    assert_eq!(repo.diagnostics.len(), 1);
    assert!(
        repo.diagnostics[0]
            .message
            .contains("slug `lib` is also the slug of specs/lib/sdd.md")
    );

    let lib = repo.sdd("lib").unwrap();
    assert_eq!(lib.dir, "specs/lib");
    assert_eq!(lib.status, Some(SddStatus::Active));
    assert_eq!(lib.units.len(), 1);
    assert_eq!(lib.contracts.len(), 1);
    assert!(lib.state.is_none() && lib.state_file.is_some());
    let msgs: Vec<String> = lib
        .diagnostics
        .iter()
        .map(|d| format!("{} {:?} {}", d.path, d.line, d.message))
        .collect();
    assert_eq!(
        msgs,
        vec![
            "specs/lib/units/U-002-broken.md Some(1) the unit has no front matter between `---` lines",
            "specs/lib/units/notes.md None a unit file is named `U-###-<name>.md`",
            "specs/lib/state.json None `state.json` is format 2; this vitrify reads format 4",
        ]
    );
    assert_eq!(
        repo.tdd(lib).and_then(|t| t.status),
        Some(TddStatus::InReview)
    );

    let old = repo.sdd("old").unwrap();
    assert!(!old.is_supported());
    assert_eq!(old.diagnostics.len(), 1);
    assert_eq!(
        old.diagnostics[0].message,
        "schema_version `2.2` is not 4.0"
    );
    assert_eq!(old.diagnostics[0].line, Some(3));
}

#[test]
fn missing_keys_and_bad_values_are_reported() {
    let text = "---\nsdd: Bad_Slug\nschema_version: 4.0\nstatus: Built\ntdd: ../../../x.md\nscope_roots: [/abs]\ncommands:\n  test: x\n  deploy: y\nshared_inputs: [a]\n---\n## Ground Rules\n";
    let (repo, _) = repo_of(&files(&[("specs/x/sdd.md", text)]));
    let s = &repo.sdds[0];
    let msgs: Vec<&str> = s.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(
        msgs,
        vec![
            "slug `Bad_Slug` is not `[a-z0-9-]+`",
            "unknown key `shared_inputs`",
            "missing key `title`",
            "status `Built` is not Draft or Active",
            "tdd `../../../x.md` leaves the repository",
            "`scope_roots`: glob `/abs` starts with `/`: write it relative to the repository root",
            "unknown command `deploy`",
            "missing region `## Overview`",
            "missing region `## Technology Decisions`",
        ]
    );
    assert_eq!(s.commands.test.as_deref(), Some("x"));
    assert_eq!(s.commands.bootstrap, None);
    assert_eq!(s.global_region, "## Ground Rules\n");
}

#[test]
fn test_key_inputs_follow_the_recipe() {
    let lib = sdd_md(
        "lib",
        "scope_roots: [lib/, lib.toml]\ntests: [lib/tests/]\n",
    );
    let app = sdd_md("app", "scope_roots: [app/]\ndepends_on: [lib]\n");
    let pinned = sdd_md(
        "pinned",
        "scope_roots: [pinned/]\ninputs: [shared/*.toml, missing.lock]\n",
    );
    let fs = files(&[
        ("specs/lib/sdd.md", lib.as_str()),
        ("specs/lib/state.json", "{\"format\": 4}"),
        ("specs/app/sdd.md", app.as_str()),
        ("specs/pinned/sdd.md", pinned.as_str()),
        ("lib/core.py", "core"),
        ("lib/tests/test_core.py", "test"),
        ("app/main.py", "main"),
        ("pinned/p.py", "p"),
        ("shared/a.toml", "a"),
        ("shared/sub/b.toml", "b"),
        ("README.md", "readme"),
        ("docs/app.md", "tdd"),
    ]);
    let (repo, _) = repo_of(&fs);
    let graph = Graph::from_repo(&repo);
    let defaults = DefaultInputs::new(&repo);
    let inputs = |slug: &str| -> Vec<String> {
        hash::test_inputs(&repo, &graph, repo.sdd(slug).unwrap(), &defaults)
            .into_iter()
            .map(|(p, o)| if o.is_some() { p } else { format!("{p} -") })
            .collect()
    };
    // app: its own roots, lib's roots without lib's tests, and by default every
    // path outside every scope root and SDD directory
    assert_eq!(
        inputs("app"),
        vec![
            "README.md",
            "app/main.py",
            "docs/app.md",
            "lib.toml -",
            "lib/core.py",
            "shared/a.toml",
            "shared/sub/b.toml"
        ]
    );
    assert_eq!(
        inputs("pinned"),
        vec!["missing.lock -", "pinned/p.py", "shared/a.toml"]
    );
    assert!(inputs("lib").contains(&"lib/tests/test_core.py".to_string()));
    let key = String::from_utf8(hash::test_key_input(
        &repo,
        &graph,
        repo.sdd("app").unwrap(),
        &defaults,
    ))
    .unwrap();
    let commands: Vec<&str> = key.lines().filter(|l| l.starts_with("command")).collect();
    assert_eq!(commands.len(), 8);
    assert!(commands[0].starts_with("command\0app\0bootstrap"));
    assert!(commands[4].starts_with("command\0lib\0bootstrap"));
}
