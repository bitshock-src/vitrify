//! Worktrees outside the repository (the session pool and the test
//! checkouts), what a session changed in one, and the primary checkout
//! following mainline.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::{Call, GitError, Oid, Repo, Result, TreeEntry, check_rev, lossy, tail};

/// A linked worktree, detached, at a path vitrify owns.
#[derive(Debug, Clone)]
pub struct Worktree {
    path: PathBuf,
    /// Its own git directory, `<common>/worktrees/<name>`.
    git_dir: PathBuf,
}

/// One worktree as `git worktree list` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    /// `None` for a bare entry or a branch with no commit yet.
    pub head: Option<Oid>,
    /// The branch checked out, as a full ref name; `None` when detached.
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    /// Its directory is gone: `git worktree prune` would forget it.
    pub prunable: bool,
}

/// One path a worktree changed against its `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Added or edited (content, mode or kind); the blob is in the object
    /// store.
    Put(TreeEntry),
    /// Deleted.
    Delete(String),
}

impl Change {
    pub fn path(&self) -> &str {
        match self {
            Change::Put(entry) => &entry.path,
            Change::Delete(path) => path,
        }
    }
}

/// What became of the primary checkout after mainline moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutFollow {
    /// It does not have mainline checked out (or there is none): nothing to
    /// do.
    NotCheckedOut,
    /// Its index and files now hold the new commit; local changes that were
    /// not in the way are kept.
    Followed,
    /// Nothing was touched: its index and files still hold the old commit.
    /// `paths` are the local changes or untracked files in the way (empty
    /// when the cause is something else, told in `detail`).
    LeftAsIs { paths: Vec<String>, detail: String },
}

/// The git directory a worktree's `.git` file points at.
fn gitfile_target(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path.join(".git")).ok()?;
    let target = text.strip_prefix("gitdir:")?.trim();
    Some(path.join(target))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

enum State {
    /// Nothing at the path (git may still hold a record for it).
    Missing,
    /// A worktree of this repository whose record points back at it.
    Valid(PathBuf),
    /// A directory git has no working record for.
    Orphan,
}

impl Repo {
    fn worktree_state(&self, path: &Path) -> State {
        if !path.exists() {
            return State::Missing;
        }
        let Some(git_dir) = gitfile_target(path) else {
            return State::Orphan;
        };
        let common = std::fs::read_to_string(git_dir.join("commondir"))
            .map(|c| git_dir.join(c.trim()))
            .ok();
        let back = std::fs::read_to_string(git_dir.join("gitdir"))
            .map(|g| git_dir.join(g.trim()))
            .ok();
        let ours = common.is_some_and(|c| same_dir(&c, &self.common_dir))
            && back.is_some_and(|b| same_dir(&b, &path.join(".git")));
        if ours {
            State::Valid(git_dir)
        } else {
            State::Orphan
        }
    }

    /// Removes a directory git does not know as a worktree. Refuses one
    /// holding a repository of its own, or holding this repository.
    fn discard_dir(&self, path: &Path) -> Result<()> {
        let step = "worktree add";
        if path.join(".git").is_dir() {
            return Err(GitError::new(
                step,
                format!("{} holds a git repository", path.display()),
                Some(format!("move {} out of the way", path.display())),
            ));
        }
        let canon = path
            .canonicalize()
            .map_err(|e| GitError::io(step, path, e))?;
        for inside in [&self.toplevel, &self.common_dir] {
            if inside.canonicalize().is_ok_and(|i| i.starts_with(&canon)) {
                return Err(GitError::new(
                    step,
                    format!("{} holds the repository itself", path.display()),
                    Some("give the worktree a path outside the repository".into()),
                ));
            }
        }
        std::fs::remove_dir_all(path).map_err(|e| GitError::io(step, path, e))
    }

    /// Adds a detached worktree at `path`, checked out at `commit`
    /// (`worktree add --force --detach`). A record git still holds for a
    /// directory at `path` that is gone is replaced; an existing,
    /// non-empty directory at `path` is an error.
    pub fn worktree_add(&self, path: &Path, commit: &str) -> Result<Worktree> {
        check_rev(commit)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| GitError::io("worktree add", parent, e))?;
        }
        let args: [&OsStr; 6] = [
            "worktree".as_ref(),
            "add".as_ref(),
            "--force".as_ref(),
            "--detach".as_ref(),
            path.as_os_str(),
            commit.as_ref(),
        ];
        // concurrent adds to one repository share its worktrees directory
        // and locks, so an add that loses such a race is tried again, from
        // a clean path, a few times before its error stands
        let mut attempt = 0;
        loop {
            let ran = self.call(args).run()?;
            if ran.success() {
                return self.worktree(path);
            }
            let mut err = ran.error();
            if ran.stderr.contains("already exists") && attempt == 0 {
                err.fix = Some(format!(
                    "remove {} (vitrify makes it again)",
                    path.display()
                ));
                return Err(err);
            }
            attempt += 1;
            if attempt == 4 {
                return Err(err);
            }
            std::thread::sleep(std::time::Duration::from_millis(25 << attempt));
            if path.exists() && !matches!(self.worktree_state(path), State::Valid(_)) {
                self.discard_dir(path)?;
            }
        }
    }

    /// The detached worktree at `path`, reset to `commit` ([`Worktree::reset`]),
    /// made whatever state the path is in: added when nothing is there
    /// (replacing a record whose directory is gone), and made again when
    /// the directory is not a worktree of this repository (its record was
    /// pruned, or it points elsewhere) or cannot be reset. The path is
    /// vitrify's own: a directory there is removed unless it holds a git
    /// repository of its own.
    pub fn worktree_at(&self, path: &Path, commit: &str) -> Result<Worktree> {
        match self.worktree_state(path) {
            State::Valid(git_dir) => {
                let wt = Worktree {
                    path: path.to_path_buf(),
                    git_dir,
                };
                let reset = wt.reset(commit);
                if reset.is_ok() {
                    return Ok(wt);
                }
                // a commit that is not there is no reason to throw the
                // worktree, and its caches, away
                if self.rev_parse(&format!("{commit}^{{commit}}"))?.is_none() {
                    return reset.map(|()| wt);
                }
                self.worktree_remove(path)?;
            }
            State::Orphan => self.discard_dir(path)?,
            State::Missing => {}
        }
        self.worktree_add(path, commit)
    }

    /// A handle on the existing worktree at `path`.
    pub fn worktree(&self, path: &Path) -> Result<Worktree> {
        match self.worktree_state(path) {
            State::Valid(git_dir) => Ok(Worktree {
                path: path.to_path_buf(),
                git_dir,
            }),
            _ => Err(GitError::new(
                "worktree list",
                format!(
                    "{} is not a worktree of {}",
                    path.display(),
                    self.toplevel.display()
                ),
                Some(format!(
                    "remove {} (vitrify makes it again)",
                    path.display()
                )),
            )),
        }
    }

    /// Every worktree of the repository, the primary checkout first
    /// (`worktree list --porcelain -z`).
    pub fn worktrees(&self) -> Result<Vec<WorktreeInfo>> {
        let out = self.call(["worktree", "list", "--porcelain", "-z"]).ok()?;
        let mut list = Vec::new();
        let mut current: Option<WorktreeInfo> = None;
        for field in out.split(|&b| b == 0) {
            let field = lossy(field);
            let (key, value) = field.split_once(' ').unwrap_or((field.as_str(), ""));
            match key {
                "worktree" => {
                    list.extend(current.take());
                    current = Some(WorktreeInfo {
                        path: PathBuf::from(value),
                        head: None,
                        branch: None,
                        bare: false,
                        locked: false,
                        prunable: false,
                    });
                }
                _ => {
                    let Some(wt) = current.as_mut() else {
                        continue;
                    };
                    match key {
                        "HEAD" => {
                            wt.head =
                                Some(value.to_string()).filter(|h| !h.bytes().all(|b| b == b'0'))
                        }
                        "branch" => wt.branch = Some(value.to_string()),
                        "bare" => wt.bare = true,
                        "locked" => wt.locked = true,
                        "prunable" => wt.prunable = true,
                        _ => {}
                    }
                }
            }
        }
        list.extend(current);
        Ok(list)
    }

    /// Removes the worktree at `path`, its directory and git's record of
    /// it (`worktree remove --force`). When git will not (the directory is
    /// gone, or git has no record of it), the directory is removed as
    /// [`Repo::worktree_at`] would and the records of missing directories
    /// are pruned. Removing what is not there is fine.
    pub fn worktree_remove(&self, path: &Path) -> Result<()> {
        let args: [&OsStr; 4] = [
            "worktree".as_ref(),
            "remove".as_ref(),
            "--force".as_ref(),
            path.as_os_str(),
        ];
        if self.call(args).run()?.success() {
            return Ok(());
        }
        if path.exists() {
            self.discard_dir(path)?;
        }
        self.worktree_prune()
    }

    /// Forgets the records of worktrees whose directories are gone
    /// (`worktree prune`).
    pub fn worktree_prune(&self) -> Result<()> {
        self.call(["worktree", "prune"]).ok()?;
        Ok(())
    }

    /// After mainline moved from `old` to `new` by a ref update, brings the
    /// primary checkout's index and files along when it has `mainline`
    /// checked out: a two-way merge (`read-tree -m -u <old> <new>`) that
    /// updates what changed between the two and keeps the user's own
    /// changes. When one of them, or an untracked file, is in the way,
    /// nothing is touched and [`CheckoutFollow::LeftAsIs`] names the paths.
    ///
    /// `old` is the commit the checkout's index holds: the mainline tip it
    /// last followed. After `LeftAsIs` it still holds that one, so pass it
    /// again as `old` the next time. Never fails: the publish has happened.
    pub fn follow_primary(&self, mainline: &str, old: &str, new: &str) -> CheckoutFollow {
        let left = |detail: String| CheckoutFollow::LeftAsIs {
            paths: Vec::new(),
            detail,
        };
        let primary = match self.primary_checkout() {
            Ok(Some(primary)) => primary,
            Ok(None) => return CheckoutFollow::NotCheckedOut,
            Err(e) => return left(e.to_string()),
        };
        match branch_of(&primary) {
            Ok(Some(branch)) if branch == mainline => {}
            Ok(_) => return CheckoutFollow::NotCheckedOut,
            Err(e) => return left(e.to_string()),
        }
        if old == new {
            return CheckoutFollow::Followed;
        }
        if check_rev(old).and(check_rev(new)).is_err() {
            return left(format!("not revisions: {old} {new}"));
        }
        // a file only touched since the index last saw it would count as
        // changed and be in the way
        let _ = Call::new(&primary, ["update-index", "-q", "--refresh"]).run();
        match Call::new(&primary, ["read-tree", "-m", "-u", old, new]).run() {
            Ok(ran) if ran.success() => CheckoutFollow::Followed,
            Ok(ran) => CheckoutFollow::LeftAsIs {
                paths: blocking_paths(&ran.stderr),
                detail: tail(&ran.stderr),
            },
            Err(e) => left(e.to_string()),
        }
    }
}

/// The short name of the branch checked out at `dir`; `None` when detached.
pub(crate) fn branch_of(dir: &Path) -> Result<Option<String>> {
    let ran = Call::new(dir, ["symbolic-ref", "-q", "--short", "HEAD"]).run()?;
    match ran.code {
        Some(0) => Ok(Some(ran.text()).filter(|b| !b.is_empty())),
        Some(1) => Ok(None),
        _ => Err(ran.error()),
    }
}

/// The paths a failed `read-tree -m -u` names: listed on lines of their
/// own after a tab, or quoted in `error: Entry '<path>' …` lines.
fn blocking_paths(stderr: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in stderr.lines() {
        if let Some(path) = line.strip_prefix('\t') {
            paths.push(path.trim().to_string());
        } else if line.starts_with("error:")
            && let Some(start) = line.find('\'')
            && let Some(len) = line[start + 1..].find('\'')
        {
            paths.push(line[start + 1..start + 1 + len].to_string());
        }
    }
    paths.retain(|p| !p.is_empty());
    paths.sort();
    paths.dedup();
    paths
}

impl Worktree {
    /// The root of the worktree.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The commit it has checked out.
    pub fn head(&self) -> Result<Oid> {
        Call::new(&self.path, ["rev-parse", "HEAD"]).text()
    }

    /// Resets it to `commit`: `checkout --detach --force`, then `clean -fd`,
    /// which removes untracked files and keeps ignored ones, so build
    /// outputs and caches survive. A lock file a crashed git left in its
    /// git directory is removed: the worktree is vitrify's alone.
    pub fn reset(&self, commit: &str) -> Result<()> {
        check_rev(commit)?;
        let checkout = || {
            Call::new(
                &self.path,
                ["checkout", "--detach", "--force", "-q", commit],
            )
        };
        let ran = checkout().run()?;
        if !ran.success() {
            let lock = self.git_dir.join("index.lock");
            if !(ran.stderr.contains("index.lock") && lock.exists()) {
                return Err(ran.error());
            }
            std::fs::remove_file(&lock).map_err(|e| GitError::io("checkout", &lock, e))?;
            checkout().ok()?;
        }
        Call::new(&self.path, ["clean", "-fdq"]).ok()?;
        Ok(())
    }

    /// Lays `paths` of commit `work` over the worktree, which has `base`
    /// checked out, as uncommitted changes: each path `work` has is
    /// written as `work` has it, each it lacks is removed, and the index
    /// is reset to `base`, so every change shows as the worktree's own.
    pub fn overlay(&self, work: &str, base: &str, put: &[String], gone: &[String]) -> Result<()> {
        check_rev(work)?;
        check_rev(base)?;
        if !put.is_empty() {
            let mut list = Vec::new();
            for p in put {
                list.extend_from_slice(p.as_bytes());
                list.push(0);
            }
            Call::new(
                &self.path,
                [
                    "checkout",
                    work,
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ],
            )
            .stdin(&list)
            .ok()?;
        }
        for p in gone {
            let file = self.path.join(p);
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| GitError::io("overlay", &file, e))?;
            }
        }
        Call::new(&self.path, ["reset", "-q", base]).ok()?;
        Ok(())
    }

    /// Every file of the worktree, tracked or untracked, ignored ones left
    /// out, sorted.
    pub fn files(&self) -> Result<Vec<String>> {
        let out = Call::new(
            &self.path,
            [
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
        )
        .ok()?;
        let mut files: Vec<String> = out
            .split(|&b| b == 0)
            .filter(|f| !f.is_empty())
            .map(lossy)
            .filter(|p| self.path.join(p).exists())
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Each path that differs from its `HEAD`, with git's two-letter status
    /// (`??` for an untracked file), read without touching the index:
    /// `status --porcelain -z --untracked-files=all --no-renames`.
    pub fn status(&self) -> Result<Vec<(String, String)>> {
        let out = Call::new(
            &self.path,
            [
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=all",
                "--no-renames",
            ],
        )
        .ok()?;
        let mut entries: Vec<(String, String)> = out
            .split(|&b| b == 0)
            .filter(|e| e.len() > 3)
            .map(|e| (lossy(&e[..2]), lossy(&e[3..])))
            .collect();
        entries.sort_by(|a, b| a.1.cmp(&b.1));
        Ok(entries)
    }

    /// What it changed against its `HEAD`, sorted by path: tracked files
    /// edited or deleted, and untracked files git does not ignore. The new
    /// contents are written to the object store as blobs, so
    /// [`crate::git::CommitBuilder::apply`] can commit them anywhere.
    ///
    /// It stages everything in the worktree's own index (`add -A`, then
    /// `diff-index --cached HEAD`), which [`Worktree::reset`] clears again.
    /// Staging there, not in a copy, keeps the index's stat data fresh: a
    /// checkout leaves the files it wrote racily clean, and each listing
    /// through a copy would hash all of them again.
    pub fn changes(&self) -> Result<Vec<Change>> {
        Call::new(&self.path, ["add", "-A"]).ok()?;
        let out = Call::new(
            &self.path,
            ["diff-index", "--cached", "-z", "--no-renames", "HEAD", "--"],
        )
        .ok()?;
        let mut changes = parse_raw_diff(&out);
        changes.sort_by(|a, b| a.path().cmp(b.path()));
        Ok(changes)
    }
}

/// Parses `diff-index -z` raw output: `:<old mode> <new mode> <old oid>
/// <new oid> <status>` then the path, each NUL-terminated.
fn parse_raw_diff(out: &[u8]) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut fields = out.split(|&b| b == 0);
    while let Some(meta) = fields.next() {
        let Some(meta) = meta.strip_prefix(b":") else {
            continue;
        };
        let Some(path) = fields.next() else {
            break;
        };
        let meta = lossy(meta);
        let path = lossy(path);
        let words: Vec<&str> = meta.split(' ').collect();
        let [_, new_mode, _, new_oid, status] = words.as_slice() else {
            continue;
        };
        if status.starts_with('D') {
            changes.push(Change::Delete(path));
        } else if let Some(entry) = u32::from_str_radix(new_mode, 8)
            .ok()
            .and_then(|mode| TreeEntry::new(path, mode, *new_oid))
        {
            changes.push(Change::Put(entry));
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_diff_parses_puts_and_deletes() {
        let z = "0".repeat(40);
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let out = format!(
            ":100644 100644 {a} {b} M\0src/a.rs\0:100644 000000 {a} {z} D\0gone.rs\0:000000 100755 {z} {b} A\0bin/new run\0"
        );
        let changes = parse_raw_diff(out.as_bytes());
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[1], Change::Delete("gone.rs".into()));
        let Change::Put(new) = &changes[2] else {
            panic!("{changes:?}")
        };
        assert_eq!(new.path, "bin/new run");
        assert_eq!(new.mode, TreeEntry::EXECUTABLE);
        assert_eq!(new.oid, b);
    }

    #[test]
    fn blocking_paths_read_both_message_styles() {
        let porcelain = "error: Your local changes to the following files would be overwritten by merge:\n\tsrc/a.rs\n\tsrc/b c.rs\nPlease commit your changes or stash them before you merge.\nAborting\n";
        assert_eq!(blocking_paths(porcelain), vec!["src/a.rs", "src/b c.rs"]);
        let plumbing = "error: Entry 'src/a.rs' not uptodate. Cannot merge.\nerror: Untracked working tree file 'new.txt' would be overwritten by merge.\n";
        assert_eq!(blocking_paths(plumbing), vec!["new.txt", "src/a.rs"]);
    }
}
