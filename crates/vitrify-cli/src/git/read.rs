//! Reading fast: tree listings, the working tree as it would be committed,
//! a long-lived blob reader, changed paths and unified diffs of blobs.

use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use super::{Call, GitError, Oid, Repo, Result, TempIndex, check_rev, lossy, nul_fields};

/// What a tree entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryKind {
    /// A file: mode `100644`, or `100755` when executable.
    Blob,
    /// A symbolic link, mode `120000`; its blob is the link target.
    Symlink,
    /// A submodule commit, mode `160000`; its oid is a commit.
    Gitlink,
}

impl EntryKind {
    /// The kind a mode stands for; `None` for a tree or an unknown mode.
    pub fn from_mode(mode: u32) -> Option<EntryKind> {
        match mode {
            0o100644 | 0o100755 | 0o100664 => Some(EntryKind::Blob),
            0o120000 => Some(EntryKind::Symlink),
            0o160000 => Some(EntryKind::Gitlink),
            _ => None,
        }
    }
}

/// One file of a tree or an index: path relative to the repository root,
/// `/`-separated.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeEntry {
    pub path: String,
    /// The git mode, `0o100644`, `0o100755`, `0o120000` or `0o160000`.
    pub mode: u32,
    pub kind: EntryKind,
    pub oid: Oid,
}

impl TreeEntry {
    /// A regular, non-executable file.
    pub const FILE: u32 = 0o100644;
    /// An executable file.
    pub const EXECUTABLE: u32 = 0o100755;
    /// A symbolic link.
    pub const SYMLINK: u32 = 0o120000;

    /// An entry from its mode, oid and path; `None` when the mode is not a
    /// file, symlink or gitlink.
    pub fn new(path: impl Into<String>, mode: u32, oid: impl Into<Oid>) -> Option<TreeEntry> {
        Some(TreeEntry {
            kind: EntryKind::from_mode(mode)?,
            path: path.into(),
            mode,
            oid: oid.into(),
        })
    }
}

/// Parses `<mode> <oid> <stage>\t<path>` (`ls-files -s`) and
/// `<mode> <type> <oid>\t<path>` (`ls-tree`): the oid is the one field of
/// 40 or 64 hex digits.
fn parse_entries(out: &[u8]) -> Vec<TreeEntry> {
    let mut entries = Vec::new();
    for field in nul_fields(out) {
        let Some(tab) = field.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let meta = lossy(&field[..tab]);
        let path = lossy(&field[tab + 1..]);
        let mut words = meta.split(' ');
        let Some(mode) = words.next().and_then(|m| u32::from_str_radix(m, 8).ok()) else {
            continue;
        };
        let Some(oid) = words
            .find(|w| (w.len() == 40 || w.len() == 64) && w.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        if let Some(entry) = TreeEntry::new(path, mode, oid) {
            entries.push(entry);
        }
    }
    entries
}

impl Repo {
    /// Every file of a commit's (or tree's) tree, recursively, in git's
    /// path order (`ls-tree -r -z --full-tree`).
    pub fn ls_tree(&self, tree_ish: &str) -> Result<Vec<TreeEntry>> {
        check_rev(tree_ish)?;
        let out = self
            .call(["ls-tree", "-r", "-z", "--full-tree", tree_ish])
            .ok()?;
        Ok(parse_entries(&out))
    }

    /// Every file of the checkout's working tree as it would be committed
    /// now: tracked files with their uncommitted edits, deletions left out,
    /// and untracked files git does not ignore. It stages everything into a
    /// copy of the index (`GIT_INDEX_FILE=<copy> git add -A`) and lists the
    /// copy, so the real index is never touched; the blobs are written to
    /// the object store, where a [`BlobReader`] can read them.
    pub fn ls_working_tree(&self) -> Result<Vec<TreeEntry>> {
        let index = TempIndex::new(&self.git_dir, Some(&self.git_dir.join("index")))?;
        self.call(["add", "-A"]).index(index.path()).ok()?;
        let out = self
            .call(["ls-files", "-s", "-z"])
            .index(index.path())
            .ok()?;
        Ok(parse_entries(&out))
    }

    /// A reader of many blobs over one `git cat-file --batch` process.
    pub fn blob_reader(&self) -> Result<BlobReader> {
        BlobReader::spawn(self)
    }

    /// The paths that differ between two commits (`diff --name-only
    /// --no-renames -z`): a rename lists both its sides.
    /// What commit `commit` changed against its first parent, as a unified
    /// diff.
    pub fn diff_commit(&self, commit: &str) -> Result<String> {
        check_rev(commit)?;
        let parent = format!("{commit}^");
        self.call([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            parent.as_str(),
            commit,
            "--",
        ])
        .ok()
        .map(|b| lossy(&b))
    }

    pub fn changed_paths(&self, from: &str, to: &str) -> Result<Vec<String>> {
        check_rev(from)?;
        check_rev(to)?;
        let out = self
            .call(["diff", "--name-only", "--no-renames", "-z", from, to, "--"])
            .ok()?;
        Ok(nul_fields(&out).map(lossy).collect())
    }

    /// The paths under `paths` (files or directories, relative to the
    /// repository root) whose working-tree or index state differs from
    /// `HEAD`: edits, deletions and untracked files git does not ignore,
    /// sorted. An empty `paths` covers the whole working tree. Takes no
    /// optional lock, so a git command the user runs alongside is not
    /// disturbed.
    pub fn uncommitted(&self, paths: &[&str]) -> Result<Vec<String>> {
        let mut args = vec![
            "--literal-pathspecs",
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--",
        ];
        args.extend_from_slice(paths);
        let out = self.call(args).ok()?;
        let mut found: Vec<String> = nul_fields(&out)
            .filter(|f| f.len() > 3)
            .map(|f| lossy(&f[3..]))
            .collect();
        found.sort();
        found.dedup();
        Ok(found)
    }

    /// The id of the empty blob, written to the object store once.
    fn empty_blob(&self) -> Result<Oid> {
        if let Some(oid) = self.empty_blob.get() {
            return Ok(oid.clone());
        }
        let oid = self
            .call(["hash-object", "-w", "--stdin"])
            .stdin(b"")
            .text()?;
        Ok(self.empty_blob.get_or_init(|| oid).clone())
    }

    /// A unified diff from blob `old` to blob `new`, headed with `path`
    /// (`--- a/<path>`, `+++ b/<path>`, or `/dev/null` for an absent
    /// side). Empty when the two are the same blob or both are absent.
    pub fn diff_blobs(&self, path: &str, old: Option<&str>, new: Option<&str>) -> Result<String> {
        if old == new {
            return Ok(String::new());
        }
        let a = match old {
            Some(oid) => oid.to_string(),
            None => self.empty_blob()?,
        };
        let b = match new {
            Some(oid) => oid.to_string(),
            None => self.empty_blob()?,
        };
        check_rev(&a)?;
        check_rev(&b)?;
        let out = self
            .call([
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                &a,
                &b,
            ])
            .ok()?;
        let body = lossy(&out);
        let mut text = String::new();
        text.push_str(&match old {
            Some(_) => format!("--- a/{path}\n"),
            None => "--- /dev/null\n".to_string(),
        });
        text.push_str(&match new {
            Some(_) => format!("+++ b/{path}\n"),
            None => "+++ /dev/null\n".to_string(),
        });
        let mut started = false;
        for line in body.split_inclusive('\n') {
            if !started && line.starts_with("Binary files ") {
                text.push_str(&format!("Binary files a/{path} and b/{path} differ\n"));
                break;
            }
            started = started || line.starts_with("@@");
            if started {
                text.push_str(line);
            }
        }
        Ok(text)
    }
}

/// Many blobs read over one long-lived `git cat-file --batch`: one process
/// for any number of reads, and one round trip for each [`read_many`] call.
///
/// [`read_many`]: BlobReader::read_many
pub struct BlobReader {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    stdout: BufReader<ChildStdout>,
}

impl BlobReader {
    fn spawn(repo: &Repo) -> Result<BlobReader> {
        let label = "cat-file --batch";
        let mut cmd = Call::new(&repo.toplevel, ["cat-file", "--batch"]).cmd;
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| {
            GitError::new(
                label,
                format!("cannot run git: {e}"),
                Some(format!(
                    "install git {} or later and put it on PATH",
                    super::MIN_VERSION
                )),
            )
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(GitError::new(label, "no pipes to the process", None));
        };
        Ok(BlobReader {
            child,
            stdin: Some(BufWriter::new(stdin)),
            stdout: BufReader::new(stdout),
        })
    }

    /// One blob by name: an oid, or `<commit>:<path>`. `None` when the name
    /// names no blob (missing, or a tree or commit).
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.read_many(&[name])?.pop().flatten())
    }

    /// Many blobs in one round trip, in the order of `names`; `None` where
    /// a name names no blob.
    pub fn read_many<S: AsRef<str>>(&mut self, names: &[S]) -> Result<Vec<Option<Vec<u8>>>> {
        let broken = |e: std::io::Error| GitError::new("cat-file --batch", e.to_string(), None);
        let mut request = Vec::new();
        for name in names {
            let name = name.as_ref();
            if name.is_empty() || name.contains('\n') {
                return Err(GitError::new(
                    "cat-file --batch",
                    format!("not an object name: {name:?}"),
                    None,
                ));
            }
            request.extend_from_slice(name.as_bytes());
            request.push(b'\n');
        }
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(GitError::new(
                "cat-file --batch",
                "the reader is closed",
                None,
            ));
        };
        let stdout = &mut self.stdout;
        // the requests go from their own thread: cat-file answers as it
        // reads, and both pipes have room for only so much
        std::thread::scope(|s| {
            let writer = s.spawn(move || stdin.write_all(&request).and_then(|()| stdin.flush()));
            let mut blobs = Vec::with_capacity(names.len());
            let mut header = Vec::new();
            for _ in names {
                header.clear();
                stdout.read_until(b'\n', &mut header).map_err(broken)?;
                let line = String::from_utf8_lossy(&header);
                let words: Vec<&str> = line.split_whitespace().collect();
                if header.is_empty() {
                    return Err(GitError::new(
                        "cat-file --batch",
                        "the process ended early",
                        None,
                    ));
                }
                let size = match words.as_slice() {
                    [_, _, size] => size.parse::<usize>().ok(),
                    _ => None,
                };
                let Some(size) = size else {
                    // `<name> missing`, `<name> ambiguous`
                    blobs.push(None);
                    continue;
                };
                let mut data = vec![0; size + 1];
                stdout.read_exact(&mut data).map_err(broken)?;
                data.pop();
                blobs.push((words[1] == "blob").then_some(data));
            }
            match writer.join() {
                Ok(written) => written.map_err(broken)?,
                Err(_) => return Err(GitError::new("cat-file --batch", "writer panicked", None)),
            }
            Ok(blobs)
        })
    }
}

impl Drop for BlobReader {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_parse_from_ls_tree_and_ls_files() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let c = "c".repeat(40);
        let out =
            format!("100644 blob {a}\tsrc/x y.rs\0120000 blob {b}\tlink\0160000 commit {c}\tsub\0");
        let entries = parse_entries(out.as_bytes());
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "src/x y.rs");
        assert_eq!(entries[0].kind, EntryKind::Blob);
        assert_eq!(entries[1].kind, EntryKind::Symlink);
        assert_eq!(entries[2].kind, EntryKind::Gitlink);
        assert_eq!(entries[2].oid, c);
        let staged = format!("100755 {a} 0\tbin/run\0");
        let entries = parse_entries(staged.as_bytes());
        assert_eq!(entries[0].mode, TreeEntry::EXECUTABLE);
        assert_eq!(entries[0].oid, a);
    }
}
