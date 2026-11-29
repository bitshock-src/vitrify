//! The trio fixture as the spec model reads it, and attribution over the
//! failure output its planted defects give.

mod common;

use std::path::{Path, PathBuf};

use common::{git_blob_ids, read_dirs, tree_of};
use vitrify_core::graph::Graph;
use vitrify_core::hash;
use vitrify_core::spec::{self, Repo};
use vitrify_core::tree::MemoryLoader;

fn trio_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/trio")
}

fn trio(with_reference: bool) -> (Repo, MemoryLoader) {
    let mut dirs = vec![trio_dir().join("repo")];
    if with_reference {
        dirs.push(trio_dir().join("reference"));
    }
    let files = read_dirs(&dirs);
    let ids = git_blob_ids(&files);
    let (tree, mut loader) = tree_of(&files, &ids);
    (spec::discover(tree, &mut loader).unwrap(), loader)
}

#[test]
fn trio_parses_clean_with_three_sdds_b_on_a() {
    for with_reference in [false, true] {
        let (repo, _) = trio(with_reference);
        assert!(repo.diagnostics.is_empty(), "{:?}", repo.diagnostics);
        assert_eq!(repo.slugs(), ["a", "b", "pkg"]);
        for sdd in &repo.sdds {
            assert!(
                sdd.diagnostics.is_empty(),
                "{}: {:?}",
                sdd.slug,
                sdd.diagnostics
            );
            assert!(sdd.is_supported());
            assert!(repo.tdd(sdd).is_some(), "{} names its TDD", sdd.slug);
            for unit in &sdd.units {
                assert!(
                    unit.uncovered().is_empty(),
                    "{}:{} covered",
                    sdd.slug,
                    unit.id
                );
                assert!(!unit.rows.is_empty());
            }
        }
        assert_eq!(repo.sdd("b").unwrap().depends_on, ["a"]);
        let graph = Graph::from_repo(&repo);
        assert!(graph.cycles().is_empty());
    }
}

#[test]
fn trio_mixes_the_two_test_postures() {
    let (repo, _) = trio(true);
    let a = repo.sdd("a").unwrap();
    let b = repo.sdd("b").unwrap();
    let pkg = repo.sdd("pkg").unwrap();
    // a: every test generated; b: one of each; pkg: every test pre-written
    assert!(a.prewritten_tests.is_empty(), "{:?}", a.prewritten_tests);
    assert_eq!(b.prewritten_tests, ["tests/b/test_cli.py"]);
    assert_eq!(
        pkg.prewritten_tests,
        [
            "pkg/tests/__init__.py",
            "pkg/tests/_need.py",
            "pkg/tests/test_count.py",
            "pkg/tests/test_render.py"
        ]
    );
    let generated = |slug: &str, unit: &str, path: &str| {
        let u = repo.sdd(slug).unwrap().unit(unit).unwrap();
        assert!(
            u.owns.iter().any(|g| g.matches(path)),
            "{slug}:{unit} owns {path}"
        );
    };
    generated("a", "U-001", "tests/a/test_words.py");
    generated("a", "U-002", "tests/a/test_slug.py");
    generated("b", "U-001", "tests/b/test_summary.py");
    // the rows that name pre-written tests, by repository path or by its tail
    assert_eq!(
        hash::named_tests(b, b.unit("U-002").unwrap()),
        ["tests/b/test_cli.py"]
    );
    assert!(hash::named_tests(b, b.unit("U-001").unwrap()).is_empty());
    assert_eq!(
        hash::named_tests(pkg, pkg.unit("U-001").unwrap()),
        ["pkg/tests/test_count.py"]
    );
    assert_eq!(
        hash::named_tests(pkg, pkg.unit("U-002").unwrap()),
        ["pkg/tests/test_render.py"]
    );
}

#[test]
fn every_trio_defect_replaces_an_owned_reference_file() {
    let (repo, _) = trio(true);
    let defects = trio_dir().join("defects");
    for kind in ["named", "anon", "row"] {
        let files = read_dirs(&[defects.join(kind)]);
        assert_eq!(files.len(), 6, "{kind}: one per unit");
        for path in files.keys() {
            assert!(
                trio_dir().join("reference").join(path).is_file(),
                "{kind}/{path}"
            );
            let owners: Vec<_> = repo
                .sdds
                .iter()
                .flat_map(|s| s.units.iter())
                .filter(|u| u.owns.iter().any(|g| g.matches(path)))
                .collect();
            assert_eq!(owners.len(), 1, "{kind}/{path} has one owner");
        }
    }
}

#[test]
fn every_calc_defect_replaces_an_owned_reference_file() {
    let calc = common::calc_dir();
    let files = read_dirs(&[calc.join("repo"), calc.join("reference")]);
    let ids = git_blob_ids(&files);
    let (tree, mut loader) = tree_of(&files, &ids);
    let repo = spec::discover(tree, &mut loader).unwrap();
    let units = &repo.sdd("calc").unwrap().units;
    // U-004's only check runs it in a subprocess and reports with a
    // traceback naming its test, so it has no anonymous defect
    for (kind, count) in [("named", 4), ("anon", 3), ("row", 4)] {
        let files = read_dirs(&[calc.join("defects").join(kind)]);
        assert_eq!(files.len(), count, "{kind}");
        for path in files.keys() {
            assert!(calc.join("reference").join(path).is_file(), "{kind}/{path}");
            let owners = units
                .iter()
                .filter(|u| u.owns.iter().any(|g| g.matches(path)));
            assert_eq!(owners.count(), 1, "{kind}/{path} has one owner");
        }
    }
}
