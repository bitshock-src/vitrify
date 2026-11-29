//! The input of every computation in this crate: one tree's tracked files,
//! listed with their git object ids, and a caller-supplied loader that reads
//! object contents in batches.
//!
//! The listing may come from a commit or from the working tree through a
//! temporary index; nothing here depends on which. Object ids are lowercase
//! hex strings (SHA-1 or SHA-256 repositories alike).

use std::collections::BTreeMap;
use std::ops::Range;

/// What a tracked path is in git.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// A regular or executable file.
    Blob,
    /// A symbolic link; its object is the blob of the link's target text.
    Symlink,
    /// A submodule; its object id is a commit.
    Gitlink,
}

/// One tracked path of a tree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TreeEntry {
    /// Repository-relative path, `/`-separated, without a leading `/`.
    pub path: String,
    /// The git object id, lowercase hex.
    pub oid: String,
    /// What the path is.
    pub kind: EntryKind,
}

impl TreeEntry {
    /// An entry of the given kind.
    pub fn new(path: impl Into<String>, oid: impl Into<String>, kind: EntryKind) -> TreeEntry {
        TreeEntry {
            path: path.into(),
            oid: oid.into(),
            kind,
        }
    }
}

/// The tracked files of one tree, sorted by path in byte order, so every
/// directory's contents form one contiguous range found by binary search.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    entries: Vec<TreeEntry>,
}

impl Tree {
    /// A tree from its entries in any order. A path listed twice keeps its
    /// last entry.
    pub fn new(mut entries: Vec<TreeEntry>) -> Tree {
        entries.reverse();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries.dedup_by(|a, b| a.path == b.path);
        Tree { entries }
    }

    /// Every entry, sorted by path.
    pub fn entries(&self) -> &[TreeEntry] {
        &self.entries
    }

    /// The entry at exactly `path`.
    pub fn get(&self, path: &str) -> Option<&TreeEntry> {
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(path))
            .ok()
            .map(|i| &self.entries[i])
    }

    /// The entries strictly under directory `dir` (`dir` without a trailing
    /// `/`; the empty string is the whole tree).
    pub fn under(&self, dir: &str) -> &[TreeEntry] {
        &self.entries[self.under_range(dir)]
    }

    /// The entry at `prefix` itself and every entry under `prefix` as a
    /// directory: the paths a literal glob can match.
    pub fn at_or_under(&self, prefix: &str) -> impl Iterator<Item = &TreeEntry> {
        self.get(prefix).into_iter().chain(self.under(prefix))
    }

    /// The index range of the entries under `dir`.
    pub(crate) fn under_range(&self, dir: &str) -> Range<usize> {
        if dir.is_empty() {
            return 0..self.entries.len();
        }
        let lo = format!("{dir}/");
        // '0' is the byte after '/', so "<dir>0" bounds every "<dir>/…" path
        let hi = format!("{dir}0");
        let start = self
            .entries
            .partition_point(|e| e.path.as_str() < lo.as_str());
        let end = self
            .entries
            .partition_point(|e| e.path.as_str() < hi.as_str());
        start..end.max(start)
    }
}

/// A failure of the caller's object loader, such as a `git cat-file`
/// process that died.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LoadError(pub String);

/// Reads object contents for this crate, in batches.
///
/// The CLI implements it with one `git cat-file --batch` process; tests with
/// [`MemoryLoader`]. Discovery calls it twice per repository: once for every
/// candidate `sdd.md`, once for every bundle file, TDD and `state.json`.
pub trait ObjectLoader {
    /// The contents of each object, in the order asked; `None` for an object
    /// the repository does not have.
    fn load(&mut self, oids: &[String]) -> Result<Vec<Option<Vec<u8>>>, LoadError>;
}

/// An in-memory [`ObjectLoader`], keyed by object id; it counts the batches
/// it served.
#[derive(Debug, Clone, Default)]
pub struct MemoryLoader {
    /// Object contents by id.
    pub objects: BTreeMap<String, Vec<u8>>,
    /// How many times [`ObjectLoader::load`] was called.
    pub batches: usize,
}

impl MemoryLoader {
    /// Adds an object.
    pub fn insert(&mut self, oid: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.objects.insert(oid.into(), bytes.into());
    }
}

impl ObjectLoader for MemoryLoader {
    fn load(&mut self, oids: &[String]) -> Result<Vec<Option<Vec<u8>>>, LoadError> {
        self.batches += 1;
        Ok(oids.iter().map(|o| self.objects.get(o).cloned()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(paths: &[&str]) -> Tree {
        Tree::new(
            paths
                .iter()
                .map(|p| TreeEntry::new(*p, "0", EntryKind::Blob))
                .collect(),
        )
    }

    fn paths(es: &[TreeEntry]) -> Vec<&str> {
        es.iter().map(|e| e.path.as_str()).collect()
    }

    #[test]
    fn under_is_one_contiguous_range() {
        let t = tree(&["a-b", "a/x", "a/y/z", "a0", "a", "b/c", "a.txt"]);
        assert_eq!(paths(t.under("a")), vec!["a/x", "a/y/z"]);
        assert_eq!(paths(t.under("a/y")), vec!["a/y/z"]);
        assert!(t.under("c").is_empty());
        assert_eq!(t.under("").len(), 7);
        let at: Vec<&str> = t.at_or_under("a").map(|e| e.path.as_str()).collect();
        assert_eq!(at, vec!["a", "a/x", "a/y/z"]);
    }

    #[test]
    fn a_path_listed_twice_keeps_its_last_entry() {
        let t = Tree::new(vec![
            TreeEntry::new("x", "1", EntryKind::Blob),
            TreeEntry::new("x", "2", EntryKind::Blob),
        ]);
        assert_eq!(t.entries().len(), 1);
        assert_eq!(t.get("x").map(|e| e.oid.as_str()), Some("2"));
    }
}
