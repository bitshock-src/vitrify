//! Temporary copies of the calc fixture for the landing and publishing
//! tests: a repository on `main`, optionally with a bare `origin`, the run
//! context landing and publishing borrow, and sessions faked by writing
//! files into pool worktrees. Every git call made here sets its own
//! identity, so no test depends on the machine's git config.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};

use tempfile::TempDir;
use vitrify_cli::engine::job::{Guarded, LandOutput, RepoLock, Role, UnitRef};
use vitrify_cli::engine::land::{self, RepoCtx};
use vitrify_cli::git::Repo;
use vitrify_cli::specs;
use vitrify_core::spec;
use vitrify_core::state::State;

pub const JOB: &str = "run-20261127T101500Z-p4242";

/// Runs git in `dir` with a fixed identity; requires success; returns
/// trimmed stdout.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("LC_ALL", "C");
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

pub fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/calc")
        .join(rel)
}

/// The reference solution's text of a repository path.
pub fn reference(path: &str) -> String {
    std::fs::read_to_string(fixture("reference").join(path)).unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// What a fake session does to one path: write this text, or delete it.
pub type Edit<'a> = (&'a str, Option<&'a str>);

/// One calc repository and the context of the run working in it.
pub struct Fx {
    pub tmp: TempDir,
    pub root: PathBuf,
    pub origin: Option<PathBuf>,
    pub repo: Repo,
    pub lock: RepoLock,
    pub specs: RwLock<Arc<spec::Repo>>,
    pub recorded: Mutex<BTreeMap<String, State>>,
    pub run_base: String,
    pub push: bool,
}

impl Fx {
    /// calc on `main`, no remote, the run started (work branch made).
    pub fn calc() -> Fx {
        Fx::new(false)
    }

    /// calc with a bare `origin` it was pushed to; the run publishes by
    /// pushing.
    pub fn calc_with_origin() -> Fx {
        Fx::new(true)
    }

    fn new(origin: bool) -> Fx {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("repo");
        copy_dir(&fixture("repo"), &root);
        git(&root, &["init", "-q", "-b", "main"]);
        // hooks of the tests' own, whatever the machine's config says
        let hooks = root.join(".git/hooks");
        git(
            &root,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "initial"]);
        let origin = origin.then(|| {
            let origin = base.join("origin.git");
            git(
                &base,
                &[
                    "init",
                    "-q",
                    "--bare",
                    "-b",
                    "main",
                    origin.to_str().unwrap(),
                ],
            );
            git(
                &root,
                &["remote", "add", "origin", origin.to_str().unwrap()],
            );
            git(&root, &["push", "-q", "-u", "origin", "main"]);
            origin
        });
        let repo = Repo::open(&root).unwrap();
        let head = git(&root, &["rev-parse", "HEAD"]);
        let (model, _) = specs::at_commit(&repo, &head).unwrap();
        let mut fx = Fx {
            tmp,
            root,
            push: origin.is_some(),
            origin,
            repo,
            lock: Arc::new(Mutex::new(Guarded {
                work: head.clone(),
                seq: 0,
                tip: head.clone(),
            })),
            specs: RwLock::new(Arc::new(model)),
            recorded: Mutex::new(BTreeMap::new()),
            run_base: head,
        };
        fx.restart();
        fx
    }

    /// A new run: the mainline head read again, the work branch carried over
    /// with nothing.
    pub fn restart(&mut self) {
        self.reset_to_mainline();
        let prev = land::previous_work(&self.repo).unwrap();
        land::carry_over(&self.ctx(), prev.as_ref(), &[], None).unwrap();
    }

    /// The run's context at the mainline head, the work branch untouched.
    pub fn reset_to_mainline(&mut self) {
        let head = if self.push {
            git(&self.root, &["fetch", "-q", "origin"]);
            git(&self.root, &["rev-parse", "refs/remotes/origin/main"])
        } else {
            git(&self.root, &["rev-parse", "refs/heads/main"])
        };
        let (model, _) = specs::at_commit(&self.repo, &head).unwrap();
        let recorded = model
            .sdds
            .iter()
            .filter_map(|s| Some((s.slug.clone(), s.state.clone()?)))
            .collect();
        *self.recorded.lock().unwrap() = recorded;
        *self.specs.write().unwrap() = Arc::new(model);
        let mut g = self.lock.lock().unwrap();
        g.work = head.clone();
        g.seq = 0;
        g.tip = head.clone();
        drop(g);
        self.run_base = head;
    }

    pub fn ctx(&self) -> RepoCtx<'_> {
        RepoCtx {
            repo: &self.repo,
            lock: &self.lock,
            job: JOB,
            mainline: "main",
            push: self.push,
            run_base: &self.run_base,
            specs: &self.specs,
            recorded: &self.recorded,
        }
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    pub fn work(&self) -> String {
        self.git(&["rev-parse", land::WORK_REF])
    }

    pub fn main(&self) -> String {
        self.git(&["rev-parse", "refs/heads/main"])
    }

    /// A file at a revision, `None` when it has none.
    pub fn show(&self, rev: &str, path: &str) -> Option<String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["show", &format!("{rev}:{path}")])
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).unwrap())
    }

    pub fn state_at(&self, rev: &str) -> State {
        State::parse(&self.show(rev, "specs/calc/state.json").unwrap()).unwrap()
    }

    pub fn message(&self, rev: &str) -> String {
        self.git(&["log", "-1", "--format=%B", rev])
    }

    /// A pool worktree in `slot` at `base`, edited as a session would.
    pub fn session_at(&self, slot: usize, base: &str, edits: &[Edit]) -> PathBuf {
        let dir = self
            .tmp
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("wt/s{slot}"));
        let wt = self.repo.worktree_at(&dir, base).unwrap();
        for (path, text) in edits {
            match text {
                Some(text) => write(wt.path(), path, text),
                None => std::fs::remove_file(wt.path().join(path)).unwrap(),
            }
        }
        dir
    }

    /// A session of `unit` at the work head, landed.
    pub fn land(&self, unit: &str, role: Role, edits: &[Edit]) -> LandOutput {
        let base = self.work();
        let wt = self.session_at(0, &base, edits);
        land::land(&self.ctx(), &UnitRef::new("calc", unit), role, &wt, &base).unwrap()
    }

    /// A generate session of `unit` that writes the reference solution of
    /// `path`, landed.
    pub fn land_reference(&self, unit: &str, path: &str) -> LandOutput {
        let text = reference(path);
        self.land(unit, Role::Generate, &[(path, Some(&text))])
    }

    /// Every calc unit landed with the reference solution.
    pub fn land_all(&self) -> LandOutput {
        self.land_reference("U-001", "calc/errors.py");
        self.land_reference("U-002", "calc/tokenizer.py");
        self.land_reference("U-003", "calc/evaluator.py");
        self.land_reference("U-004", "calc/__main__.py")
    }

    /// A commit on local `main` in the primary checkout.
    pub fn commit_on_main(&self, path: &str, text: &str) -> String {
        write(&self.root, path, text);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", &format!("edit {path}")]);
        self.main()
    }

    /// A clone of origin elsewhere, for someone else's pushes.
    pub fn other_clone(&self) -> PathBuf {
        let base = self.tmp.path().canonicalize().unwrap();
        let other = base.join("other");
        let origin = self.origin.as_ref().unwrap();
        git(
            &base,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        other
    }

    /// Someone else pushes a commit writing `path` to origin's `main`.
    pub fn push_foreign(&self, other: &Path, path: &str, text: &str) -> String {
        git(other, &["pull", "-q", "--ff-only", "origin", "main"]);
        write(other, path, text);
        git(other, &["add", "-A"]);
        git(other, &["commit", "-q", "-m", &format!("foreign {path}")]);
        git(other, &["push", "-q", "origin", "HEAD:main"]);
        git(other, &["rev-parse", "HEAD"])
    }
}
