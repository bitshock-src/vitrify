//! Failures to units, deterministically: a failing row goes to the units
//! whose Verification tables list it; a failing command goes to the owners
//! of the files its output names and, for a pre-written test, to the units
//! whose rows name it. Of those, the units changed in this run are kept
//! when there are any. What nothing places is left to the judge.
//!
//! Output names a file as a row does (`hash::names_file`: the repository
//! path, or its tail after a `/`, with a `::` suffix ignored), or by an
//! absolute path inside the test checkout, which is cut back to the
//! repository path first.

use std::collections::BTreeSet;

use crate::hash;
use crate::spec::{Repo, Sdd};

/// A unit named with its SDD: `(slug, unit id)`.
pub type UnitKey = (String, String);

/// One failing step of a pass.
#[derive(Debug, Clone, Copy)]
pub struct Failed<'a> {
    /// The step's index among the pass's steps.
    pub step: usize,
    /// For a row: the ids of the units (of the failing SDD) whose
    /// Verification tables list it. `None` for Bootstrap, Build, Lint and
    /// Test.
    pub row_units: Option<&'a [String]>,
    /// What the step printed: its kept tail.
    pub output: &'a str,
}

/// A failing step placed on units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub step: usize,
    /// Sorted, each once.
    pub units: Vec<UnitKey>,
    /// Placed on more than one unit, or on a unit other than the one whose
    /// row failed.
    pub across: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attributed {
    pub placed: Vec<Placed>,
    /// The steps nothing places, in step order.
    pub unplaced: Vec<usize>,
}

/// Places the failing steps of a pass of SDD `sdd`. `checkout` lists the
/// absolute paths of the test checkout (as given and as resolved, say),
/// whose prefix is cut from output paths; `changed` holds the units whose
/// code changed in this run.
pub fn attribute(
    repo: &Repo,
    sdd: &str,
    failed: &[Failed<'_>],
    checkout: &[&str],
    changed: &BTreeSet<UnitKey>,
) -> Attributed {
    let files = Files::of(repo);
    let mut out = Attributed::default();
    for f in failed {
        let found: BTreeSet<UnitKey> = match f.row_units {
            Some(units) => units.iter().map(|u| (sdd.to_string(), u.clone())).collect(),
            None => files.named(&relative(f.output, checkout)),
        };
        let kept: BTreeSet<UnitKey> = if found.iter().any(|u| changed.contains(u)) {
            found.into_iter().filter(|u| changed.contains(u)).collect()
        } else {
            found
        };
        if kept.is_empty() {
            out.unplaced.push(f.step);
            continue;
        }
        // a row's units are the ones whose tables list it, so a failure is
        // placed on a unit other than its row's only by a command
        out.placed.push(Placed {
            step: f.step,
            across: kept.len() > 1,
            units: kept.into_iter().collect(),
        });
    }
    out
}

/// `text` with every absolute path inside the test checkout made
/// repository-relative. The longest prefix goes first, so a resolved path
/// that contains the given one (`/private/var/…` holds `/var/…`) is cut
/// whole.
pub fn relative(text: &str, checkout: &[&str]) -> String {
    let mut prefixes: Vec<String> = checkout
        .iter()
        .map(|p| p.trim_end_matches('/'))
        .filter(|p| !p.is_empty())
        .map(|p| format!("{p}/"))
        .collect();
    prefixes.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut out = text.to_string();
    for p in &prefixes {
        out = out.replace(p.as_str(), "");
    }
    out
}

/// The files output can name: every path a unit owns, and every
/// pre-written test, with who answers for it.
struct Files<'r> {
    /// (path, its owner)
    owned: Vec<(String, UnitKey)>,
    /// (SDD, pre-written test)
    prewritten: Vec<(&'r Sdd, &'r str)>,
}

impl<'r> Files<'r> {
    fn of(repo: &'r Repo) -> Files<'r> {
        let mut owned = Vec::new();
        for sdd in &repo.sdds {
            for unit in &sdd.units {
                let key = (sdd.slug.clone(), unit.id.clone());
                let mut paths: BTreeSet<String> = BTreeSet::new();
                for glob in &unit.owns {
                    // a literal path names its file even before it exists
                    if glob.is_literal() {
                        paths.insert(glob.as_str().to_string());
                    }
                    paths.extend(glob.select(&repo.tree).map(|e| e.path.clone()));
                }
                owned.extend(paths.into_iter().map(|p| (p, key.clone())));
            }
        }
        let prewritten = repo
            .sdds
            .iter()
            .flat_map(|s| s.prewritten_tests.iter().map(move |t| (s, t.as_str())))
            .collect();
        Files { owned, prewritten }
    }

    fn named(&self, text: &str) -> BTreeSet<UnitKey> {
        let mut units = BTreeSet::new();
        let owned = hash::named_files(text, self.owned.iter().map(|(p, _)| p.as_str()));
        for path in owned {
            units.extend(
                self.owned
                    .iter()
                    .filter(|(p, _)| p == path)
                    .map(|(_, k)| k.clone()),
            );
        }
        for (sdd, test) in &self.prewritten {
            if !hash::names_file(text, test) {
                continue;
            }
            for unit in &sdd.units {
                if hash::named_tests(sdd, unit).contains(test) {
                    units.insert((sdd.slug.clone(), unit.id.clone()));
                }
            }
        }
        units
    }
}
