//! Reading sets, traces, code hashes and test keys, computed from git object
//! ids.
//!
//! # Reading set
//!
//! A unit's reading set is, in order: the global region of its `sdd.md`
//! (see [`crate::spec::global_region`]), the unit file, then the file of
//! each contract its `consumes` names, in `consumes` order (an entry that
//! resolves to no contract is left out). [`ReadingSet::render`] writes each
//! part as the line `==> <path> <==`, then the part's text, which ends in a
//! newline, with one empty line between parts:
//!
//! ```text
//! ==> specs/calc/sdd.md <==
//! ## Ground Rules
//! …
//! ==> specs/calc/units/U-001-errors.md <==
//! ---
//! …
//! ```
//!
//! Its size is the byte length of that rendering, measured against the
//! budget the caller passes.
//!
//! # Trace
//!
//! A unit's trace maps keys to git blob ids:
//!
//! | Key | Blob |
//! |---|---|
//! | `sdd.md` | the `sdd.md` the global region was read from |
//! | `unit` | the unit file |
//! | `C-###` | a consumed contract of the unit's own SDD |
//! | `<slug>:C-###` | a consumed contract of SDD `<slug>` |
//! | `<path>` | each pre-written test a Verification row names |
//!
//! A recorded trace matches the current one when every key has the same blob
//! id and no key was added or removed, except that for `sdd.md` only the
//! global region's text is compared, so an edit elsewhere in `sdd.md` changes
//! nothing; that needs the recorded blob, loaded through [`GlobalRegions`]. A
//! recorded `sdd.md` blob missing from the repository counts as changed.
//!
//! # Rows that name files
//!
//! A command or a failure output names a file when one of its words is the
//! file's repository path, or the tail of that path after a `/`. Words are
//! split at whitespace and at the characters ``' " ` ; | & ( ) < > = , :``,
//! so a `::test_name` or `:12:` suffix falls away and a leading `./` is
//! dropped: `pytest tests/test_bundle.py::test_load`, run under
//! `uv run --directory eval/judge`, names `eval/judge/tests/test_bundle.py`.
//!
//! # Hashes
//!
//! H is SHA-256, recorded as the first 12 lowercase hex characters of the
//! digest. Every record below ends in a line feed (`\n`, 0x0A); fields within
//! a record are separated by one NUL byte (`\0`, 0x00); strings are their
//! UTF-8 bytes as written; sorting is by byte order.
//!
//! **Code hash** of a unit: H over one record `<path>\0<object id>\n` for
//! each tracked path its `owns` globs match, sorted by path, each path once.
//! A unit that owns no file hashes the empty input (`e3b0c44298fc`).
//!
//! **Test key** of an SDD: H over, in order,
//!
//! 1. the line `vitrify-test 3\n`;
//! 2. for the SDD and each of its upstream SDDs, sorted by slug, four
//!    records `command\0<slug>\0<step>\0<command>\n`, one per step in the
//!    order `bootstrap`, `build`, `lint`, `test`, the command as written
//!    (`none` included; a missing key is the empty string);
//! 3. one record `row\0<unit id>\0<command>\n` per distinct
//!    `(unit id, command)` pair of the SDD's Verification rows, sorted;
//! 4. one record `input\0<path>\0<object id>\n` per input path, sorted by
//!    path, each path once; the object id is `-` for an input glob without
//!    wildcards that matches no tracked path, written as the glob with its
//!    trailing `/` dropped.
//!
//! The inputs are the tracked paths matched by: the SDD's `scope_roots`; each
//! upstream SDD's `scope_roots`, less the paths its `tests` match; and the
//! SDD's `inputs`, or, when `inputs` is absent, every tracked path outside
//! every SDD's scope roots and directory. No SDD's `state.json` is ever an
//! input.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use sha2::{Digest, Sha256};

use crate::glob::Glob;
use crate::graph::Graph;
use crate::spec::{Repo, Sdd, Unit, global_region, join};
use crate::state::Trace;
use crate::tree::{LoadError, ObjectLoader, Tree, TreeEntry};

/// H: the first 12 hex characters of the SHA-256 of `bytes`.
pub fn h(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(12);
    for b in &digest[..6] {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// One part of a reading set.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Part {
    /// The file it was read from.
    pub path: String,
    /// The text: the global region for `sdd.md`, else the whole file.
    #[serde(skip)]
    pub text: String,
    /// The bytes this part adds to the rendering, header included.
    pub bytes: usize,
}

/// A unit's reading set.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReadingSet {
    /// The parts, in order.
    pub parts: Vec<Part>,
    /// The size of [`ReadingSet::render`].
    pub bytes: usize,
    /// The budget it was measured against.
    pub budget: usize,
}

impl ReadingSet {
    /// Every part headed by its path, as sessions receive it.
    pub fn render(&self) -> String {
        let mut s = String::with_capacity(self.bytes);
        for (i, p) in self.parts.iter().enumerate() {
            if i > 0 {
                s.push('\n');
            }
            push_part(&mut s, &p.path, &p.text);
        }
        s
    }

    /// Whether it is over its budget.
    pub fn over_budget(&self) -> bool {
        self.bytes > self.budget
    }

    /// The budget left, negative when over.
    pub fn headroom(&self) -> i64 {
        self.budget as i64 - self.bytes as i64
    }
}

fn push_part(s: &mut String, path: &str, text: &str) {
    s.push_str("==> ");
    s.push_str(path);
    s.push_str(" <==\n");
    s.push_str(text);
    if !text.ends_with('\n') {
        s.push('\n');
    }
}

/// The reading set of `unit` of `sdd`, measured against `budget` bytes.
pub fn reading_set(repo: &Repo, sdd: &Sdd, unit: &Unit, budget: usize) -> ReadingSet {
    let mut parts = vec![
        (sdd.file.path.clone(), sdd.global_region.clone()),
        (unit.file.path.clone(), unit.text.clone()),
    ];
    for r in &unit.consumes {
        if let Some(c) = repo.contract(sdd, r) {
            parts.push((c.file.path.clone(), c.text.clone()));
        }
    }
    let mut total = 0;
    let parts: Vec<Part> = parts
        .into_iter()
        .enumerate()
        .map(|(i, (path, text))| {
            let mut s = String::new();
            push_part(&mut s, &path, &text);
            let bytes = s.len() + usize::from(i > 0);
            total += bytes;
            Part { path, text, bytes }
        })
        .collect();
    ReadingSet {
        parts,
        bytes: total,
        budget,
    }
}

pub(crate) fn is_separator(c: char) -> bool {
    c.is_whitespace() || "'\"`;|&()<>=,:".contains(c)
}

/// Whether `text` (a command, or failure output) names the file at
/// repository path `path`: one of its words is the path or the tail of the
/// path after a `/`.
pub fn names_file(text: &str, path: &str) -> bool {
    text.split(is_separator).any(|w| word_names(w, path))
}

/// The paths of `candidates` that `text` names, in candidate order.
pub fn named_files<'a>(text: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let words: Vec<&str> = text.split(is_separator).filter(|w| !w.is_empty()).collect();
    candidates
        .into_iter()
        .filter(|p| words.iter().any(|w| word_names(w, p)))
        .collect()
}

pub(crate) fn word_names(word: &str, path: &str) -> bool {
    let mut w = word;
    while let Some(rest) = w.strip_prefix("./") {
        w = rest;
    }
    if w.is_empty() || w.ends_with('/') {
        return false;
    }
    w == path
        || (path.len() > w.len()
            && path.ends_with(w)
            && path.as_bytes()[path.len() - w.len() - 1] == b'/')
}

/// The pre-written tests of `sdd` that `unit`'s Verification rows name.
pub fn named_tests<'a>(sdd: &'a Sdd, unit: &Unit) -> Vec<&'a str> {
    let mut out: BTreeSet<&str> = BTreeSet::new();
    for row in &unit.rows {
        out.extend(named_files(
            &row.command,
            sdd.prewritten_tests.iter().map(String::as_str),
        ));
    }
    out.into_iter().collect()
}

/// The trace key of `sdd.md`.
pub const SDD_KEY: &str = "sdd.md";
/// The trace key of the unit file.
pub const UNIT_KEY: &str = "unit";

/// A unit's current trace.
pub fn trace(repo: &Repo, sdd: &Sdd, unit: &Unit) -> Trace {
    let mut t = Trace::new();
    t.insert(SDD_KEY.into(), sdd.file.oid.clone());
    t.insert(UNIT_KEY.into(), unit.file.oid.clone());
    for r in &unit.consumes {
        if let Some(c) = repo.contract(sdd, r) {
            t.insert(r.key(), c.file.oid.clone());
        }
    }
    for p in named_tests(sdd, unit) {
        if let Some(e) = repo.tree.get(p) {
            t.insert(p.to_string(), e.oid.clone());
        }
    }
    t
}

/// The global regions of recorded `sdd.md` blobs, by blob id; `None` for a
/// blob the repository does not have.
#[derive(Debug, Clone, Default)]
pub struct GlobalRegions(BTreeMap<String, Option<String>>);

impl GlobalRegions {
    /// Loads, in one batch, every recorded `sdd.md` blob of every SDD's
    /// `state.json` that differs from the SDD's current `sdd.md`.
    pub fn load(repo: &Repo, loader: &mut dyn ObjectLoader) -> Result<GlobalRegions, LoadError> {
        let mut oids = BTreeSet::new();
        for sdd in &repo.sdds {
            for rec in sdd.state.iter().flat_map(|s| s.units.values()) {
                if let Some(oid) = rec.trace.as_ref().and_then(|t| t.get(SDD_KEY))
                    && *oid != sdd.file.oid
                {
                    oids.insert(oid.clone());
                }
            }
        }
        let oids: Vec<String> = oids.into_iter().collect();
        if oids.is_empty() {
            return Ok(GlobalRegions::default());
        }
        let blobs = loader.load(&oids)?;
        Ok(GlobalRegions(
            oids.into_iter()
                .zip(blobs)
                .map(|(o, b)| {
                    (
                        o,
                        b.and_then(|b| String::from_utf8(b).ok())
                            .map(|t| global_region(&t)),
                    )
                })
                .collect(),
        ))
    }

    /// Records the `sdd.md` text a blob id holds.
    pub fn insert(&mut self, oid: impl Into<String>, sdd_md: &str) {
        self.0.insert(oid.into(), Some(global_region(sdd_md)));
    }

    /// The global region of a recorded blob, when it was loaded and exists.
    pub fn get(&self, oid: &str) -> Option<&str> {
        self.0.get(oid).and_then(|r| r.as_deref())
    }
}

/// How one trace entry differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    /// Recorded and current, with different content.
    Changed,
    /// Current only.
    Added,
    /// Recorded only.
    Removed,
}

/// One trace entry that does not match.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct TraceChange {
    /// The trace key.
    pub key: String,
    /// How it differs.
    pub change: Change,
}

impl fmt::Display for TraceChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.change {
            Change::Changed => "changed",
            Change::Added => "added",
            Change::Removed => "removed",
        };
        write!(f, "{} {what}", self.key)
    }
}

/// The entries in which a recorded trace differs from the current one, in
/// key order; empty when it matches. `current_global` is the current global
/// region of the unit's SDD.
pub fn trace_changes(
    recorded: &Trace,
    current: &Trace,
    current_global: &str,
    regions: &GlobalRegions,
) -> Vec<TraceChange> {
    let mut out = Vec::new();
    for (k, now) in current {
        match recorded.get(k) {
            None => out.push(TraceChange {
                key: k.clone(),
                change: Change::Added,
            }),
            Some(was) if was == now => {}
            Some(was) => {
                let same = k == SDD_KEY && regions.get(was) == Some(current_global);
                if !same {
                    out.push(TraceChange {
                        key: k.clone(),
                        change: Change::Changed,
                    });
                }
            }
        }
    }
    for k in recorded.keys().filter(|k| !current.contains_key(*k)) {
        out.push(TraceChange {
            key: k.clone(),
            change: Change::Removed,
        });
    }
    out.sort();
    out
}

/// The tracked files `globs` match, in path order, each once.
pub fn matched<'t>(tree: &'t Tree, globs: &[Glob]) -> Vec<&'t TreeEntry> {
    let mut v: Vec<&TreeEntry> = globs.iter().flat_map(|g| g.select(tree)).collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v.dedup_by(|a, b| a.path == b.path);
    v
}

/// The bytes the code hash of a unit is taken over.
pub fn code_hash_input(tree: &Tree, unit: &Unit) -> Vec<u8> {
    let mut out = Vec::new();
    for e in matched(tree, &unit.owns) {
        out.extend_from_slice(e.path.as_bytes());
        out.push(0);
        out.extend_from_slice(e.oid.as_bytes());
        out.push(b'\n');
    }
    out
}

/// A unit's code hash.
pub fn code_hash(tree: &Tree, unit: &Unit) -> String {
    h(&code_hash_input(tree, unit))
}

/// The paths of the default `inputs`: tracked paths outside
/// every SDD's scope roots and directory. Shared by every SDD without
/// `inputs`, so computed once.
#[derive(Debug, Clone)]
pub struct DefaultInputs(Vec<usize>);

impl DefaultInputs {
    /// Computes the default inputs of a repository.
    pub fn new(repo: &Repo) -> DefaultInputs {
        let tree = &repo.tree;
        let entries = tree.entries();
        let mut excluded = vec![false; entries.len()];
        let mut mark = |range: std::ops::Range<usize>, glob: Option<&Glob>| {
            for i in range {
                if glob.is_none_or(|g| g.matches(&entries[i].path)) {
                    excluded[i] = true;
                }
            }
        };
        for sdd in &repo.sdds {
            for g in &sdd.scope_roots {
                let p = g.literal_prefix();
                if let Ok(i) = entries.binary_search_by(|e| e.path.as_str().cmp(p)) {
                    mark(i..i + 1, Some(g));
                }
                mark(tree.under_range(p), (!g.is_literal()).then_some(g));
            }
            if sdd.dir.is_empty() {
                mark(0..entries.len(), None);
            } else {
                mark(tree.under_range(&sdd.dir), None);
            }
        }
        DefaultInputs((0..entries.len()).filter(|&i| !excluded[i]).collect())
    }
}

/// Every input path of the SDD's test key with its object id (`None` for an
/// absent literal input), sorted by path, as [`test_key_input`] serializes
/// them.
pub fn test_inputs<'a>(
    repo: &'a Repo,
    graph: &Graph,
    sdd: &Sdd,
    defaults: &DefaultInputs,
) -> Vec<(String, Option<&'a str>)> {
    let tree = &repo.tree;
    let mut out: BTreeMap<String, Option<&'a str>> = BTreeMap::new();
    let add = |globs: &[Glob], except: &[Glob], out: &mut BTreeMap<String, Option<&'a str>>| {
        for g in globs {
            let mut any = false;
            for e in g.select(tree) {
                any = true;
                if !except.iter().any(|x| x.matches(&e.path)) {
                    out.insert(e.path.clone(), Some(e.oid.as_str()));
                }
            }
            if !any && g.is_literal() {
                out.entry(g.as_str().trim_end_matches('/').to_string())
                    .or_insert(None);
            }
        }
    };
    add(&sdd.scope_roots, &[], &mut out);
    for up in graph.upstream(&sdd.slug) {
        if let Some(u) = repo.sdd(up) {
            add(&u.scope_roots, &u.tests, &mut out);
        }
    }
    match &sdd.inputs {
        Some(globs) => add(globs, &[], &mut out),
        None => {
            for &i in &defaults.0 {
                let e = &tree.entries()[i];
                out.insert(e.path.clone(), Some(e.oid.as_str()));
            }
        }
    }
    for s in &repo.sdds {
        out.remove(&join(&s.dir, "state.json"));
    }
    out.into_iter().collect()
}

/// The bytes the test key of an SDD is taken over.
pub fn test_key_input(repo: &Repo, graph: &Graph, sdd: &Sdd, defaults: &DefaultInputs) -> Vec<u8> {
    let mut out: Vec<u8> = b"vitrify-test 3\n".to_vec();
    let mut record = |fields: &[&str]| {
        for (i, f) in fields.iter().enumerate() {
            if i > 0 {
                out.push(0);
            }
            out.extend_from_slice(f.as_bytes());
        }
        out.push(b'\n');
    };
    let mut slugs: Vec<&str> = graph.upstream(&sdd.slug);
    slugs.push(&sdd.slug);
    slugs.sort_unstable();
    slugs.dedup();
    for slug in slugs {
        let Some(s) = (if slug == sdd.slug {
            Some(sdd)
        } else {
            repo.sdd(slug)
        }) else {
            continue;
        };
        for step in crate::spec::Commands::STEPS {
            record(&["command", slug, step, s.commands.get(step).unwrap_or("")]);
        }
    }
    let rows: BTreeSet<(&str, &str)> = sdd
        .units
        .iter()
        .flat_map(|u| {
            u.rows
                .iter()
                .map(move |r| (u.id.as_str(), r.command.as_str()))
        })
        .collect();
    for (unit, command) in rows {
        record(&["row", unit, command]);
    }
    for (path, oid) in test_inputs(repo, graph, sdd, defaults) {
        record(&["input", &path, oid.unwrap_or("-")]);
    }
    out
}

/// An SDD's test key.
pub fn test_key(repo: &Repo, graph: &Graph, sdd: &Sdd, defaults: &DefaultInputs) -> String {
    h(&test_key_input(repo, graph, sdd, defaults))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h_is_the_sha256_prefix() {
        assert_eq!(h(b""), "e3b0c44298fc");
        assert_eq!(h(b"abc"), "ba7816bf8f01");
    }

    #[test]
    fn rows_name_files_by_path_or_tail() {
        let p = "eval/judge/tests/test_bundle.py";
        assert!(names_file(
            "uv run --directory eval/judge pytest tests/test_bundle.py::test_load",
            p
        ));
        assert!(names_file("pytest eval/judge/tests/test_bundle.py", p));
        assert!(names_file("pytest ./tests/test_bundle.py", p));
        assert!(names_file("pytest test_bundle.py", p));
        assert!(names_file("FILE=tests/test_bundle.py make", p));
        assert!(names_file("  File \"tests/test_bundle.py\", line 3", p));
        assert!(names_file("tests/test_bundle.py:12: AssertionError", p));
        assert!(!names_file("pytest tests/test_bundle.pyc", p));
        assert!(!names_file("pytest xtests/test_bundle.py", p));
        assert!(!names_file("pytest tests/", p));
        assert!(!names_file("python3 -m unittest tests.test_bundle", p));
        assert_eq!(
            named_files(
                "SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_cli.py",
                ["tests/test_cli.py", "tests/test_errors.py"]
            ),
            vec!["tests/test_cli.py"]
        );
    }

    fn tr(pairs: &[(&str, &str)]) -> Trace {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn trace_changes_name_each_entry() {
        let recorded = tr(&[
            ("sdd.md", "s1"),
            ("unit", "u1"),
            ("C-001", "c1"),
            ("C-002", "c2"),
        ]);
        let current = tr(&[
            ("sdd.md", "s1"),
            ("unit", "u2"),
            ("C-001", "c1"),
            ("p:C-004", "c4"),
        ]);
        let got: Vec<String> = trace_changes(&recorded, &current, "", &GlobalRegions::default())
            .iter()
            .map(|c| c.to_string())
            .collect();
        assert_eq!(got, vec!["C-002 removed", "p:C-004 added", "unit changed"]);
        assert!(trace_changes(&current, &current, "", &GlobalRegions::default()).is_empty());
    }

    #[test]
    fn only_the_global_region_of_sdd_md_counts() {
        let old = "---\nsdd: a\nschema_version: 4.0\n---\n## Overview\nold\n## Ground Rules\n- g\n## Technology Decisions\n- t\n";
        let new_elsewhere = "---\nsdd: a\nschema_version: 4.0\ntitle: x\n---\n## Overview\nnew\n## Ground Rules\n- g\n## Technology Decisions\n- t\n";
        let new_global = "---\nsdd: a\nschema_version: 4.0\n---\n## Overview\nold\n## Ground Rules\n- g2\n## Technology Decisions\n- t\n";
        let mut regions = GlobalRegions::default();
        regions.insert("old", old);
        let recorded = tr(&[("sdd.md", "old")]);
        let current = tr(&[("sdd.md", "new")]);
        assert!(
            trace_changes(&recorded, &current, &global_region(new_elsewhere), &regions).is_empty()
        );
        let changed = trace_changes(&recorded, &current, &global_region(new_global), &regions);
        assert_eq!(changed[0].to_string(), "sdd.md changed");
        // a recorded blob the repository does not have counts as changed
        let missing = tr(&[("sdd.md", "gone")]);
        assert_eq!(
            trace_changes(&missing, &current, &global_region(old), &regions).len(),
            1
        );
    }
}
