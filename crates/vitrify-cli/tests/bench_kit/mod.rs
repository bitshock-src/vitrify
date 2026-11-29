//! The synthetic benchmark's repositories: SDD graphs with units, owned
//! files, a reference solution, contracts, and commands that are `sleep`s,
//! shaped like two recorded runs and one large repository (plan §13).
//!
//! A shape is written in schema 3.0 into a temporary directory laid out like
//! a fixture (`repo/`, `reference/`, `defects/<kind>/`), so
//! [`crate::support::Env::fixture`] takes it by its absolute path. Every
//! unit's code is committed as it stood before the recorded change, and
//! [`record_state`] writes the `state.json` a passing run would have left:
//! traces, code hashes and test keys. [`apply_change`] then commits the
//! change, after which exactly the shape's regenerated units need code.
//!
//! Every duration is in seconds at full scale; [`scale`] (the
//! `VITRIFY_BENCH_SCALE` variable) multiplies every sleep, of sessions and
//! of commands alike.
#![allow(dead_code)]

pub mod measure;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use vitrify_cli::{git, specs};
use vitrify_core::graph::Graph;
use vitrify_core::hash::GlobalRegions;
use vitrify_core::plan;
use vitrify_core::state::{State, TestRecord};

use crate::support::Env;

/// The time scale: `VITRIFY_BENCH_SCALE`, default 1.
pub fn scale() -> f64 {
    std::env::var("VITRIFY_BENCH_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|s: &f64| *s > 0.0)
        .unwrap_or(1.0)
}

/// What a regenerated unit's session does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// Writes the unit's new code.
    Copy,
    /// Finds nothing to change.
    Noop,
}

/// A defect the unit's first session plants; its repair writes the
/// reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plant {
    /// The unit's own row fails; the suite passes.
    Row,
    /// The suite fails and its output names the unit's file.
    Named,
}

impl Plant {
    pub fn kind(self) -> &'static str {
        match self {
            Plant::Row => "row",
            Plant::Named => "named",
        }
    }
}

/// A unit that needs code after the change.
#[derive(Debug, Clone)]
pub struct Regen {
    pub unit: u32,
    /// The recorded session, seconds.
    pub session: f64,
    /// Its Verification row, seconds.
    pub row: f64,
    pub work: Work,
    pub plant: Option<Plant>,
}

/// How the change reaches the regenerated units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// One contract, consumed by exactly the regenerated units, is edited.
    Contract,
    /// Each regenerated unit's own file is edited.
    Units,
}

/// The test sequence's durations, seconds; 0 is `none` (Bootstrap) or no
/// sleep.
#[derive(Debug, Clone, Copy)]
pub struct Steps {
    pub bootstrap: f64,
    pub build: f64,
    pub lint: f64,
    pub test: f64,
}

#[derive(Debug, Clone)]
pub struct SddShape {
    pub slug: String,
    pub depends_on: Vec<String>,
    pub units: u32,
    pub steps: Steps,
    /// The row of a unit that is not regenerated, seconds.
    pub row: f64,
    pub regen: Vec<Regen>,
}

#[derive(Debug, Clone)]
pub struct Shape {
    pub name: &'static str,
    pub sdds: Vec<SddShape>,
    pub change: Change,
    /// Three owned files per unit (two of code, one generated test) and five
    /// rows, rather than one file and one row.
    pub large_units: bool,
    /// Approximate bytes of a unit file and of a contract file.
    pub unit_bytes: usize,
    pub contract_bytes: usize,
    /// Contracts per unit of an SDD, as a ratio.
    pub contracts_per_unit: f64,
    /// Own and upstream contracts each unit consumes.
    pub consumes_own: u32,
    pub consumes_upstream: u32,
}

fn steps(bootstrap: f64, build: f64, lint: f64, test: f64) -> Steps {
    Steps {
        bootstrap,
        build,
        lint,
        test,
    }
}

fn regen(unit: u32, session: f64, row: f64) -> Regen {
    Regen {
        unit,
        session,
        row,
        work: Work::Copy,
        plant: None,
    }
}

fn sdd(slug: &str, deps: &[&str], units: u32, steps: Steps, regen: Vec<Regen>) -> SddShape {
    SddShape {
        slug: slug.to_string(),
        depends_on: deps.iter().map(|d| d.to_string()).collect(),
        units,
        steps,
        row: 1.0,
        regen,
    }
}

/// The single-SDD chain: one SDD of 18 units, one contract rewritten, its
/// four consumers regenerated (two of them find nothing to change), and a
/// 95 s suite. Sessions and steps are the recorded ones.
pub fn nov23() -> Shape {
    let noop = |mut r: Regen| {
        r.work = Work::Noop;
        r
    };
    Shape {
        name: "nov23",
        sdds: vec![sdd(
            "s1",
            &[],
            18,
            steps(0.0, 4.0, 1.0, 95.0),
            vec![
                regen(7, 175.0, 3.0),
                noop(regen(13, 153.0, 17.0)),
                regen(15, 165.0, 6.0),
                noop(regen(16, 151.0, 6.0)),
            ],
        )],
        change: Change::Contract,
        large_units: false,
        unit_bytes: 6000,
        contract_bytes: 2000,
        contracts_per_unit: 1.0,
        consumes_own: 2,
        consumes_upstream: 0,
    }
}

/// The seven-SDD change: the recorded graph among the seven, their unit
/// counts, the 16 regenerated units with their recorded sessions, and each
/// SDD's recorded steps, the longest suite 514 s (8:34).
pub fn nov26() -> Shape {
    Shape {
        name: "nov26",
        sdds: vec![
            sdd(
                "s1",
                &[],
                32,
                steps(1.0, 18.0, 7.0, 118.0),
                vec![
                    regen(4, 51.0, 14.0),
                    regen(5, 33.0, 14.0),
                    regen(22, 100.0, 14.0),
                    regen(23, 46.0, 14.0),
                    regen(24, 115.0, 14.0),
                    regen(26, 27.0, 14.0),
                    regen(27, 27.0, 14.0),
                ],
            ),
            sdd(
                "s2",
                &["s1"],
                25,
                steps(1.0, 18.0, 6.0, 514.0),
                vec![regen(16, 44.0, 6.0)],
            ),
            sdd(
                "s3",
                &["s1"],
                50,
                steps(1.0, 20.0, 10.0, 39.0),
                vec![
                    regen(8, 78.0, 31.0),
                    regen(13, 73.0, 20.0),
                    regen(31, 60.0, 20.0),
                ],
            ),
            sdd(
                "s4",
                &[],
                18,
                steps(1.0, 23.0, 15.0, 27.0),
                vec![regen(2, 102.0, 30.0), regen(15, 78.0, 11.0)],
            ),
            sdd(
                "s5",
                &["s3", "s7"],
                35,
                steps(1.0, 26.0, 13.0, 22.0),
                vec![regen(16, 78.0, 76.0)],
            ),
            sdd(
                "s6",
                &["s3", "s7"],
                44,
                steps(1.0, 26.0, 24.0, 32.0),
                vec![regen(40, 85.0, 169.0)],
            ),
            sdd(
                "s7",
                &["s1", "s3"],
                23,
                steps(1.0, 9.0, 8.0, 23.0),
                vec![regen(15, 49.0, 23.0)],
            ),
        ],
        change: Change::Units,
        large_units: false,
        unit_bytes: 6000,
        contract_bytes: 2000,
        contracts_per_unit: 1.0,
        consumes_own: 2,
        consumes_upstream: 1,
    }
}

/// [`nov26`] with two planted defects: a failing row in `s3` and a suite
/// failure naming its file in `s1`, upstream of every other SDD but `s4`.
pub fn nov26_defects() -> Shape {
    let mut shape = nov26();
    shape.name = "nov26-defects";
    for s in &mut shape.sdds {
        for r in &mut s.regen {
            r.plant = match (s.slug.as_str(), r.unit) {
                ("s3", 8) => Some(Plant::Row),
                ("s1", 24) => Some(Plant::Named),
                _ => None,
            };
        }
    }
    shape
}

/// The large repository: 22 SDDs and 626 units, with the unit counts and
/// the dependency graph of the repository the recorded runs came from (its
/// one cycle broken; the longest path has 9 SDDs), units of about 8 KB that
/// own three files and have five rows, 1.25 contracts of about 2.5 KB per
/// unit, and seven consumed contracts per unit. Its commands are instant:
/// it measures start-up and planning.
/// Each of `waves` regenerates one unit of every SDD, that unit's number;
/// [`Shape::wave`] picks one wave for a change.
pub fn large(waves: &[u32]) -> Shape {
    const GRAPH: [(u32, &[&str]); 22] = [
        (20, &["s05", "s11", "s14"]),
        (18, &[]),
        (34, &["s14", "s15"]),
        (29, &["s12", "s14", "s15"]),
        (16, &[]),
        (35, &["s03", "s14"]),
        (44, &["s03", "s09", "s14", "s15"]),
        (49, &["s03", "s04", "s14", "s15", "s16", "s20"]),
        (45, &["s03", "s14", "s15"]),
        (53, &["s03", "s04", "s12", "s14", "s15", "s20"]),
        (17, &["s14"]),
        (40, &["s02", "s14", "s15"]),
        (36, &["s02", "s03", "s04", "s07", "s12", "s14", "s15"]),
        (50, &["s20"]),
        (23, &["s14", "s17", "s18"]),
        (25, &["s17", "s18"]),
        (6, &[]),
        (32, &["s17"]),
        (12, &["s17", "s18"]),
        (18, &["s17", "s18"]),
        (17, &["s17", "s18"]),
        (7, &["s17"]),
    ];
    let sdds = GRAPH
        .iter()
        .enumerate()
        .map(|(i, (units, deps))| {
            let mut s = sdd(
                &format!("s{:02}", i + 1),
                deps,
                *units,
                steps(0.0, 0.0, 0.0, 0.0),
                waves.iter().map(|&w| regen(w, 2.0, 0.0)).collect(),
            );
            s.row = 0.0;
            s
        })
        .collect();
    Shape {
        name: "large",
        sdds,
        change: Change::Units,
        large_units: true,
        unit_bytes: 8000,
        contract_bytes: 2500,
        contracts_per_unit: 1.25,
        consumes_own: 5,
        consumes_upstream: 2,
    }
}

impl Shape {
    pub fn sdd(&self, slug: &str) -> &SddShape {
        self.sdds.iter().find(|s| s.slug == slug).unwrap()
    }

    pub fn unit_count(&self) -> u32 {
        self.sdds.iter().map(|s| s.units).sum()
    }

    /// Every SDD `slug` depends on, transitively, and `slug` itself.
    pub fn with_upstream(&self, slug: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![slug.to_string()];
        while let Some(s) = todo.pop() {
            if seen.insert(s.clone()) {
                todo.extend(self.sdd(&s).depends_on.iter().cloned());
            }
        }
        seen
    }

    /// The longest `depends_on` path, in SDDs.
    pub fn depth(&self) -> usize {
        fn depth(shape: &Shape, slug: &str) -> usize {
            1 + shape
                .sdd(slug)
                .depends_on
                .iter()
                .map(|d| depth(shape, d))
                .max()
                .unwrap_or(0)
        }
        self.sdds
            .iter()
            .map(|s| depth(self, &s.slug))
            .max()
            .unwrap_or(0)
    }

    /// The shape with only unit `n` of each SDD regenerated.
    pub fn wave(&self, n: u32) -> Shape {
        let mut shape = self.clone();
        for s in &mut shape.sdds {
            s.regen.retain(|r| r.unit == n);
        }
        shape
    }

    /// The regenerated units, as `slug:U-###`.
    pub fn regenerated(&self) -> BTreeSet<String> {
        self.sdds
            .iter()
            .flat_map(|s| {
                s.regen
                    .iter()
                    .map(|r| format!("{}:{}", s.slug, uid(r.unit)))
            })
            .collect()
    }

    /// `STUB_SCRIPT`: each regenerated unit sleeps its scaled session, then
    /// writes its code (or its defect, first), or changes nothing. A repair
    /// writes the reference after the same sleep.
    pub fn stub_script(&self, scale: f64) -> String {
        // the attempt a planted defect goes into: the unit's first session
        const FIRST: u32 = 1;
        let mut rules = Vec::new();
        for s in &self.sdds {
            for r in &s.regen {
                let subject = format!("{}:{}", s.slug, uid(r.unit));
                let sleep = format!("sleep:{}", millis(r.session, scale));
                let work = match r.work {
                    Work::Copy => "copy",
                    Work::Noop => "noop",
                };
                if let Some(plant) = r.plant {
                    rules.push(format!("{subject}#{FIRST}={sleep}+defect:{}", plant.kind()));
                }
                rules.push(format!("{subject}#*={sleep}+{work}"));
            }
        }
        rules.join(";")
    }

    /// The test pass of `slug` at full speed, milliseconds, as the test
    /// phase runs it: Bootstrap, Build, then Lint and Test one after the
    /// other beside the rows. The rows are those of every regenerated unit,
    /// a session that changed nothing included: each was dirty against the
    /// recorded state the run started from.
    pub fn pass_millis(&self, slug: &str, scale: f64) -> u64 {
        let s = self.sdd(slug);
        let row = s.regen.iter().map(|r| r.row).fold(0.0, f64::max);
        millis(
            s.steps.bootstrap + s.steps.build + (s.steps.lint + s.steps.test).max(row),
            scale,
        )
    }

    /// The lower bound from the scripted durations, milliseconds: for each
    /// SDD, the longest session among its own and its upstream SDDs'
    /// regenerated units plus its test pass; the longest of those. It
    /// assumes a worker per unit, a pass with no repair, and no time between
    /// steps.
    pub fn ideal_bound(&self, scale: f64) -> u64 {
        self.sdds
            .iter()
            .map(|s| {
                let lands = self
                    .with_upstream(&s.slug)
                    .iter()
                    .flat_map(|u| self.sdd(u).regen.iter())
                    .map(|r| millis(r.session, scale))
                    .max()
                    .unwrap_or(0);
                lands + self.pass_millis(&s.slug, scale)
            })
            .max()
            .unwrap_or(0)
    }
}

pub fn uid(n: u32) -> String {
    format!("U-{n:03}")
}

fn cid(n: u32) -> String {
    format!("C-{n:03}")
}

pub fn millis(secs: f64, scale: f64) -> u64 {
    (secs * scale * 1000.0).round() as u64
}

/// `sleep <s>` for a scaled duration, or `None` for none.
fn sleep(secs: f64, scale: f64) -> Option<String> {
    let ms = millis(secs, scale);
    if ms == 0 {
        return None;
    }
    let mut s = format!("{}.{:03}", ms / 1000, ms % 1000);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    Some(format!("sleep {s}"))
}

/// `a && b`, skipping an absent `a`.
fn then(first: Option<String>, rest: &str) -> String {
    match first {
        Some(f) => format!("{f} && {rest}"),
        None => rest.to_string(),
    }
}

/// The files a unit owns.
pub fn owned(shape: &Shape, slug: &str, unit: u32) -> Vec<String> {
    let u = format!("u{unit:03}");
    if shape.large_units {
        vec![
            format!("src/{slug}/{u}/a.txt"),
            format!("src/{slug}/{u}/b.txt"),
            format!("src/{slug}/tests/test_{u}.txt"),
        ]
    } else {
        vec![format!("src/{slug}/{u}.txt")]
    }
}

/// A file's content: the code before the change, after it, or a defect.
fn content(path: &str, version: &str) -> String {
    match version {
        "row" => format!("{path} new failing\n"),
        "named" => format!("{path} new ok\nDEFECT\n"),
        v => format!("{path} {v} ok\n"),
    }
}

/// Filler prose, so files have a realistic size.
fn filler(out: &mut String, bytes: usize, prefix: &str, seed: u32) {
    const WORDS: [&str; 16] = [
        "the",
        "record",
        "stream",
        "field",
        "value",
        "writes",
        "reads",
        "each",
        "entry",
        "in",
        "order",
        "and",
        "rejects",
        "a",
        "malformed",
        "line",
    ];
    let mut k = seed as usize;
    while out.len() < bytes {
        let mut line = String::from(prefix);
        while line.len() < 96 {
            line.push_str(WORDS[k % WORDS.len()]);
            line.push(' ');
            k = k.wrapping_mul(31).wrapping_add(7);
        }
        line.truncate(line.trim_end().len());
        line.push_str(".\n");
        out.push_str(&line);
    }
}

/// A generated repository: `dir/repo`, `dir/reference`, `dir/defects`.
pub struct Built {
    pub dir: TempDir,
    pub shape: Shape,
    pub scale: f64,
}

impl Built {
    /// The fixture's root, for [`Env::fixture`].
    pub fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    /// An Env over it, with the stub scripted.
    pub fn env(&self) -> Env {
        let mut env = Env::fixture(self.root().to_str().unwrap());
        env.script(&self.shape.stub_script(self.scale));
        env
    }
}

fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// How many contracts an SDD has.
fn contract_count(shape: &Shape, s: &SddShape) -> u32 {
    ((f64::from(s.units) * shape.contracts_per_unit).ceil() as u32).max(1)
}

/// The contract the change edits in a [`Change::Contract`] shape: one past
/// the SDD's others.
fn change_contract(shape: &Shape, s: &SddShape) -> Option<u32> {
    (shape.change == Change::Contract && !s.regen.is_empty()).then(|| contract_count(shape, s) + 1)
}

/// The contracts unit `n` of `s` consumes.
fn consumes(shape: &Shape, s: &SddShape, n: u32) -> Vec<String> {
    let count = contract_count(shape, s);
    let mut out: Vec<String> = (0..shape.consumes_own.min(count))
        .map(|k| cid((n - 1 + k * 7) % count + 1))
        .collect();
    out.sort();
    out.dedup();
    for (k, dep) in s
        .depends_on
        .iter()
        .cycle()
        .take(shape.consumes_upstream as usize)
        .enumerate()
    {
        let up = shape.sdd(dep);
        let c = cid((n + k as u32 * 3) % contract_count(shape, up) + 1);
        let entry = format!("{dep}:{c}");
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    if let Some(c) = change_contract(shape, s)
        && s.regen.iter().any(|r| r.unit == n)
    {
        out.push(cid(c));
    }
    out
}

/// Writes `shape` at `scale` into a new temporary directory.
pub fn build(shape: Shape, scale: f64) -> Built {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repo = root.join("repo");
    put(&repo, ".gitignore", ".vitrify/\n");
    put(
        &repo,
        "docs/tdd/bench.md",
        "---\ntdd: bench\ntitle: Synthetic benchmark system\nstatus: Approved\n---\n\n\
         # Synthetic benchmark system\n\n## 1. Context & Scope\n\nA system of record files, \
         each written by one component and checked by its own command.\n\n\
         ## 2. High-Level Architecture\n\nComponents exchange records through the surfaces \
         their contracts define.\n",
    );
    for s in &shape.sdds {
        write_sdd(&shape, s, &repo, scale);
        for n in 1..=s.units {
            let new = s.regen.iter().find(|r| r.unit == n);
            for path in owned(&shape, &s.slug, n) {
                put(&repo, &path, &content(&path, "old"));
                let version = if new.is_some_and(|r| r.work == Work::Copy) {
                    "new"
                } else {
                    "old"
                };
                put(&root.join("reference"), &path, &content(&path, version));
                if let Some(plant) = new.and_then(|r| r.plant) {
                    let kind = plant.kind();
                    put(
                        &root.join("defects").join(kind),
                        &path,
                        &content(&path, kind),
                    );
                }
            }
        }
    }
    Built { dir, shape, scale }
}

fn write_sdd(shape: &Shape, s: &SddShape, repo: &Path, scale: f64) {
    let slug = &s.slug;
    let base = format!("specs/{slug}");
    let root = format!("src/{slug}/");
    let tests = if shape.large_units {
        format!("tests: [src/{slug}/tests/]\n")
    } else {
        String::new()
    };
    let deps = s.depends_on.join(", ");
    let bootstrap = sleep(s.steps.bootstrap, scale).unwrap_or_else(|| "none".into());
    let build = sleep(s.steps.build, scale).unwrap_or_else(|| "true".into());
    let lint = sleep(s.steps.lint, scale).unwrap_or_else(|| "true".into());
    let test = then(
        sleep(s.steps.test, scale),
        &format!("! grep -rl DEFECT {root}"),
    );
    let mut md = format!(
        "---\nsdd: {slug}\ntitle: {slug} — synthetic records\nschema_version: 3.0\n\
         status: Active\ntdd: ../../docs/tdd/bench.md\nscope_roots: [{root}]\n\
         depends_on: [{deps}]\ninputs: []\n{tests}commands:\n  bootstrap: {bootstrap}\n\
         \x20 build: {build}\n  lint: {lint}\n  test: {test}\n---\n\n# {slug}\n\n## Overview\n\n\
         Build the record files of `{slug}`: {} units, each writing its own files under \
         `{root}` (TDD §1).\n\n",
        s.units
    );
    filler(&mut md, shape.unit_bytes * 2, "", s.units);
    md.push_str(
        "\n## Ground Rules\n\n- Every record file ends its first line with `ok` (TDD §2).\n\
         - A record file never holds the word DEFECT.\n- Each unit writes only the files it \
         owns.\n",
    );
    let ground = md.len() + shape.unit_bytes / 2;
    filler(&mut md, ground, "- ", s.units + 1);
    md.push_str(
        "\n## Technology Decisions\n\n| Dimension | Decision | Pin | Authority |\n\
         | --- | --- | --- | --- |\n| Format | plain text | one record per line | TDD §2 |\n\
         | Commands | POSIX shell | `sh` | TDD §2 |\n",
    );
    put(repo, &format!("{base}/sdd.md"), &md);
    put(
        repo,
        &format!("{base}/decisions.md"),
        &format!(
            "# Decisions and questions — {slug}\n\n## Decisions\n\nNone.\n\n## Questions\n\nNone.\n"
        ),
    );

    let count = contract_count(shape, s);
    let extra = change_contract(shape, s);
    for c in (1..=count).chain(extra) {
        let producer = match extra {
            Some(e) if e == c => s.regen[0].unit,
            _ => (c - 1) % s.units + 1,
        };
        put(
            repo,
            &format!("{base}/contracts/{}-surface.md", cid(c)),
            &contract_text(shape, slug, c, producer, "old"),
        );
    }

    for n in 1..=s.units {
        let r = s.regen.iter().find(|r| r.unit == n);
        let row = r.map_or(s.row, |r| r.row);
        put(
            repo,
            &format!("{base}/units/{}-records.md", uid(n)),
            &unit_text(shape, s, n, row, scale, None),
        );
    }
}

fn contract_text(shape: &Shape, slug: &str, c: u32, producer: u32, rev: &str) -> String {
    let mut t = format!(
        "# {} — Surface {c} of {slug}\n\n- Producer: {}\n\n## Surface\n\n    record(line) -> \
         str  (revision {rev})\n\n## Semantics\n\n",
        cid(c),
        uid(producer)
    );
    filler(&mut t, shape.contract_bytes, "- ", c);
    t
}

/// A unit file; `revision` adds the change's Implementation line.
fn unit_text(
    shape: &Shape,
    s: &SddShape,
    n: u32,
    row: f64,
    scale: f64,
    revision: Option<&str>,
) -> String {
    let files = owned(shape, &s.slug, n);
    let consumes = consumes(shape, s, n);
    let reqs: u32 = if shape.large_units { 5 } else { 2 };
    let mut t = format!(
        "---\nunit: {id}\ntitle: Records {n} of {slug}\nowns:\n{owns}consumes: [{cons}]\n---\n\n\
         # {id} — Records {n} of {slug}\n\n## Requirements\n\n",
        id = uid(n),
        slug = s.slug,
        owns = files
            .iter()
            .map(|f| format!("  - {f}\n"))
            .collect::<String>(),
        cons = consumes.join(", "),
    );
    for r in 1..=reqs {
        let f = &files[(r as usize - 1) % files.len()];
        let _ = writeln!(
            t,
            "- **{}.R{r}** — THE SYSTEM SHALL write `{f}` with a first line ending in `ok`.",
            uid(n)
        );
    }
    t.push_str("\n## Implementation\n\n");
    for f in &files {
        let _ = writeln!(t, "- Create `{f}` holding one record line.");
    }
    if let Some(rev) = revision {
        let _ = writeln!(t, "- {rev}");
    }
    filler(&mut t, shape.unit_bytes, "- ", n);
    t.push_str("\n## Verification\n\n| Covers | Command |\n| --- | --- |\n");
    if shape.large_units {
        // one row per requirement, each a distinct command
        for r in 1..=reqs {
            let f = &files[(r as usize - 1) % files.len()];
            let extra = if r as usize > files.len() {
                format!(" && test -s {f}")
            } else {
                String::new()
            };
            let cmd = then(sleep(row, scale), &format!("grep -q 'ok$' {f}{extra}"));
            let _ = writeln!(t, "| R{r} | `{cmd}` |");
        }
    } else {
        let cmd = then(sleep(row, scale), &format!("grep -q 'ok$' {}", files[0]));
        let _ = writeln!(t, "| R1, R2 | `{cmd}` |");
    }
    t
}

/// Writes the `state.json` a passing run would leave at the mainline head,
/// every unit generated from its spec and every SDD passed at its key, and
/// commits it.
pub fn record_state(env: &Env, shape: &Shape) {
    let repo = git::Repo::open(&env.repo).unwrap();
    let (model, mut loader) = specs::at_commit(&repo, "main").unwrap();
    let graph = Graph::from_repo(&model);
    let regions = GlobalRegions::load(&model, &mut loader).unwrap();
    let plan = plan::plan(&model, &graph, &regions);
    for sp in &plan.sdds {
        let sdd = model.sdd(&sp.slug).unwrap();
        let mut state = State {
            format: vitrify_core::state::FORMAT,
            ..State::default()
        };
        for u in &sp.units {
            state.set_trace(&u.id, u.trace.clone());
            state.set_code(&u.id, u.code.clone());
        }
        state.set_test(TestRecord {
            key: sp.test_key.clone(),
            run: "run-20261127T000000Z-p1".into(),
            seconds: shape.pass_millis(&sp.slug, 1.0) / 1000,
        });
        env.write(&format!("{}/state.json", sdd.dir), &state.to_json());
    }
    env.commit_all("record the state of a passing run");
}

/// Commits the change: the shape's contract, or each regenerated unit's
/// file, gains a revision.
pub fn apply_change(env: &Env, shape: &Shape, scale: f64, label: &str) {
    for s in &shape.sdds {
        if s.regen.is_empty() {
            continue;
        }
        match shape.change {
            Change::Contract => {
                let c = change_contract(shape, s).unwrap();
                env.write(
                    &format!("specs/{}/contracts/{}-surface.md", s.slug, cid(c)),
                    &contract_text(shape, &s.slug, c, s.regen[0].unit, label),
                );
            }
            Change::Units => {
                for r in &s.regen {
                    let line = format!("Revision {label}: the record line carries `new`.");
                    env.write(
                        &format!("specs/{}/units/{}-records.md", s.slug, uid(r.unit)),
                        &unit_text(shape, s, r.unit, r.row, scale, Some(&line)),
                    );
                }
            }
        }
    }
    env.commit_all(&format!("change {label}"));
}

/// The plan at the mainline head, in process.
pub fn plan_at_main(env: &Env) -> plan::Plan {
    let repo = git::Repo::open(&env.repo).unwrap();
    let (model, mut loader) = specs::at_commit(&repo, "main").unwrap();
    let graph = Graph::from_repo(&model);
    let regions = GlobalRegions::load(&model, &mut loader).unwrap();
    plan::plan(&model, &graph, &regions)
}

/// The units the plan would generate, as `slug:U-###`.
pub fn wanting_sessions(plan: &plan::Plan) -> BTreeSet<String> {
    plan.sdds
        .iter()
        .flat_map(|s| {
            s.units
                .iter()
                .filter(|u| u.wants_session())
                .map(move |u| format!("{}:{}", s.slug, u.id))
        })
        .collect()
}

/// The SDDs the plan would test.
pub fn needing_tests(plan: &plan::Plan) -> BTreeSet<String> {
    plan.sdds
        .iter()
        .filter(|s| s.test.is_some())
        .map(|s| s.slug.clone())
        .collect()
}

/// A shape, built, committed with its recorded state, and changed: ready
/// for `vitrify run`.
pub struct Ready {
    pub built: Built,
    pub env: Env,
}

pub fn ready(shape: Shape, scale: f64) -> Ready {
    let built = build(shape, scale);
    let env = built.env();
    record_state(&env, &built.shape);
    apply_change(&env, &built.shape, scale, "A");
    Ready { built, env }
}
