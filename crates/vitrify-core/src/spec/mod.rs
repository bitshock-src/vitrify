//! The SDD schema 4.0 model: discovery, front matter, SDDs, units, contracts,
//! decisions and TDDs.
//!
//! [`discover`] reads one tree: every tracked `sdd.md` whose front matter has
//! `sdd:` and `schema_version:` is an SDD, and its directory is its bundle
//! (`units/U-###-<name>.md`, `contracts/C-###-<name>.md`, `decisions.md`,
//! `state.json`), plus the TDD its `tdd:` names. Contents are read through
//! the caller's [`ObjectLoader`] in two batches: every candidate `sdd.md`,
//! then every bundle file, TDD and `state.json` at once.
//!
//! Parsing never fails the repository on one bad file. Each problem is a
//! [`Diagnostic`] (path, line, message), kept on the SDD it belongs to or on
//! the [`Repo`], for lint to report. An SDD whose `schema_version` is not
//! `4.0` is recorded with its front matter and no bundle, so lint and run can
//! refuse it by name.

mod contract;
mod decisions;
mod sdd;
mod tdd;
pub mod text;
mod unit;

pub use contract::{Contract, Producer};
pub use decisions::{Decisions, Entry, EntryType};
pub use sdd::{Commands, Sdd, SddStatus, global_region};
pub use tdd::{Tdd, TddStatus};
pub use unit::{ContractRef, Covers, Marker, Requirement, Row, Unit};

use std::collections::{BTreeMap, BTreeSet};

use crate::glob::Glob;
use crate::state::State;
use crate::tree::{EntryKind, LoadError, ObjectLoader, Tree};

/// The schema version this crate reads.
pub const SCHEMA_VERSION: &str = "4.0";

/// A tracked file: its repository path and git blob id.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileRef {
    /// Repository-relative path.
    pub path: String,
    /// Git blob id, lowercase hex.
    pub oid: String,
}

/// A problem in one file, for lint to report as an L1 finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct Diagnostic {
    /// The file's repository path.
    pub path: String,
    /// The 1-based line, where one applies.
    pub line: Option<usize>,
    /// What is wrong, as a sentence fragment.
    pub message: String,
}

impl Diagnostic {
    pub(crate) fn new(path: &str, line: Option<usize>, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            path: path.to_string(),
            line,
            message: message.into(),
        }
    }
}

/// Every SDD of one tree, the TDDs they name, and the tree itself.
#[derive(Debug, Clone)]
pub struct Repo {
    /// The tree the model was read from.
    pub tree: Tree,
    /// The SDDs, sorted by slug, then by directory.
    pub sdds: Vec<Sdd>,
    /// The TDDs the SDDs name that exist in the tree, by repository path.
    pub tdds: BTreeMap<String, Tdd>,
    /// Problems that belong to no one SDD: TDD files, a slug two SDDs share.
    pub diagnostics: Vec<Diagnostic>,
    index: BTreeMap<String, usize>,
}

impl Repo {
    /// A repository with no SDD in it.
    pub fn empty() -> Repo {
        Repo {
            tree: Tree::default(),
            sdds: Vec::new(),
            tdds: BTreeMap::new(),
            diagnostics: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    /// The SDD with this slug (the first, when two share it).
    pub fn sdd(&self, slug: &str) -> Option<&Sdd> {
        self.index.get(slug).map(|&i| &self.sdds[i])
    }

    /// The contract a `consumes` entry of a unit of `from` names: its own
    /// SDD's for `C-###`, another's for `<slug>:C-###`. `None` when the SDD or
    /// the contract does not exist.
    pub fn contract<'a>(&'a self, from: &'a Sdd, r: &ContractRef) -> Option<&'a Contract> {
        let owner = match &r.sdd {
            None => from,
            Some(slug) => self.sdd(slug)?,
        };
        owner.contract(&r.id)
    }

    /// The TDD an SDD names, when it exists in the tree.
    pub fn tdd(&self, sdd: &Sdd) -> Option<&Tdd> {
        self.tdds.get(sdd.tdd_path.as_deref()?)
    }

    /// Every slug, sorted, each once.
    pub fn slugs(&self) -> Vec<&str> {
        self.index.keys().map(String::as_str).collect()
    }
}

/// `<prefix>-` and at least three digits.
pub(crate) fn is_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .and_then(|r| r.strip_prefix('-'))
        .is_some_and(|d| d.len() >= 3 && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Joins a directory and a relative path, resolving `.` and `..`. `None`
/// when the path leaves the repository or is absolute.
pub(crate) fn resolve(dir: &str, rel: &str) -> Option<String> {
    if rel.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `dir/name`, or `name` for the root directory.
pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Parses each glob of a list, reporting the refused ones.
pub(crate) fn globs(
    items: &[String],
    key: &str,
    path: &str,
    line: Option<usize>,
    out: &mut Vec<Diagnostic>,
) -> Vec<Glob> {
    items
        .iter()
        .filter_map(|s| match Glob::new(s) {
            Ok(g) => Some(g),
            Err(e) => {
                out.push(Diagnostic::new(path, line, format!("`{key}`: {e}")));
                None
            }
        })
        .collect()
}

fn utf8(bytes: Option<Vec<u8>>, path: &str, out: &mut Vec<Diagnostic>) -> Option<String> {
    match bytes {
        None => {
            out.push(Diagnostic::new(
                path,
                None,
                "the repository has no object for this file",
            ));
            None
        }
        Some(b) => match String::from_utf8(b) {
            Ok(s) => Some(s),
            Err(_) => {
                out.push(Diagnostic::new(path, None, "the file is not UTF-8"));
                None
            }
        },
    }
}

/// Reads every SDD of `tree`, in two loader batches.
pub fn discover(tree: Tree, loader: &mut dyn ObjectLoader) -> Result<Repo, LoadError> {
    // batch 1: every candidate sdd.md
    let candidates: Vec<(String, String)> = tree
        .entries()
        .iter()
        .filter(|e| {
            e.kind == EntryKind::Blob && (e.path == "sdd.md" || e.path.ends_with("/sdd.md"))
        })
        .map(|e| (e.path.clone(), e.oid.clone()))
        .collect();
    let oids: Vec<String> = candidates.iter().map(|(_, o)| o.clone()).collect();
    let contents = if oids.is_empty() {
        Vec::new()
    } else {
        loader.load(&oids)?
    };

    let mut sdds: Vec<Sdd> = Vec::new();
    for ((path, oid), bytes) in candidates.into_iter().zip(contents) {
        let Some(text) = bytes.and_then(|b| String::from_utf8(b).ok()) else {
            continue;
        };
        if let Some(s) = sdd::parse(FileRef { path, oid }, &text) {
            sdds.push(s);
        }
    }

    // batch 2: every bundle file, TDD and state.json
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut bundle: Vec<Vec<FileRef>> = Vec::new();
    for s in &mut sdds {
        let mut files = Vec::new();
        if s.is_supported() {
            let units = join(&s.dir, "units");
            let contracts = join(&s.dir, "contracts");
            let singles = [join(&s.dir, "decisions.md"), join(&s.dir, "state.json")];
            let entries = tree
                .under(&units)
                .iter()
                .chain(tree.under(&contracts))
                .chain(singles.iter().filter_map(|p| tree.get(p)));
            for e in entries {
                if e.kind != EntryKind::Blob {
                    s.diagnostics.push(Diagnostic::new(
                        &e.path,
                        None,
                        "a bundle file must be a regular file",
                    ));
                    continue;
                }
                wanted.insert(e.oid.clone());
                files.push(FileRef {
                    path: e.path.clone(),
                    oid: e.oid.clone(),
                });
            }
        }
        bundle.push(files);
    }
    let mut tdd_files: BTreeMap<String, String> = BTreeMap::new();
    for s in &sdds {
        if let Some(p) = &s.tdd_path
            && let Some(e) = tree.get(p)
            && e.kind == EntryKind::Blob
        {
            tdd_files.insert(p.clone(), e.oid.clone());
            wanted.insert(e.oid.clone());
        }
    }
    let oids: Vec<String> = wanted.into_iter().collect();
    let contents = if oids.is_empty() {
        Vec::new()
    } else {
        loader.load(&oids)?
    };
    let mut blobs: BTreeMap<String, Option<Vec<u8>>> = oids.into_iter().zip(contents).collect();
    let mut take = |oid: &str| blobs.get_mut(oid).and_then(|b| b.clone());

    let mut diagnostics = Vec::new();
    let mut tdds = BTreeMap::new();
    for (path, oid) in tdd_files {
        if let Some(text) = utf8(take(&oid), &path, &mut diagnostics) {
            let t = tdd::parse(
                FileRef {
                    path: path.clone(),
                    oid,
                },
                &text,
                &mut diagnostics,
            );
            tdds.insert(path, t);
        }
    }

    for (s, files) in sdds.iter_mut().zip(bundle) {
        let mut out = std::mem::take(&mut s.diagnostics);
        for f in files {
            let Some(text) = utf8(take(&f.oid), &f.path, &mut out) else {
                continue;
            };
            let rel = f.path[s.dir.len()..].trim_start_matches('/').to_string();
            if rel == "decisions.md" {
                s.decisions = Some(decisions::parse(f, &text, &mut out));
            } else if rel == "state.json" {
                match State::parse(&text) {
                    Ok(st) => s.state = Some(st),
                    Err(e) => out.push(Diagnostic::new(
                        &f.path,
                        e.line,
                        if e.message.starts_with("`state.json`") {
                            e.message
                        } else {
                            format!("state.json: {}", e.message)
                        },
                    )),
                }
                s.state_file = Some(f);
            } else if let Some(name) = rel.strip_prefix("units/") {
                if let Some(u) = unit::parse(f, name, &text, &mut out) {
                    s.units.push(u);
                }
            } else if let Some(name) = rel.strip_prefix("contracts/")
                && let Some(c) = contract::parse(f, name, &text, &mut out)
            {
                s.contracts.push(c);
            }
        }
        s.units.sort_by(|a, b| a.id.cmp(&b.id));
        s.contracts.sort_by(|a, b| a.id.cmp(&b.id));
        for (what, ids) in [
            (
                "unit",
                s.units
                    .iter()
                    .map(|u| (&u.id, &u.file.path))
                    .collect::<Vec<_>>(),
            ),
            (
                "contract",
                s.contracts.iter().map(|c| (&c.id, &c.file.path)).collect(),
            ),
        ] {
            for w in ids.windows(2) {
                if w[0].0 == w[1].0 {
                    out.push(Diagnostic::new(
                        w[1].1,
                        None,
                        format!("{what} {} is also defined in {}", w[1].0, w[0].1),
                    ));
                }
            }
        }
        s.diagnostics = out;
        s.prewritten_tests = prewritten(&tree, s);
    }

    sdds.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.dir.cmp(&b.dir)));
    let mut index = BTreeMap::new();
    for (i, s) in sdds.iter().enumerate() {
        if let Some(&first) = index.get(&s.slug) {
            let first: &Sdd = &sdds[first];
            diagnostics.push(Diagnostic::new(
                &s.file.path,
                None,
                format!("slug `{}` is also the slug of {}", s.slug, first.file.path),
            ));
        } else {
            index.insert(s.slug.clone(), i);
        }
    }
    Ok(Repo {
        tree,
        sdds,
        tdds,
        diagnostics,
        index,
    })
}

/// The SDD's pre-written tests: tracked files its `tests:` globs match that
/// no unit of the SDD owns, sorted.
fn prewritten(tree: &Tree, s: &Sdd) -> Vec<String> {
    let mut out = BTreeSet::new();
    for g in &s.tests {
        for e in tree.at_or_under(g.literal_prefix()) {
            if g.matches(&e.path)
                && !s
                    .units
                    .iter()
                    .any(|u| u.owns.iter().any(|o| o.matches(&e.path)))
            {
                out.insert(e.path.clone());
            }
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_have_three_or_more_digits() {
        assert!(is_id("U-001", "U"));
        assert!(is_id("C-1234", "C"));
        assert!(!is_id("U-01", "U"));
        assert!(!is_id("U-00a", "U"));
        assert!(!is_id("C-001", "U"));
    }

    #[test]
    fn resolves_relative_paths() {
        assert_eq!(
            resolve("specs/calc", "../../docs/tdd/calc.md").as_deref(),
            Some("docs/tdd/calc.md")
        );
        assert_eq!(
            resolve("specs/calc", "./tdd.md").as_deref(),
            Some("specs/calc/tdd.md")
        );
        assert_eq!(resolve("", "docs/x.md").as_deref(), Some("docs/x.md"));
        assert_eq!(resolve("specs", "../../x.md"), None);
        assert_eq!(resolve("specs", "/x.md"), None);
    }
}
