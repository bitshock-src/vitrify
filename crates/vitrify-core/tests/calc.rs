//! Golden tests over the calc fixture: the parse, reading sets, traces, code
//! hashes (with the reference solution's blob ids), the test key, the
//! `state.json` bytes, and the plan before and after a run.

mod common;

use std::collections::BTreeMap;

use common::{calc_dir, git_blob_ids, read_dirs, show, tree_of};
use serde_json::json;
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, DefaultInputs, GlobalRegions};
use vitrify_core::plan;
use vitrify_core::spec::{self, Repo};
use vitrify_core::state::{State, TestRecord};
use vitrify_core::tree::MemoryLoader;

const BUDGET: usize = 65536;

/// The calc repository, bare or with the reference solution copied in.
fn calc(with_reference: bool) -> (Repo, MemoryLoader) {
    let mut dirs = vec![calc_dir().join("repo")];
    if with_reference {
        dirs.push(calc_dir().join("reference"));
    }
    let files = read_dirs(&dirs);
    let ids = git_blob_ids(&files);
    let (tree, mut loader) = tree_of(&files, &ids);
    let repo = spec::discover(tree, &mut loader).unwrap();
    assert_eq!(loader.batches, 2, "discovery reads in two batches");
    (repo, loader)
}

fn pretty(v: &impl serde::Serialize) -> String {
    serde_json::to_string_pretty(v).unwrap()
}

#[test]
fn parse() {
    let (repo, _) = calc(false);
    assert!(repo.diagnostics.is_empty(), "{:?}", repo.diagnostics);
    let sdd = repo.sdd("calc").unwrap();
    assert!(sdd.diagnostics.is_empty(), "{:?}", sdd.diagnostics);
    insta::assert_snapshot!(
        "parse",
        pretty(&json!({ "sdds": repo.sdds, "tdds": repo.tdds }))
    );
    insta::assert_snapshot!("global_region", sdd.global_region);
}

#[test]
fn reading_sets() {
    let (repo, _) = calc(false);
    let sdd = repo.sdd("calc").unwrap();
    let sets: BTreeMap<&str, _> = sdd
        .units
        .iter()
        .map(|u| (u.id.as_str(), hash::reading_set(&repo, sdd, u, BUDGET)))
        .collect();
    for set in sets.values() {
        assert_eq!(set.render().len(), set.bytes);
        assert!(!set.over_budget());
    }
    insta::assert_snapshot!("reading_sets", pretty(&sets));
    insta::assert_snapshot!("reading_set_U-001", sets["U-001"].render());
}

#[test]
fn traces() {
    let (repo, _) = calc(false);
    let sdd = repo.sdd("calc").unwrap();
    let traces: BTreeMap<&str, _> = sdd
        .units
        .iter()
        .map(|u| (u.id.as_str(), hash::trace(&repo, sdd, u)))
        .collect();
    // each row names its unit's pre-written acceptance module
    for (id, test) in [
        ("U-001", "tests/test_errors.py"),
        ("U-002", "tests/test_tokenizer.py"),
        ("U-003", "tests/test_evaluator.py"),
        ("U-004", "tests/test_cli.py"),
    ] {
        assert!(traces[id].contains_key(test), "{id} names {test}");
    }
    insta::assert_snapshot!("traces", pretty(&traces));
}

#[test]
fn code_hashes() {
    let (bare, _) = calc(false);
    let (full, _) = calc(true);
    let mut out = BTreeMap::new();
    for u in &full.sdd("calc").unwrap().units {
        let input = hash::code_hash_input(&full.tree, u);
        out.insert(
            u.id.clone(),
            json!({ "input": show(&input), "code": hash::code_hash(&full.tree, u) }),
        );
    }
    for u in &bare.sdd("calc").unwrap().units {
        assert_eq!(
            hash::code_hash(&bare.tree, u),
            "e3b0c44298fc",
            "{} owns nothing yet",
            u.id
        );
    }
    insta::assert_snapshot!("code_hashes", pretty(&out));
}

#[test]
fn test_key() {
    let mut out = String::new();
    for with_reference in [false, true] {
        let (repo, _) = calc(with_reference);
        let graph = Graph::from_repo(&repo);
        let defaults = DefaultInputs::new(&repo);
        let sdd = repo.sdd("calc").unwrap();
        let input = hash::test_key_input(&repo, &graph, sdd, &defaults);
        out.push_str(&format!(
            "== {} — key {}\n{}",
            if with_reference {
                "with the reference solution"
            } else {
                "bare"
            },
            hash::test_key(&repo, &graph, sdd, &defaults),
            show(&input)
        ));
    }
    insta::assert_snapshot!("test_key", out);
}

/// The `state.json` a run would publish for calc built from the reference.
fn published(repo: &Repo) -> State {
    let graph = Graph::from_repo(repo);
    let sdd = repo.sdd("calc").unwrap();
    let mut st = State::default();
    for u in &sdd.units {
        st.set_trace(&u.id, hash::trace(repo, sdd, u));
        st.set_code(&u.id, hash::code_hash(&repo.tree, u));
    }
    st.set_test(TestRecord {
        key: hash::test_key(repo, &graph, sdd, &DefaultInputs::new(repo)),
        run: "run-20261127T101500Z-p4242".into(),
        seconds: 3,
    });
    st
}

#[test]
fn state_json() {
    let (full, _) = calc(true);
    let st = published(&full);
    let text = st.to_json();
    assert_eq!(State::parse(&text).unwrap(), st);
    insta::assert_snapshot!("state_json", text);
}

/// The plan of calc with `state.json` and the file edits given.
fn plan_with(state: Option<&State>, edits: &[(&str, &str)]) -> (plan::Plan, MemoryLoader) {
    let mut files = read_dirs(&[calc_dir().join("repo"), calc_dir().join("reference")]);
    if let Some(st) = state {
        files.insert("specs/calc/state.json".into(), st.to_json().into_bytes());
    }
    for (path, text) in edits {
        files.insert(path.to_string(), text.as_bytes().to_vec());
    }
    let ids = git_blob_ids(&files);
    let (tree, mut loader) = tree_of(&files, &ids);
    // the objects of the unedited fixture stay in the repository
    let base = read_dirs(&[calc_dir().join("repo")]);
    for (p, oid) in git_blob_ids(&base) {
        loader.insert(oid, base[&p].clone());
    }
    let repo = spec::discover(tree, &mut loader).unwrap();
    let regions = GlobalRegions::load(&repo, &mut loader).unwrap();
    (
        plan::plan(&repo, &Graph::from_repo(&repo), &regions),
        loader,
    )
}

fn summary(p: &plan::Plan) -> String {
    let mut s = String::new();
    for sdd in &p.sdds {
        let test = sdd
            .test
            .as_ref()
            .map_or("clean".to_string(), |r| format!("test: {r}"));
        s.push_str(&format!("{} {}\n", sdd.slug, test));
        for u in &sdd.units {
            let reasons: Vec<String> = u.needs_code.iter().map(|r| r.to_string()).collect();
            s.push_str(&format!(
                "  {} {:?} [{}] priority {}\n",
                u.id,
                u.status(),
                reasons.join(", "),
                u.priority
            ));
        }
    }
    s
}

/// A case: its name, the recorded state, the edits.
type Case<'a> = (&'a str, Option<&'a State>, Vec<(&'a str, String)>);

#[test]
fn plans() {
    let (full, _) = calc(true);
    let st = published(&full);
    let sdd_md = std::fs::read_to_string(calc_dir().join("repo/specs/calc/sdd.md")).unwrap();
    let c002 =
        std::fs::read_to_string(calc_dir().join("repo/specs/calc/contracts/C-002-token-stream.md"))
            .unwrap();
    let test_cli = std::fs::read_to_string(calc_dir().join("repo/tests/test_cli.py")).unwrap();
    let evaluator =
        std::fs::read_to_string(calc_dir().join("reference/calc/evaluator.py")).unwrap();
    let overview = sdd_md.replace("Build `calc`:", "Build the `calc` tool:");
    let ground = sdd_md.replace(
        "normative in their uppercase form",
        "normative in uppercase",
    );
    let cases: Vec<Case> = vec![
        ("no state.json", None, vec![]),
        ("after a run", Some(&st), vec![]),
        (
            "an edited contract",
            Some(&st),
            vec![(
                "specs/calc/contracts/C-002-token-stream.md",
                format!("{c002}\nOne more line.\n"),
            )],
        ),
        (
            "an edit outside the global region",
            Some(&st),
            vec![("specs/calc/sdd.md", overview)],
        ),
        (
            "an edit inside the global region",
            Some(&st),
            vec![("specs/calc/sdd.md", ground)],
        ),
        (
            "a pre-written test edited",
            Some(&st),
            vec![("tests/test_cli.py", format!("{test_cli}\n"))],
        ),
        (
            "code edited by hand",
            Some(&st),
            vec![("calc/evaluator.py", format!("{evaluator}\n"))],
        ),
    ];
    let mut out = String::new();
    for (name, state, edits) in cases {
        let edits: Vec<(&str, &str)> = edits.iter().map(|(p, t)| (*p, t.as_str())).collect();
        let (p, _) = plan_with(state, &edits);
        out.push_str(&format!("== {name}\n{}", summary(&p)));
    }
    insta::assert_snapshot!("plans", out);
    let (p, _) = plan_with(None, &[]);
    insta::assert_snapshot!("plan_json", pretty(&p));
}
