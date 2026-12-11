//! Attribution rules, over the trio fixture and the output its planted
//! defects really print.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::{git_blob_ids, read_dirs, tree_of};
use vitrify_core::attribute::{Attributed, Failed, Placed, UnitKey, attribute, relative};
use vitrify_core::spec::{self, Repo};

const CO: &str = "/tmp/wt/test-pkg";

fn trio(with_reference: bool) -> Repo {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/trio");
    let mut dirs = vec![root.join("repo")];
    if with_reference {
        dirs.push(root.join("reference"));
    }
    let files = read_dirs(&dirs);
    let ids = git_blob_ids(&files);
    let (tree, mut loader) = tree_of(&files, &ids);
    spec::discover(tree, &mut loader).unwrap()
}

fn u(sdd: &str, unit: &str) -> UnitKey {
    (sdd.to_string(), unit.to_string())
}

fn command(step: usize, output: &str) -> Failed<'_> {
    Failed {
        step,
        row_units: None,
        output,
    }
}

/// The SDD and its upstream SDDs, as the run passes them: b reads a.
fn scope(sdd: &str) -> Vec<&str> {
    match sdd {
        "b" => vec!["a", "b"],
        s => vec![s],
    }
}

fn place(repo: &Repo, sdd: &str, failed: &[Failed<'_>], changed: &[UnitKey]) -> Attributed {
    place_in(repo, sdd, &scope(sdd), failed, changed)
}

fn place_in(
    repo: &Repo,
    sdd: &str,
    scope: &[&str],
    failed: &[Failed<'_>],
    changed: &[UnitKey],
) -> Attributed {
    let changed: BTreeSet<UnitKey> = changed.iter().cloned().collect();
    attribute(
        repo,
        sdd,
        scope,
        failed,
        &[CO, "/private/tmp/wt/test-pkg"],
        &changed,
    )
}

fn one(units: &[UnitKey], step: usize) -> Attributed {
    Attributed {
        placed: vec![Placed {
            step,
            units: units.to_vec(),
            across: units.len() > 1,
        }],
        unplaced: vec![],
    }
}

#[test]
fn a_failing_row_goes_to_the_units_that_list_it() {
    let repo = trio(true);
    let units = vec!["U-002".to_string()];
    let row = Failed {
        step: 3,
        row_units: Some(&units),
        output: "AssertionError: strict mode: not built: b.__main__.main",
    };
    assert_eq!(place(&repo, "b", &[row], &[]), one(&[u("b", "U-002")], 3));
    // a row no unit lists is placed on no one
    let none = Failed {
        step: 4,
        row_units: Some(&[]),
        output: "",
    };
    assert_eq!(place(&repo, "b", &[none], &[]).unplaced, [4]);
}

#[test]
fn a_command_goes_to_the_owner_of_the_repository_path_its_output_names() {
    let repo = trio(true);
    let build = "*** Error compiling 'a/words.py'...\n  File \"a/words.py\", line 4\n\
                 SyntaxError: '(' was never closed";
    assert_eq!(
        place(&repo, "a", &[command(0, build)], &[]),
        one(&[u("a", "U-001")], 0)
    );
}

#[test]
fn a_tail_of_a_path_after_a_slash_names_it() {
    // Lint runs from pkg/, so its output names pkg/tally/count.py
    // as tally/count.py
    let repo = trio(true);
    let lint = "*** Error compiling 'tally/count.py'...\n  File \"tally/count.py\", line 15\n\
                SyntaxError: '(' was never closed";
    assert_eq!(
        place(&repo, "pkg", &[command(0, lint)], &[]),
        one(&[u("pkg", "U-001")], 0)
    );
    // a pre-written test named by its tail with a `::` suffix goes to the
    // units whose rows name it
    let test = "FAILED tests/test_render.py::TestRender::test_singular - AssertionError";
    assert_eq!(
        place(&repo, "pkg", &[command(1, test)], &[]),
        one(&[u("pkg", "U-002")], 1)
    );
}

#[test]
fn an_absolute_path_inside_the_test_checkout_names_its_repository_path() {
    let repo = trio(true);
    // as macOS resolves a checkout under /tmp: the longer prefix is cut whole
    let test = "  File \"/private/tmp/wt/test-pkg/pkg/tally/render.py\", line 9\n\
                SyntaxError: '(' was never closed";
    assert_eq!(
        place(&repo, "pkg", &[command(2, test)], &[]),
        one(&[u("pkg", "U-002")], 2)
    );
    let test = "  File \"/tmp/wt/test-pkg/pkg/tests/test_count.py\", line 16, in test_lines";
    assert_eq!(
        place(&repo, "pkg", &[command(2, test)], &[]),
        one(&[u("pkg", "U-001")], 2)
    );
    // outside the checkout an absolute path names nothing
    let elsewhere = "  File \"/usr/lib/python3/pkg/tally/render.py\", line 9";
    assert_eq!(
        place(&repo, "pkg", &[command(2, elsewhere)], &[]).unplaced,
        [2]
    );
    assert_eq!(
        relative(
            "x /private/tmp/wt/test-pkg/a.py /tmp/wt/test-pkg/b.py",
            &[CO, "/private/tmp/wt/test-pkg/"]
        ),
        "x a.py b.py"
    );
}

#[test]
fn a_pre_written_test_goes_to_the_units_whose_rows_name_it() {
    let repo = trio(true);
    let test = "FAIL: test_summary_line (tests.b.test_cli.TestCli.test_summary_line)\n\
                Traceback (most recent call last):\n  \
                File \"/tmp/wt/test-pkg/tests/b/test_cli.py\", line 47, in test_summary_line";
    assert_eq!(
        place(&repo, "b", &[command(5, test)], &[]),
        one(&[u("b", "U-002")], 5)
    );
}

#[test]
fn output_can_name_an_upstream_sdds_files() {
    let repo = trio(true);
    let test = "ImportError: cannot import name 'count_words' from 'a.words' \
                (/tmp/wt/test-pkg/a/words.py)";
    assert_eq!(
        place(&repo, "b", &[command(4, test)], &[]),
        one(&[u("a", "U-001")], 4)
    );
}

#[test]
fn a_failure_on_several_units_is_across_and_changed_units_are_kept() {
    let repo = trio(true);
    let test = "  File \"/tmp/wt/test-pkg/b/__main__.py\", line 4, in <module>\n  \
                File \"/tmp/wt/test-pkg/b/summary.py\", line 15\n  \
                File \"/tmp/wt/test-pkg/a/slug.py\", line 7";
    let all = [u("a", "U-002"), u("b", "U-001"), u("b", "U-002")];
    let r = place(&repo, "b", &[command(1, test)], &[]);
    assert_eq!(r, one(&all, 1));
    assert!(r.placed[0].across);
    // of those, the units changed in this run, when there are any
    let r = place(
        &repo,
        "b",
        &[command(1, test)],
        &[u("b", "U-001"), u("pkg", "U-001")],
    );
    assert_eq!(r, one(&[u("b", "U-001")], 1));
    assert!(!r.placed[0].across);
    let r = place(&repo, "b", &[command(1, test)], &[u("pkg", "U-001")]);
    assert_eq!(r, one(&all, 1));
}

#[test]
fn the_changed_filter_applies_to_rows_too() {
    let repo = trio(true);
    let units = vec!["U-001".to_string(), "U-002".to_string()];
    let row = Failed {
        step: 0,
        row_units: Some(&units),
        output: "",
    };
    let r = place(&repo, "a", &[row], &[]);
    assert_eq!(r, one(&[u("a", "U-001"), u("a", "U-002")], 0));
    assert!(r.placed[0].across);
    let r = place(&repo, "a", &[row], &[u("a", "U-002")]);
    assert_eq!(r, one(&[u("a", "U-002")], 0));
}

#[test]
fn output_that_names_no_file_is_unplaced() {
    let repo = trio(true);
    let failed = [
        command(0, "...."),
        command(1, ""),
        command(2, "  File \"tally/count.py\", line 1"),
    ];
    let r = place(&repo, "pkg", &failed, &[]);
    assert_eq!(r.unplaced, [0, 1]);
    assert_eq!(r.placed, one(&[u("pkg", "U-001")], 2).placed);
}

#[test]
fn a_literal_owned_path_names_its_file_before_it_exists() {
    let repo = trio(false);
    assert!(repo.tree.get("a/slug.py").is_none());
    let build = "*** Error compiling 'a/slug.py'...";
    assert_eq!(
        place(&repo, "a", &[command(0, build)], &[]),
        one(&[u("a", "U-002")], 0)
    );
}

#[test]
fn an_sdd_outside_the_scope_is_never_placed() {
    // a's files named in pkg's output: pkg does not read a, so the output
    // places nothing on a
    let repo = trio(true);
    let test = "  File \"/tmp/wt/test-pkg/a/words.py\", line 3";
    assert_eq!(place(&repo, "pkg", &[command(0, test)], &[]).unplaced, [0]);
    // and a downstream SDD's files are outside an upstream SDD's scope
    let test = "  File \"b/summary.py\", line 3";
    assert_eq!(place(&repo, "a", &[command(0, test)], &[]).unplaced, [0]);
}

#[test]
fn an_upstream_sdds_file_places_on_its_owner() {
    let repo = trio(true);
    let test = "  File \"a/slug.py\", line 7, in slugify";
    assert_eq!(
        place(&repo, "b", &[command(2, test)], &[]),
        one(&[u("a", "U-002")], 2)
    );
}

/// Two SDDs, y reading x, whose units own files that end alike: each owns
/// its `uv.lock` and its `tests/test_cli.py`.
fn two_sdds() -> Repo {
    let sdd = |slug: &str, deps: &str| {
        format!(
            "---\nsdd: {slug}\ntitle: {slug}\nschema_version: 4.0\nstatus: Active\ntdd: ../../t.md\nscope_roots: [{slug}/]\ndepends_on: [{deps}]\ninputs: []\ncommands:\n  bootstrap: uv sync\n  build: none\n  lint: none\n  test: none\n---\n## Overview\no\n## Ground Rules\ng\n## Technology Decisions\nt\n"
        )
    };
    let unit = |slug: &str| {
        format!(
            "---\nunit: U-001\ntitle: env\nowns: [{slug}/uv.lock, {slug}/tests/test_cli.py]\n---\n## Requirements\n- **U-001.R1** — a\n## Verification\n| Covers | Command |\n|---|---|\n| R1 | `true` |\n"
        )
    };
    let files = [
        ("specs/x/sdd.md".to_string(), sdd("x", "")),
        ("specs/x/units/U-001-env.md".to_string(), unit("x")),
        ("specs/y/sdd.md".to_string(), sdd("y", "x")),
        ("specs/y/units/U-001-env.md".to_string(), unit("y")),
        ("x/uv.lock".to_string(), "lock".to_string()),
        ("y/uv.lock".to_string(), "lock".to_string()),
    ];
    let map: std::collections::BTreeMap<String, Vec<u8>> = files
        .iter()
        .map(|(p, t)| (p.clone(), t.as_bytes().to_vec()))
        .collect();
    let ids = common::git_blob_ids(&map);
    let (tree, mut loader) = common::tree_of(&map, &ids);
    spec::discover(tree, &mut loader).unwrap()
}

#[test]
fn a_tail_shared_by_two_sdds_of_the_scope_places_nothing() {
    let repo = two_sdds();
    let test = "FAILED tests/test_cli.py::test_run - AssertionError";
    let r = place_in(&repo, "y", &["x", "y"], &[command(1, test)], &[]);
    assert!(r.placed.is_empty(), "{r:?}");
    assert_eq!(r.unplaced, [1]);
    // within one SDD's scope the tail is its own file's
    assert_eq!(
        place_in(&repo, "x", &["x"], &[command(1, test)], &[]),
        one(&[u("x", "U-001")], 1)
    );
    // the full repository path of a file still places, whatever its tail
    let full = "FAILED y/tests/test_cli.py::test_run";
    assert_eq!(
        place_in(&repo, "y", &["x", "y"], &[command(1, full)], &[]),
        one(&[u("y", "U-001")], 1)
    );
}

#[test]
fn s5s_shape_a_lock_file_owned_under_several_sdds_is_unplaced() {
    // trial S5: Bootstrap's output named `uv.lock`, which units of several
    // SDDs own under their own directories; the run turned one failing
    // Bootstrap into 23 repairs. Now the tail places nothing.
    let repo = two_sdds();
    let bootstrap = "error: The lockfile at `uv.lock` needs to be updated";
    let r = place_in(&repo, "y", &["x", "y"], &[command(0, bootstrap)], &[]);
    assert!(r.placed.is_empty(), "{r:?}");
    assert_eq!(r.unplaced, [0]);
    // named in full, it places on its one owner
    let full = "error: x/uv.lock is out of date";
    assert_eq!(
        place_in(&repo, "y", &["x", "y"], &[command(0, full)], &[]),
        one(&[u("x", "U-001")], 0)
    );
}
