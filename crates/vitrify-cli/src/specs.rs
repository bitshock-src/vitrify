//! Reading the spec model from git: the tree of a commit, or the working
//! tree as it would be committed, and its files through one
//! `git cat-file --batch` process.

use anyhow::Context;
use vitrify_core::spec;
use vitrify_core::tree::{self, LoadError, ObjectLoader, Tree};

use crate::git::{self, BlobReader, Repo};

/// Reads objects for vitrify-core through a running `git cat-file --batch`.
pub struct GitLoader(pub BlobReader);

impl ObjectLoader for GitLoader {
    fn load(&mut self, oids: &[String]) -> Result<Vec<Option<Vec<u8>>>, LoadError> {
        self.0.read_many(oids).map_err(|e| LoadError(e.to_string()))
    }
}

/// A git tree listing as vitrify-core reads it.
pub fn tree_of(entries: Vec<git::TreeEntry>) -> Tree {
    Tree::new(
        entries
            .into_iter()
            .map(|e| {
                let kind = match e.kind {
                    git::EntryKind::Blob => tree::EntryKind::Blob,
                    git::EntryKind::Symlink => tree::EntryKind::Symlink,
                    git::EntryKind::Gitlink => tree::EntryKind::Gitlink,
                };
                tree::TreeEntry::new(e.path, e.oid, kind)
            })
            .collect(),
    )
}

/// The spec model of a commit (or any tree-ish), with the loader that read
/// it, for reading more objects of the same repository.
pub fn at_commit(repo: &Repo, tree_ish: &str) -> anyhow::Result<(spec::Repo, GitLoader)> {
    let entries = repo.ls_tree(tree_ish)?;
    load(repo, entries).with_context(|| format!("cannot read the specs at {tree_ish}"))
}

/// The spec model of the working tree as it would be committed, uncommitted
/// edits and untracked files that are not ignored included, read through a
/// temporary index.
pub fn working_tree(repo: &Repo) -> anyhow::Result<(spec::Repo, GitLoader)> {
    let entries = repo.ls_working_tree()?;
    load(repo, entries).context("cannot read the specs in the working tree")
}

fn load(repo: &Repo, entries: Vec<git::TreeEntry>) -> anyhow::Result<(spec::Repo, GitLoader)> {
    let mut loader = GitLoader(repo.blob_reader()?);
    let model = spec::discover(tree_of(entries), &mut loader).map_err(|e| anyhow::anyhow!(e.0))?;
    Ok((model, loader))
}
