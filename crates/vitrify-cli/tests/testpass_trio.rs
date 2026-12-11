//! Test passes and attribution over the trio fixture: real commands in a
//! copy of the repository, with the reference solution and planted defects.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;

use vitrify_cli::engine::job::{Cancel, Prio, StepKind, TestInput, TestResult, UnitRef};
use vitrify_cli::engine::pool::CommandPool;
use vitrify_cli::engine::repair::attribute_in;
use vitrify_cli::engine::test::{plan_for, run_pass_at};
use vitrify_cli::{git, specs};
use vitrify_core::spec;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/trio")
}

fn copy(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&dest).unwrap();
            copy(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

struct Trio {
    tmp: tempfile::TempDir,
    specs: spec::Repo,
}

impl Trio {
    fn checkout(&self) -> PathBuf {
        self.tmp.path().join("co")
    }

    fn run_dir(&self) -> PathBuf {
        self.tmp.path().join("run")
    }
}

/// trio with the reference copied in, committed, and the given defects
/// (`<kind>/<path>`) put in place of reference files in the working tree.
fn trio(defects: &[&str]) -> Trio {
    let tmp = tempfile::tempdir().unwrap();
    let co = tmp.path().join("co");
    std::fs::create_dir_all(&co).unwrap();
    copy(&fixture().join("repo"), &co);
    copy(&fixture().join("reference"), &co);
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&co)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "trio"]);
    let (specs, _) = specs::at_commit(&git::Repo::open(&co).unwrap(), "HEAD").unwrap();
    for d in defects {
        let (_, path) = d.split_once('/').unwrap();
        std::fs::copy(fixture().join("defects").join(d), co.join(path)).unwrap();
    }
    Trio { tmp, specs }
}

fn all_dirty(specs: &spec::Repo, slug: &str) -> BTreeSet<String> {
    specs
        .sdd(slug)
        .unwrap()
        .units
        .iter()
        .map(|u| u.id.clone())
        .collect()
}

fn pass(t: &Trio, slug: &str) -> TestResult {
    let input = TestInput {
        sdd: slug.into(),
        pass: 1,
        commit: "HEAD".into(),
        key: "k".into(),
        dirty: all_dirty(&t.specs, slug),
        prio: Prio::default(),
    };
    let (tx, _rx) = mpsc::channel();
    let sdd = t.specs.sdd(slug).unwrap();
    run_pass_at(
        sdd,
        &t.checkout(),
        &t.run_dir(),
        &CommandPool::new(4),
        &input,
        &Cancel::new(),
        &tx,
        1,
    )
}

fn failing(r: &TestResult) -> Vec<&str> {
    r.steps
        .iter()
        .filter(|s| !s.passed)
        .map(|s| s.name.as_str())
        .collect()
}

fn u(sdd: &str, unit: &str) -> UnitRef {
    UnitRef::new(sdd, unit)
}

/// A placement as its step's name, its units and whether it is across.
type Placed = (String, Vec<UnitRef>, bool);

/// Each placement, and the unplaced step names.
fn placed(t: &Trio, slug: &str, r: &TestResult) -> (Vec<Placed>, Vec<String>) {
    // the SDD and its upstream SDDs: b reads a's code
    let scope: Vec<String> = match slug {
        "b" => vec!["a".into(), "b".into()],
        s => vec![s.to_string()],
    };
    let a = attribute_in(&t.specs, &t.checkout(), slug, &scope, r, &BTreeSet::new());
    (
        a.placed
            .into_iter()
            .map(|p| (r.steps[p.step].name.clone(), p.units, p.across))
            .collect(),
        a.unplaced
            .into_iter()
            .map(|i| r.steps[i].name.clone())
            .collect(),
    )
}

#[test]
fn the_plan_of_a_pass_has_the_commands_and_the_rows_of_dirty_units() {
    let t = trio(&[]);
    let b = t.specs.sdd("b").unwrap();
    let plan = plan_for(b, &all_dirty(&t.specs, "b"));
    assert!(plan.bootstrap.as_deref().unwrap().starts_with("python3 -c"));
    assert_eq!(
        plan.build.as_deref(),
        Some("python3 -m compileall -q -f b tests/b")
    );
    assert_eq!(plan.lint, None);
    assert_eq!(
        plan.test.as_deref(),
        Some("python3 -m unittest discover -s tests/b -t .")
    );
    let rows: Vec<(&str, &str, Vec<&str>)> = plan
        .rows
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.command.as_str(),
                r.units.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "row-1",
                "TRIO_STRICT=1 python3 -m unittest tests/b/test_summary.py",
                vec!["U-001"]
            ),
            (
                "row-2",
                "TRIO_STRICT=1 python3 -m unittest tests/b/test_cli.py",
                vec!["U-002"]
            ),
            (
                "row-3",
                "test \"$(python3 -m b 'Hello big world')\" = 'words=3 slug=hello-big-world'",
                vec!["U-002"]
            ),
        ]
    );
    // only the dirty units' rows
    let only: BTreeSet<String> = ["U-002".to_string()].into();
    let names: Vec<String> = plan_for(b, &only)
        .rows
        .into_iter()
        .map(|r| r.command)
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names[0].ends_with("tests/b/test_cli.py"));
    assert!(plan_for(b, &BTreeSet::new()).rows.is_empty());
}

#[test]
fn with_test_none_every_row_runs_and_a_shared_row_runs_once() {
    let t = trio(&[]);
    let mut a = t.specs.sdd("a").unwrap().clone();
    a.commands.test = Some("none".into());
    let shared = a.units[0].rows[0].clone();
    a.units[1].rows.push(shared);
    let plan = plan_for(&a, &BTreeSet::new());
    assert_eq!(plan.test, None);
    let rows: Vec<(&str, Vec<&str>)> = plan
        .rows
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.units.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [("row-1", vec!["U-001", "U-002"]), ("row-2", vec!["U-002"])]
    );
}

#[test]
fn the_reference_passes_every_command_and_row_of_every_sdd() {
    let t = trio(&[]);
    for slug in ["a", "b", "pkg"] {
        let r = pass(&t, slug);
        assert!(r.passed, "{slug}: {:?}", failing(&r));
        assert!(!r.cancelled);
        for s in &r.steps {
            assert!(
                s.log
                    .starts_with(t.run_dir().join("tests").join(slug).join("1"))
            );
            assert!(s.log.exists());
        }
    }
    let kinds: Vec<StepKind> = pass(&t, "b").steps.iter().map(|s| s.kind).collect();
    use StepKind::*;
    assert_eq!(kinds, [Bootstrap, Build, Row, Row, Row, Test]);
}

#[test]
fn a_named_defect_is_placed_on_the_owner_of_the_path_its_output_names() {
    let t = trio(&["named/a/words.py"]);
    let r = pass(&t, "a");
    // the Build fails and ends the pass
    assert_eq!(failing(&r), ["build"]);
    assert_eq!(r.steps.len(), 1);
    assert!(r.steps[0].tail.contains("a/words.py"));
    let (placed, unplaced) = placed(&t, "a", &r);
    assert_eq!(
        placed,
        [("build".to_string(), vec![u("a", "U-001")], false)]
    );
    assert!(unplaced.is_empty());
}

#[test]
fn a_pkg_failure_is_placed_by_the_tail_of_its_path_from_pkg() {
    // Lint runs from pkg/ and names tally/count.py; Test names
    // the absolute path inside the checkout
    let t = trio(&["named/pkg/tally/count.py"]);
    let r = pass(&t, "pkg");
    assert_eq!(failing(&r), ["lint", "row-1", "test"]);
    let lint = &r.steps[0];
    assert!(lint.tail.contains("'tally/count.py'"), "{}", lint.tail);
    let (placed, unplaced) = placed(&t, "pkg", &r);
    let only = vec![u("pkg", "U-001")];
    assert_eq!(
        placed,
        [
            ("lint".to_string(), only.clone(), false),
            ("row-1".to_string(), only.clone(), false),
            ("test".to_string(), only, false),
        ]
    );
    assert!(unplaced.is_empty());
}

#[test]
fn an_anonymous_defect_leaves_the_test_unplaced() {
    let t = trio(&["anon/b/__main__.py"]);
    let r = pass(&t, "b");
    assert_eq!(failing(&r), ["row-2", "test"]);
    let (placed, unplaced) = placed(&t, "b", &r);
    assert_eq!(
        placed,
        [("row-2".to_string(), vec![u("b", "U-002")], false)]
    );
    assert_eq!(unplaced, ["test"]);
}

#[test]
fn a_row_defect_fails_only_its_units_row() {
    for (slug, defect, row, unit) in [
        ("a", "row/a/slug.py", "row-2", "U-002"),
        ("b", "row/b/__main__.py", "row-2", "U-002"),
        ("pkg", "row/pkg/tally/render.py", "row-2", "U-002"),
    ] {
        let t = trio(&[defect]);
        let r = pass(&t, slug);
        assert_eq!(failing(&r), [row], "{defect}");
        let (placed, _) = placed(&t, slug, &r);
        assert_eq!(
            placed,
            [(row.to_string(), vec![u(slug, unit)], false)],
            "{defect}"
        );
    }
}

#[test]
fn a_downstream_failure_can_name_an_upstream_unit() {
    let t = trio(&["row/a/words.py"]);
    let r = pass(&t, "b");
    assert!(failing(&r).contains(&"test"));
    let (placed, _) = placed(&t, "b", &r);
    let test = placed.iter().find(|(name, _, _)| name == "test").unwrap();
    assert!(test.1.contains(&u("a", "U-001")), "{:?}", test.1);
}
