//! Every git call vitrify makes: objects, worktrees, temporary-index commits,
//! compare-and-swap and push, and the primary checkout.
//!
//! Each call is a subprocess, `git -C <dir> …`, run with `LC_ALL=C` so its
//! messages can be read, `GIT_TERMINAL_PROMPT=0` so nothing waits for a
//! password, no pager, and stdin closed unless the call writes to it. The
//! `GIT_DIR`-style variables of the calling environment are removed, so a
//! call always works on the directory it names. Object ids are lowercase hex
//! strings ([`Oid`]). Every error carries the git command, git's stderr tail
//! and, where one is known, the fix ([`GitError`]).
//!
//! The module knows nothing of specs: it lists trees, reads blobs, builds
//! commits without a checkout, moves refs by compare-and-swap, pushes, keeps
//! the worktrees outside the repository, and brings the primary checkout
//! along when mainline moves.
//!
//! A [`Repo`] is `Send + Sync`; share it between threads by reference.

use std::ffi::OsStr;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

mod commit;
mod read;
mod remote;
mod worktree;

pub use commit::{CommitBuilder, MergeOutcome};
pub use read::{BlobReader, EntryKind, TreeEntry};
pub use remote::PushOutcome;
pub use worktree::{Change, CheckoutFollow, Worktree, WorktreeInfo};

/// A git object id: lowercase hex, 40 characters (SHA-1) or 64 (SHA-256).
pub type Oid = String;

/// The result of a git call.
pub type Result<T, E = GitError> = std::result::Result<T, E>;

/// The oldest git this module works with: `merge-tree --write-tree` came
/// with 2.38.
pub const MIN_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 38,
    patch: 0,
};

/// A git call that failed, or could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    /// The command line after `git -C <dir>`, or the step that failed
    /// around it (copying an index, say).
    pub command: String,
    /// What went wrong: the tail of git's stderr, or why git could not run.
    pub detail: String,
    /// The fix, when one is known: a command to run or an edit to make.
    pub fix: Option<String>,
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`git {}` failed: {}", self.command, self.detail)?;
        if let Some(fix) = &self.fix {
            write!(f, " → {fix}")?;
        }
        Ok(())
    }
}

impl std::error::Error for GitError {}

impl GitError {
    fn new(command: &str, detail: impl Into<String>, fix: Option<String>) -> GitError {
        GitError {
            command: command.to_string(),
            detail: detail.into(),
            fix,
        }
    }

    /// An I/O error in a step vitrify takes around a git call.
    pub(crate) fn io(step: &str, path: &Path, err: std::io::Error) -> GitError {
        GitError::new(step, format!("{}: {err}", path.display()), None)
    }

    /// A git command that exited non-zero.
    fn failed(command: &str, code: Option<i32>, stderr: &str) -> GitError {
        let mut detail = tail(stderr);
        if detail.is_empty() {
            detail = match code {
                Some(code) => format!("exit status {code}"),
                None => "killed by a signal".to_string(),
            };
        }
        GitError::new(command, detail, suggest_fix(stderr))
    }
}

/// The last lines of git's stderr that say something, joined into one line:
/// the error is printed as the last line of vitrify's stderr.
fn tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .collect();
    lines[lines.len().saturating_sub(8)..].join("; ")
}

/// The fix for the git failures that have a known one.
fn suggest_fix(stderr: &str) -> Option<String> {
    if let Some(at) = stderr.find(".lock': File exists") {
        let start = stderr[..at].rfind('\'').map_or(0, |i| i + 1);
        let lock = &stderr[start..at + ".lock".len()];
        return Some(format!(
            "if no other git process is running, remove {lock} and try again"
        ));
    }
    let has = |needle: &str| stderr.contains(needle);
    if has("not a git repository") {
        return Some("run vitrify inside a git repository (`git init` makes one)".into());
    }
    if has("dubious ownership") {
        return Some("follow git's `safe.directory` advice above, then try again".into());
    }
    if has("could not read Username")
        || has("Authentication failed")
        || has("Permission denied")
        || has("terminal prompts disabled")
    {
        return Some(
            "make `git fetch origin` work from a terminal without a prompt (a credential helper or an SSH agent)"
                .into(),
        );
    }
    if has("Could not resolve host") || has("unable to access") || has("Could not read from remote")
    {
        return Some("check the network and `git remote get-url origin`".into());
    }
    None
}

/// Environment variables that would point a git call somewhere other than
/// the directory it names.
const REDIRECTING: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
];

/// One git command, ready to run.
pub(crate) struct Call<'a> {
    cmd: Command,
    label: String,
    stdin: Option<&'a [u8]>,
}

/// What a finished git command left.
pub(crate) struct Ran {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: String,
    label: String,
}

impl<'a> Call<'a> {
    /// `git -C <dir> --no-pager <args>`.
    pub(crate) fn new<I, S>(dir: &Path, args: I) -> Call<'a>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).arg("--no-pager");
        let mut label = Vec::new();
        for arg in args {
            label.push(arg.as_ref().to_string_lossy().into_owned());
            cmd.arg(arg.as_ref());
        }
        for var in REDIRECTING {
            cmd.env_remove(var);
        }
        cmd.env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .env("PAGER", "cat")
            .stdin(Stdio::null());
        Call {
            cmd,
            label: label.join(" "),
            stdin: None,
        }
    }

    pub(crate) fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.cmd.env(key, value);
        self
    }

    pub(crate) fn envs(mut self, pairs: &[(&str, &str)]) -> Self {
        for (k, v) in pairs {
            self.cmd.env(k, v);
        }
        self
    }

    /// Runs against the index file at `path` instead of the checkout's own.
    pub(crate) fn index(self, path: &Path) -> Self {
        self.env("GIT_INDEX_FILE", path)
    }

    /// Feeds `bytes` to the command's stdin.
    pub(crate) fn stdin(mut self, bytes: &'a [u8]) -> Self {
        self.stdin = Some(bytes);
        self
    }

    /// Runs the command to its end, whatever its exit status.
    pub(crate) fn run(mut self) -> Result<Ran> {
        let spawn_err = |e: std::io::Error, label: &str| {
            GitError::new(
                label,
                format!("cannot run git: {e}"),
                Some(format!(
                    "install git {MIN_VERSION} or later and put it on PATH"
                )),
            )
        };
        let output = match self.stdin {
            None => self.cmd.output().map_err(|e| spawn_err(e, &self.label))?,
            Some(bytes) => {
                self.cmd
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut child = self.cmd.spawn().map_err(|e| spawn_err(e, &self.label))?;
                let mut pipe = child.stdin.take();
                // written from its own thread: a command that answers as it
                // reads would otherwise fill its stdout while we block here
                std::thread::scope(|s| {
                    s.spawn(move || {
                        if let Some(pipe) = pipe.as_mut() {
                            let _ = pipe.write_all(bytes);
                        }
                    });
                    child.wait_with_output()
                })
                .map_err(|e| spawn_err(e, &self.label))?
            }
        };
        Ok(Ran {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            label: self.label,
        })
    }

    /// Runs the command and requires exit status 0; returns its stdout.
    pub(crate) fn ok(self) -> Result<Vec<u8>> {
        self.run()?.ok()
    }

    /// [`Call::ok`], as text with surrounding whitespace trimmed.
    pub(crate) fn text(self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.ok()?).trim().to_string())
    }
}

impl Ran {
    pub(crate) fn success(&self) -> bool {
        self.code == Some(0)
    }

    pub(crate) fn error(&self) -> GitError {
        GitError::failed(&self.label, self.code, &self.stderr)
    }

    pub(crate) fn ok(self) -> Result<Vec<u8>> {
        if self.success() {
            Ok(self.stdout)
        } else {
            Err(self.error())
        }
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }
}

/// The NUL-terminated fields of `-z` output, empty ones left out.
pub(crate) fn nul_fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&b| b == 0).filter(|f| !f.is_empty())
}

pub(crate) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A revision argument that git could take for an option.
fn check_rev(rev: &str) -> Result<()> {
    if rev.is_empty() || rev.starts_with('-') {
        return Err(GitError::new(
            "rev-parse",
            format!("not a revision: `{rev}`"),
            None,
        ));
    }
    Ok(())
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// A path for a scratch file in `dir`, unique within this machine.
pub(crate) fn temp_path(dir: &Path, kind: &str) -> PathBuf {
    let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("vitrify-{kind}-{}-{n}", std::process::id()))
}

/// An index file of vitrify's own inside a git directory, removed when
/// dropped. Calls given it through `GIT_INDEX_FILE` leave the checkout's
/// real index untouched.
pub(crate) struct TempIndex(PathBuf);

impl TempIndex {
    /// A new index in `git_dir`: a copy of `copy_of` when that file exists
    /// (so its stat data spares re-reading unchanged files), else none yet.
    pub(crate) fn new(git_dir: &Path, copy_of: Option<&Path>) -> Result<TempIndex> {
        let index = TempIndex(temp_path(git_dir, "index"));
        if let Some(src) = copy_of
            && src.exists()
        {
            std::fs::copy(src, &index.0).map_err(|e| GitError::io("copy the index", src, e))?;
        }
        Ok(index)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

/// A git version, as `git version` prints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl fmt::Display for GitVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl GitVersion {
    /// Parses `git version 2.39.5 (Apple Git-154)` or `2.45.0.windows.1`.
    pub fn parse(text: &str) -> Option<GitVersion> {
        let word = text
            .split_whitespace()
            .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))?;
        let mut parts = word.split('.').map(|p| {
            let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        });
        Some(GitVersion {
            major: parts.next()??,
            minor: parts.next().flatten().unwrap_or(0),
            patch: parts.next().flatten().unwrap_or(0),
        })
    }

    /// Refuses (exit 3) a git older than [`MIN_VERSION`], naming the
    /// feature that is missing and the fix.
    pub fn require(&self) -> anyhow::Result<()> {
        if *self >= MIN_VERSION {
            return Ok(());
        }
        Err(crate::exit::refuse(
            format!(
                "git {self} has no `merge-tree --write-tree`, which vitrify needs (git {MIN_VERSION} or later)"
            ),
            "install a newer git (https://git-scm.com/downloads) and put it first on PATH",
        ))
    }
}

/// The version of the `git` on PATH (`git version`).
pub fn version() -> Result<GitVersion> {
    let dir = std::env::temp_dir();
    let text = Call::new(&dir, ["version"]).text()?;
    GitVersion::parse(&text)
        .ok_or_else(|| GitError::new("version", format!("cannot read `{text}`"), None))
}

/// A repository, opened from one of its checkouts: the primary checkout or
/// a linked worktree. Repository-wide calls (objects, refs, worktrees, the
/// remote) run in [`Repo::toplevel`].
#[derive(Debug, Clone)]
pub struct Repo {
    toplevel: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    /// The length of an object id: 40 (SHA-1) or 64 (SHA-256).
    oid_len: usize,
    /// `GIT_AUTHOR_*`/`GIT_COMMITTER_*` fallbacks for commits, found once.
    identity: OnceLock<Vec<(&'static str, &'static str)>>,
    /// The id of the empty blob, written once.
    empty_blob: OnceLock<Oid>,
}

/// The identity commits get when git has none configured.
pub const FALLBACK_NAME: &str = "vitrify";
/// The email commits get when git has none configured.
pub const FALLBACK_EMAIL: &str = "vitrify@local";

impl Repo {
    /// Opens the repository whose checkout holds `dir`. Refuses a bare
    /// repository and a directory inside `.git`, which have no checkout.
    pub fn open(dir: &Path) -> Result<Repo> {
        let ran = Call::new(
            dir,
            [
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
                "--show-object-format",
            ],
        )
        .run()?;
        if !ran.success() {
            let mut err = ran.error();
            if ran.stderr.contains("must be run in a work tree") {
                err.fix = Some(
                    "run vitrify in a checkout of the repository, not in a bare repository or inside .git"
                        .into(),
                );
            }
            return Err(err);
        }
        let text = lossy(&ran.stdout);
        let mut lines = text.lines().map(PathBuf::from);
        match (lines.next(), lines.next(), lines.next(), lines.next()) {
            (Some(toplevel), Some(git_dir), Some(common_dir), Some(format)) => Ok(Repo {
                toplevel,
                git_dir,
                common_dir,
                oid_len: if format == Path::new("sha256") {
                    64
                } else {
                    40
                },
                identity: OnceLock::new(),
                empty_blob: OnceLock::new(),
            }),
            _ => Err(GitError::new(
                "rev-parse --show-toplevel",
                format!("unexpected output: {text}"),
                None,
            )),
        }
    }

    /// The root of the checkout the repository was opened from.
    pub fn toplevel(&self) -> &Path {
        &self.toplevel
    }

    /// That checkout's own git directory (`.git`, or
    /// `.git/worktrees/<name>` for a linked worktree).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The git directory every checkout shares: objects, refs, config.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// The id of no object, `0000…`, as long as this repository's ids.
    pub(crate) fn zero_oid(&self) -> Oid {
        "0".repeat(self.oid_len)
    }

    /// A git command run in the toplevel.
    pub(crate) fn call<'a, I, S>(&self, args: I) -> Call<'a>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Call::new(&self.toplevel, args)
    }

    /// The primary checkout: the repository's main working tree, also when
    /// the repository was opened from a linked worktree. `None` when the
    /// repository is bare and only linked worktrees have files.
    pub fn primary_checkout(&self) -> Result<Option<PathBuf>> {
        if self.common_dir.file_name() == Some(OsStr::new(".git")) {
            return Ok(self.common_dir.parent().map(Path::to_path_buf));
        }
        // a `--separate-git-dir` layout: git lists the main worktree first
        let first = self.worktrees()?.into_iter().next();
        Ok(first.filter(|w| !w.bare).map(|w| w.path))
    }

    /// The branch the primary checkout has checked out, as its short name
    /// (`main`); `None` when it is detached or there is none.
    pub fn primary_branch(&self) -> Result<Option<String>> {
        match self.primary_checkout()? {
            Some(primary) => worktree::branch_of(&primary),
            None => Ok(None),
        }
    }

    /// The object `rev` names (`rev-parse --verify`), or `None` when it
    /// names none. Add `^{commit}` to require a commit.
    pub fn rev_parse(&self, rev: &str) -> Result<Option<Oid>> {
        check_rev(rev)?;
        let ran = self.call(["rev-parse", "-q", "--verify", rev]).run()?;
        if ran.success() {
            return Ok(Some(ran.text()));
        }
        if ran.stderr.trim().is_empty() {
            return Ok(None);
        }
        Err(ran.error())
    }

    /// Whether commit `a` is an ancestor of commit `b`, or `b` itself.
    pub fn is_ancestor(&self, a: &str, b: &str) -> Result<bool> {
        check_rev(a)?;
        check_rev(b)?;
        let ran = self.call(["merge-base", "--is-ancestor", a, b]).run()?;
        match ran.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(ran.error()),
        }
    }

    /// The URL of the `origin` remote, or `None` when there is none.
    pub fn origin_url(&self) -> Result<Option<String>> {
        let ran = self.call(["config", "--get", "remote.origin.url"]).run()?;
        match ran.code {
            Some(0) => Ok(Some(ran.text())),
            Some(1) => Ok(None),
            _ => Err(ran.error()),
        }
    }

    /// Moves `name` from `old` to `new` only if it still points at `old`
    /// (`update-ref <name> <new> <old>`): the compare-and-swap that
    /// arbitrates the work branch and, without a remote, mainline.
    pub fn update_ref(&self, name: &str, new: &str, old: &str) -> Result<RefUpdate> {
        check_rev(new)?;
        check_rev(old)?;
        self.swap(name, &["update-ref", name, new, old], Some(old))
    }

    /// Creates `name` at `new` only if it does not exist yet.
    pub fn create_ref(&self, name: &str, new: &str) -> Result<RefUpdate> {
        check_rev(new)?;
        self.swap(name, &["update-ref", name, new, ""], None)
    }

    /// Deletes `name`, only if it still points at `old` when one is given.
    /// Deleting a ref that does not exist is [`RefUpdate::Updated`] when no
    /// `old` is given.
    pub fn delete_ref(&self, name: &str, old: Option<&str>) -> Result<RefUpdate> {
        match old {
            Some(old) => {
                check_rev(old)?;
                self.swap(name, &["update-ref", "-d", name, old], Some(old))
            }
            None => {
                if self.rev_parse(name)?.is_none() {
                    return Ok(RefUpdate::Updated);
                }
                self.swap(name, &["update-ref", "-d", name], None)
            }
        }
    }

    /// Points `name` at `new`, whatever it held: for refs only one writer
    /// moves, such as kept work (`refs/vitrify/partial/…`).
    pub fn set_ref(&self, name: &str, new: &str) -> Result<()> {
        check_rev(name)?;
        check_rev(new)?;
        self.call(["update-ref", name, new]).ok()?;
        Ok(())
    }

    /// Every ref under `prefix` (`refs/vitrify/partial/calc/`), with the
    /// object it points at, sorted by name.
    pub fn refs_under(&self, prefix: &str) -> Result<Vec<(String, Oid)>> {
        check_rev(prefix)?;
        let out = self
            .call(["for-each-ref", "--format=%(refname) %(objectname)", prefix])
            .text()?;
        Ok(out
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(n, o)| (n.to_string(), o.to_string()))
            .collect())
    }

    /// The raw message of a commit: everything after its header.
    pub fn commit_message(&self, commit: &str) -> Result<String> {
        check_rev(commit)?;
        let raw = self.call(["cat-file", "commit", commit]).ok()?;
        let text = lossy(&raw);
        Ok(text.split_once("\n\n").map_or("", |(_, m)| m).to_string())
    }

    /// Runs one `update-ref`; a refusal is [`RefUpdate::Moved`] when the
    /// ref does not hold what the caller expected (`expected` of `None`:
    /// absent), and an error otherwise.
    fn swap(&self, name: &str, args: &[&str], expected: Option<&str>) -> Result<RefUpdate> {
        check_rev(name)?;
        let ran = self.call(args).run()?;
        if ran.success() {
            return Ok(RefUpdate::Updated);
        }
        if ran.stderr.contains("bad name") {
            return Err(ran.error());
        }
        let current = self.rev_parse(name)?;
        let expected = match expected {
            Some(rev) => self.rev_parse(rev)?,
            None => None,
        };
        if current != expected {
            return Ok(RefUpdate::Moved { current });
        }
        Err(ran.error())
    }

    /// `GIT_AUTHOR_*` and `GIT_COMMITTER_*` values for the parts of an
    /// identity that neither the environment nor git config sets.
    pub(crate) fn identity(&self) -> &[(&'static str, &'static str)] {
        self.identity.get_or_init(|| {
            let config = self
                .call([
                    "config",
                    "--get-regexp",
                    r"^(user|author|committer)\.(name|email)$",
                ])
                .run()
                .map(|ran| lossy(&ran.stdout))
                .unwrap_or_default();
            fallback_identity(&config, |var| {
                std::env::var_os(var).is_some_and(|v| !v.is_empty())
            })
        })
    }
}

/// The outcome of a compare-and-swap on a ref.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefUpdate {
    /// The ref was moved, created or deleted.
    Updated,
    /// Nothing was changed: the ref does not hold what was expected.
    /// `current` is what it holds now (`None`: it does not exist).
    Moved { current: Option<Oid> },
}

/// The identity variables to set for a commit: for author and committer,
/// a name of [`FALLBACK_NAME`] when neither the environment
/// (`GIT_<ROLE>_NAME`) nor config (`user.name`, `<role>.name`) gives one,
/// and an email of [`FALLBACK_EMAIL`] likewise (`GIT_<ROLE>_EMAIL`, `EMAIL`,
/// `user.email`, `<role>.email`). `config` is `git config --get-regexp`
/// output; `env_set` says whether an environment variable is set.
pub fn fallback_identity(
    config: &str,
    env_set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, &'static str)> {
    let keys: Vec<&str> = config
        .lines()
        .filter_map(|l| {
            let (key, value) = l.split_once(' ')?;
            (!value.trim().is_empty()).then_some(key)
        })
        .collect();
    let configured = |key: &str| keys.iter().any(|k| k.eq_ignore_ascii_case(key));
    let mut vars = Vec::new();
    for (role, name_var, email_var) in [
        ("author", "GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL"),
        ("committer", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"),
    ] {
        if !env_set(name_var) && !configured("user.name") && !configured(&format!("{role}.name")) {
            vars.push((name_var, FALLBACK_NAME));
        }
        if !env_set(email_var)
            && !env_set("EMAIL")
            && !configured("user.email")
            && !configured(&format!("{role}.email"))
        {
            vars.push((email_var, FALLBACK_EMAIL));
        }
    }
    vars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_and_compare() {
        let v = GitVersion::parse("git version 2.39.5 (Apple Git-154)").unwrap();
        assert_eq!(v.to_string(), "2.39.5");
        assert!(v >= MIN_VERSION);
        let w = GitVersion::parse("git version 2.45.1.windows.1").unwrap();
        assert_eq!((w.major, w.minor, w.patch), (2, 45, 1));
        let old = GitVersion::parse("git version 2.37").unwrap();
        assert!(old < MIN_VERSION);
        let err = old.require().unwrap_err();
        let exit = err.downcast_ref::<crate::exit::Exit>().unwrap();
        assert_eq!(exit.code, crate::exit::REFUSED);
        assert!(exit.message.contains("merge-tree --write-tree"));
        assert!(exit.message.contains("→ install a newer git"));
        assert!(GitVersion::parse("no version here").is_none());
    }

    #[test]
    fn identity_falls_back_per_part() {
        let none = fallback_identity("", |_| false);
        assert_eq!(
            none,
            vec![
                ("GIT_AUTHOR_NAME", FALLBACK_NAME),
                ("GIT_AUTHOR_EMAIL", FALLBACK_EMAIL),
                ("GIT_COMMITTER_NAME", FALLBACK_NAME),
                ("GIT_COMMITTER_EMAIL", FALLBACK_EMAIL),
            ]
        );
        let full = "user.name Ada Lovelace\nuser.email ada@example.com\n";
        assert!(fallback_identity(full, |_| false).is_empty());
        let email_only = fallback_identity("user.email ada@example.com\n", |_| false);
        assert_eq!(
            email_only,
            vec![
                ("GIT_AUTHOR_NAME", FALLBACK_NAME),
                ("GIT_COMMITTER_NAME", FALLBACK_NAME)
            ]
        );
        let env_all = fallback_identity("", |v| v.starts_with("GIT_"));
        assert!(env_all.is_empty());
        let committer = fallback_identity("committer.name Bot\ncommitter.email b@x\n", |_| false);
        assert_eq!(
            committer,
            vec![
                ("GIT_AUTHOR_NAME", FALLBACK_NAME),
                ("GIT_AUTHOR_EMAIL", FALLBACK_EMAIL)
            ]
        );
    }

    #[test]
    fn errors_name_the_command_and_a_fix() {
        let err = GitError::failed(
            "checkout --detach",
            Some(128),
            "fatal: Unable to create '/r/.git/index.lock': File exists.\n\nAnother git process seems to be running\nhint: x\n",
        );
        assert_eq!(err.command, "checkout --detach");
        assert!(err.detail.contains("index.lock"));
        assert!(!err.detail.contains("hint:"));
        assert_eq!(
            err.fix.as_deref(),
            Some("if no other git process is running, remove /r/.git/index.lock and try again")
        );
        let shown = err.to_string();
        assert!(shown.starts_with("`git checkout --detach` failed: fatal: Unable"));
        assert!(shown.contains(" → if no other git process"));
        let quiet = GitError::failed("diff", Some(2), "");
        assert_eq!(quiet.detail, "exit status 2");
        assert_eq!(quiet.fix, None);
    }
}
