//! Commits without a checkout: a temporary index filled from a tree, edited
//! in one batch, written as a tree and committed; and three-way merges of
//! two commits.

use super::{
    Change, GitError, Oid, Repo, Result, TempIndex, TreeEntry, check_rev, lossy, nul_fields,
    temp_path,
};

/// One edit queued on a [`CommitBuilder`].
enum Edit {
    Put {
        path: String,
        mode: u32,
        oid: Oid,
    },
    /// Bytes not yet in the object store: `blob` indexes `bytes`.
    Bytes {
        path: String,
        mode: u32,
        blob: usize,
    },
    Delete {
        path: String,
    },
}

/// Builds a tree, and a commit of it, in a temporary index of its own: no
/// checkout and no real index is touched. Edits are queued and applied in
/// one `update-index --index-info` when the tree is written, and bytes are
/// written as blobs in one `hash-object` call, so the cost does not grow
/// with the number of paths.
///
/// ```no_run
/// # fn land(repo: &vitrify_cli::git::Repo, work: &str) -> vitrify_cli::git::Result<()> {
/// use vitrify_cli::git::{RefUpdate, TreeEntry};
/// let mut b = repo.commit_builder(Some(work))?;
/// b.put_bytes("specs/calc/state.json", TreeEntry::FILE, b"{}\n".to_vec());
/// b.delete("src/old.rs");
/// let commit = b.commit(&[work], "vitrify: generate calc:U-004", &[])?;
/// assert_eq!(repo.update_ref("refs/vitrify/work", &commit, work)?, RefUpdate::Updated);
/// # Ok(()) }
/// ```
pub struct CommitBuilder<'r> {
    repo: &'r Repo,
    index: TempIndex,
    edits: Vec<Edit>,
    bytes: Vec<Vec<u8>>,
}

impl Repo {
    /// A builder whose index starts as the tree of `base` (a commit or a
    /// tree, `read-tree`), or empty when `base` is `None`.
    pub fn commit_builder(&self, base: Option<&str>) -> Result<CommitBuilder<'_>> {
        let index = TempIndex::new(&self.git_dir, None)?;
        match base {
            Some(base) => {
                check_rev(base)?;
                self.call(["read-tree", base]).index(index.path()).ok()?
            }
            None => self
                .call(["read-tree", "--empty"])
                .index(index.path())
                .ok()?,
        };
        Ok(CommitBuilder {
            repo: self,
            index,
            edits: Vec::new(),
            bytes: Vec::new(),
        })
    }

    /// A commit of `tree` with `parents`, and a message of `message`
    /// followed by `trailers` (`Key: value` lines after a blank line). The
    /// author and committer are the user's git identity, or
    /// `vitrify <vitrify@local>` where none is configured.
    pub fn commit_tree(
        &self,
        tree: &str,
        parents: &[&str],
        message: &str,
        trailers: &[(&str, &str)],
    ) -> Result<Oid> {
        check_rev(tree)?;
        let mut args = vec!["commit-tree", tree];
        for parent in parents {
            check_rev(parent)?;
            args.extend(["-p", parent]);
        }
        args.extend(["-F", "-"]);
        let text = compose_message(message, trailers);
        self.call(args)
            .envs(self.identity())
            .stdin(text.as_bytes())
            .text()
    }

    /// Merges commit `theirs` into commit `ours` without a checkout
    /// (`merge-tree --write-tree`). When `theirs` is already in `ours`:
    /// [`MergeOutcome::UpToDate`]; when `ours` is in `theirs`, the merge is
    /// `theirs` itself; otherwise a merge commit with parents `ours` and
    /// `theirs`, or the paths that conflict, with no commit made.
    pub fn merge(
        &self,
        ours: &str,
        theirs: &str,
        message: &str,
        trailers: &[(&str, &str)],
    ) -> Result<MergeOutcome> {
        if self.is_ancestor(theirs, ours)? {
            return Ok(MergeOutcome::UpToDate);
        }
        if self.is_ancestor(ours, theirs)? {
            let tip = self.rev_parse(&format!("{theirs}^{{commit}}"))?;
            return Ok(MergeOutcome::Merged(
                tip.unwrap_or_else(|| theirs.to_string()),
            ));
        }
        let ran = self
            .call([
                "merge-tree",
                "--write-tree",
                "--name-only",
                "--no-messages",
                "-z",
                ours,
                theirs,
            ])
            .run()?;
        let mut fields = nul_fields(&ran.stdout).map(|f| lossy(f).trim().to_string());
        match ran.code {
            Some(0) => {
                let tree = fields.next().unwrap_or_default();
                Ok(MergeOutcome::Merged(self.commit_tree(
                    &tree,
                    &[ours, theirs],
                    message,
                    trailers,
                )?))
            }
            Some(1) => {
                let mut paths: Vec<String> = fields.skip(1).filter(|p| !p.is_empty()).collect();
                paths.sort();
                paths.dedup();
                Ok(MergeOutcome::Conflicted(paths))
            }
            _ => Err(ran.error()),
        }
    }
}

/// Refuses a path git would not keep in a tree: `update-index
/// --index-info` skips one with only a warning.
fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.contains('\0')
        || path
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == ".." || c.eq_ignore_ascii_case(".git"));
    if bad {
        return Err(GitError::new(
            "update-index --index-info",
            format!("not a path a tree can hold: {path:?}"),
            None,
        ));
    }
    Ok(())
}

/// The message with its trailers, ending in one newline.
fn compose_message(message: &str, trailers: &[(&str, &str)]) -> String {
    let mut text = message.trim_end().to_string();
    text.push('\n');
    if !trailers.is_empty() {
        text.push('\n');
        for (key, value) in trailers {
            text.push_str(&format!("{key}: {value}\n"));
        }
    }
    text
}

/// What [`Repo::merge`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The commit to move the branch to: a new merge commit, or `theirs`
    /// itself when `ours` had nothing `theirs` lacks.
    Merged(Oid),
    /// `theirs` is already in `ours`: nothing to do.
    UpToDate,
    /// These paths conflict; no commit was made.
    Conflicted(Vec<String>),
}

impl CommitBuilder<'_> {
    /// Puts the existing blob (or gitlink commit) `oid` at `path`.
    pub fn put(&mut self, path: &str, mode: u32, oid: &str) -> &mut Self {
        self.edits.push(Edit::Put {
            path: path.to_string(),
            mode,
            oid: oid.to_string(),
        });
        self
    }

    /// Puts `entry` at its path.
    pub fn put_entry(&mut self, entry: &TreeEntry) -> &mut Self {
        self.put(&entry.path, entry.mode, &entry.oid)
    }

    /// Puts `bytes`, exactly as given, at `path`.
    pub fn put_bytes(&mut self, path: &str, mode: u32, bytes: Vec<u8>) -> &mut Self {
        self.edits.push(Edit::Bytes {
            path: path.to_string(),
            mode,
            blob: self.bytes.len(),
        });
        self.bytes.push(bytes);
        self
    }

    /// Removes `path` (a file, symlink or gitlink); absent is fine.
    pub fn delete(&mut self, path: &str) -> &mut Self {
        self.edits.push(Edit::Delete {
            path: path.to_string(),
        });
        self
    }

    /// Applies what a worktree changed ([`crate::git::Worktree::changes`]).
    pub fn apply(&mut self, changes: &[Change]) -> &mut Self {
        for change in changes {
            match change {
                Change::Put(entry) => self.put_entry(entry),
                Change::Delete(path) => self.delete(path),
            };
        }
        self
    }

    /// Applies the queued edits, later ones winning over earlier ones for
    /// the same path, and writes the tree (`write-tree`). A path that is
    /// empty or has an empty, `.`, `..` or `.git` component is an error,
    /// and so is an oid that names no object.
    pub fn write_tree(&mut self) -> Result<Oid> {
        self.flush()?;
        self.repo
            .call(["write-tree"])
            .index(self.index.path())
            .text()
    }

    /// Writes the tree and commits it ([`Repo::commit_tree`]).
    pub fn commit(
        &mut self,
        parents: &[&str],
        message: &str,
        trailers: &[(&str, &str)],
    ) -> Result<Oid> {
        let tree = self.write_tree()?;
        self.repo.commit_tree(&tree, parents, message, trailers)
    }

    fn flush(&mut self) -> Result<()> {
        if self.edits.is_empty() {
            return Ok(());
        }
        let blobs = self.hash_bytes()?;
        let zero = self.repo.zero_oid();
        let mut info = Vec::new();
        for edit in self.edits.drain(..) {
            let (mode, oid, path) = match edit {
                Edit::Put { path, mode, oid } => (mode, oid, path),
                Edit::Bytes { path, mode, blob } => (mode, blobs[blob].clone(), path),
                Edit::Delete { path } => (0, zero.clone(), path),
            };
            check_path(&path)?;
            info.extend_from_slice(format!("{mode:o} {oid}\t{path}").as_bytes());
            info.push(0);
        }
        self.bytes.clear();
        self.repo
            .call(["update-index", "-z", "--index-info"])
            .index(self.index.path())
            .stdin(&info)
            .ok()?;
        Ok(())
    }

    /// Writes the queued bytes as blobs, in one `hash-object -w
    /// --stdin-paths` over scratch files; returns their ids in order.
    fn hash_bytes(&self) -> Result<Vec<Oid>> {
        if self.bytes.is_empty() {
            return Ok(Vec::new());
        }
        let dir = temp_path(&self.repo.git_dir, "blobs");
        let made = std::fs::create_dir(&dir).map_err(|e| GitError::io("hash-object", &dir, e));
        let result = made.and_then(|()| {
            let mut list = String::new();
            for (i, bytes) in self.bytes.iter().enumerate() {
                let file = dir.join(i.to_string());
                std::fs::write(&file, bytes).map_err(|e| GitError::io("hash-object", &file, e))?;
                list.push_str(&file.to_string_lossy());
                list.push('\n');
            }
            let out = self
                .repo
                .call(["hash-object", "-w", "--no-filters", "--stdin-paths"])
                .stdin(list.as_bytes())
                .text()?;
            let oids: Vec<Oid> = out.lines().map(str::to_string).collect();
            if oids.len() != self.bytes.len() {
                return Err(GitError::new(
                    "hash-object --stdin-paths",
                    format!("{} ids for {} blobs", oids.len(), self.bytes.len()),
                    None,
                ));
            }
            Ok(oids)
        });
        let _ = std::fs::remove_dir_all(&dir);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_end_with_their_trailers() {
        assert_eq!(compose_message("subject\n\n", &[]), "subject\n");
        assert_eq!(
            compose_message("vitrify: publish calc", &[("Vitrify-Run", "run-1")]),
            "vitrify: publish calc\n\nVitrify-Run: run-1\n"
        );
    }
}
