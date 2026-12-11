//! The end-to-end harness: a fixture repository in a temporary directory,
//! committed on `main`, with a vitrify home `vitrify init` set up, and the
//! stub-worker on PATH as `claude` (`codex` and `opencode` are absent). Every
//! command it runs gets the same environment: the git identity, the home,
//! PATH, the run settings and the stub's `STUB_*` variables. Nothing reaches
//! a model, the network or the real `~/.vitrify`.
//!
//! ```ignore
//! mod support;
//! let mut env = support::Env::calc();
//! env.script("calc:U-004#1=defect:row");
//! let out = env.run();
//! assert!(env.events().iter().any(|e| e["event"] == "published"));
//! ```
//!
//! [`Env::ctx`] builds a [`RunCtx`] over the same repository, for tests that
//! drive the executors in-process.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use vitrify_cli::engine::exec::RunCtx;
use vitrify_cli::engine::job::Guarded;
use vitrify_cli::engine::pool::{CommandPool, SessionPool, TestCheckouts};
use vitrify_cli::engine::runs;
use vitrify_cli::{config, git, harness, specs};

/// The settings variables a developer's shell might set; cleared for every
/// command.
const SETTING_VARS: [&str; 10] = [
    "VITRIFY_MAINLINE",
    "VITRIFY_AUTHORING_APPROVAL",
    "VITRIFY_RUN_WORKERS",
    "VITRIFY_RUN_JOBS",
    "VITRIFY_RUN_REPAIR_CYCLES",
    "VITRIFY_RUN_STALL_SECONDS",
    "VITRIFY_RUN_CHECK_SECONDS",
    "VITRIFY_RUN_WORKTREE_DIR",
    "VITRIFY_LINT_READSET_BUDGET_BYTES",
    "VITRIFY_HARNESS_PREFERRED",
];

const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Test"),
    ("GIT_AUTHOR_EMAIL", "test@example.com"),
    ("GIT_COMMITTER_NAME", "Test"),
    ("GIT_COMMITTER_EMAIL", "test@example.com"),
];

/// The repository's `fixtures/` directory.
pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// The stub-worker binary, built once per test process and copied aside,
/// so a later build that relinks it cannot pull it from under a test.
pub fn stub_worker() -> &'static Path {
    static STUB: OnceLock<(TempDir, PathBuf)> = OnceLock::new();
    let (_, path) = STUB.get_or_init(|| {
        let built = PathBuf::from(env!("CARGO_BIN_EXE_vitrify")).with_file_name("stub-worker");
        let status = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "stub-worker"])
            .status()
            .expect("cargo runs");
        assert!(status.success(), "cannot build stub-worker");
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("stub-worker");
        std::fs::copy(&built, &copy).expect("stub-worker was built");
        (dir, copy)
    });
    path
}

/// `bin/`: the stub as `claude`, `codex` and `opencode` as not installed.
fn make_bin(bin: &Path) {
    std::fs::create_dir_all(bin).unwrap();
    std::os::unix::fs::symlink(stub_worker(), bin.join("claude")).unwrap();
    for absent in ["codex", "opencode"] {
        let path = bin.join(absent);
        std::fs::write(&path, "#!/bin/sh\nexit 127\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// What follows `bin/` on every command's PATH: the test process's own, so
/// the fixtures' commands find the interpreter the developer uses (macOS's
/// `/usr/bin/python3` is older than trio's `b` accepts); the system
/// directories when it has none. `bin/` comes first, so the stub is always
/// the `claude` found.
fn system_path() -> String {
    std::env::var("PATH")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| {
            "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin".to_string()
        })
}

/// A home `vitrify init` set up once with the stub as `claude`; each Env
/// copies its `config.toml`.
fn template_home() -> &'static Path {
    static HOME: OnceLock<(TempDir, PathBuf)> = OnceLock::new();
    let (_, home) = HOME.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (bin, home, cwd) = (root.join("bin"), root.join("home"), root.join("cwd"));
        make_bin(&bin);
        std::fs::create_dir_all(&cwd).unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        c.arg("init")
            .current_dir(&cwd)
            .env("VITRIFY_HOME", &home)
            .env("PATH", format!("{}:{}", bin.display(), system_path()))
            .env("VITRIFY_PROBE_TIMEOUT_SECS", "20")
            .stdin(Stdio::null());
        clear_vars(&mut c);
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "vitrify init: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (tmp, home)
    });
    home
}

fn clear_vars(c: &mut Command) {
    for var in SETTING_VARS {
        c.env_remove(var);
    }
    for (k, _) in std::env::vars() {
        if k.starts_with("STUB_") || k.starts_with("GIT_") {
            c.env_remove(k);
        }
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

pub struct Env {
    pub tmp: TempDir,
    /// The primary checkout, on `main`.
    pub repo: PathBuf,
    /// The bare `origin`, after [`Env::with_origin`].
    pub origin: Option<PathBuf>,
    /// `VITRIFY_HOME`.
    pub home: PathBuf,
    pub bin: PathBuf,
    /// `run.worktree_dir`.
    pub worktrees: PathBuf,
    /// Every command's environment, on top of a cleared one.
    pub env: Vec<(String, String)>,
    /// The fixture's directory, `fixtures/<name>`.
    pub fixture: PathBuf,
}

impl Env {
    /// `fixtures/calc`.
    pub fn calc() -> Env {
        Env::fixture("calc")
    }

    /// `fixtures/trio`.
    pub fn trio() -> Env {
        Env::fixture("trio")
    }

    /// `fixtures/<name>`: its `repo/` committed on `main`, its `reference/`
    /// for the stub.
    pub fn fixture(name: &str) -> Env {
        let fixture = fixtures().join(name).canonicalize().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (repo, home, bin) = (root.join("repo"), root.join("home"), root.join("bin"));
        copy_tree(&fixture.join("repo"), &repo);
        make_bin(&bin);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::copy(
            template_home().join("config.toml"),
            home.join("config.toml"),
        )
        .unwrap();
        let worktrees = root.join("wt");
        let mut env: Vec<(String, String)> = IDENTITY
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let path = |p: &Path| p.display().to_string();
        env.extend(
            [
                ("VITRIFY_HOME", path(&home)),
                ("PATH", format!("{}:{}", bin.display(), system_path())),
                ("VITRIFY_HARNESS_PREFERRED", "claude".into()),
                ("VITRIFY_RUN_WORKTREE_DIR", path(&worktrees)),
                ("VITRIFY_RUN_JOBS", "4".into()),
                ("VITRIFY_PROBE_TIMEOUT_SECS", "20".into()),
                ("STUB_REFERENCE", path(&fixture.join("reference"))),
                ("STUB_STATE", path(&root.join("stub-state"))),
                ("STUB_LOG", path(&root.join("stub.log"))),
            ]
            .map(|(k, v)| (k.to_string(), v)),
        );
        let e = Env {
            tmp,
            repo,
            origin: None,
            home,
            bin,
            worktrees,
            env,
            fixture,
        };
        e.git(&["init", "-q", "-b", "main"]);
        e.commit_all("the fixture");
        e
    }

    /// Adds a bare `origin` holding `main`, which `main` tracks.
    pub fn with_origin(mut self) -> Env {
        let origin = self.tmp.path().canonicalize().unwrap().join("origin.git");
        self.git(&[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &origin.display().to_string(),
        ]);
        self.git(&["remote", "add", "origin", &origin.display().to_string()]);
        self.git(&["push", "-q", "-u", "origin", "main"]);
        self.origin = Some(origin);
        self
    }

    /// Sets `STUB_SCRIPT`.
    pub fn script(&mut self, rules: &str) -> &mut Env {
        self.set("STUB_SCRIPT", rules)
    }

    /// Sets a variable for every later command.
    pub fn set(&mut self, k: &str, v: &str) -> &mut Env {
        self.env.retain(|(key, _)| key != k);
        self.env.push((k.to_string(), v.to_string()));
        self
    }

    pub fn var(&self, k: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }

    fn prepare(&self, c: &mut Command) {
        c.current_dir(&self.repo);
        clear_vars(c);
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
    }

    /// `vitrify <args>` in the repository.
    pub fn vitrify(&self, args: &[&str]) -> assert_cmd::Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        self.prepare(&mut c);
        c.args(args);
        assert_cmd::Command::from_std(c)
    }

    /// `vitrify run`, to its end.
    pub fn run(&self) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        self.prepare(&mut c);
        c.arg("run").stdin(Stdio::null()).output().unwrap()
    }

    /// `vitrify run`, started and left running.
    pub fn spawn_run(&self) -> Child {
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        self.prepare(&mut c);
        c.arg("run")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Waits until `pred` holds for the last run's events; panics after
    /// `secs` seconds.
    pub fn wait_events(&self, pred: impl Fn(&[serde_json::Value]) -> bool, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            if pred(&self.events()) {
                return;
            }
            assert!(
                Instant::now() < until,
                "the events never matched in {secs}s: {:#?}",
                self.events()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// `git <args>` in the repository, which must succeed: its stdout,
    /// trimmed.
    pub fn git(&self, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.args(args);
        self.prepare(&mut c);
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Writes `s` to `p` in the primary checkout.
    pub fn write(&self, p: &str, s: &str) {
        let path = self.repo.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, s).unwrap();
    }

    pub fn read(&self, p: &str) -> Option<String> {
        std::fs::read_to_string(self.repo.join(p)).ok()
    }

    /// Commits everything in the primary checkout.
    pub fn commit_all(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// The directory of SDD `slug` at the mainline head.
    pub fn sdd_dir(&self, slug: &str) -> String {
        let files = self.git(&["ls-tree", "-r", "--name-only", "main"]);
        files
            .lines()
            .filter(|p| *p == "sdd.md" || p.ends_with("/sdd.md"))
            .find(|p| {
                self.git(&["show", &format!("main:{p}")])
                    .lines()
                    .any(|l| l.trim() == format!("sdd: {slug}"))
            })
            .map(|p| {
                p.strip_suffix("sdd.md")
                    .unwrap()
                    .trim_end_matches('/')
                    .to_string()
            })
            .unwrap_or_else(|| panic!("no SDD {slug} on main"))
    }

    /// SDD `slug`'s `state.json` at the mainline head.
    pub fn state(&self, slug: &str) -> serde_json::Value {
        let dir = self.sdd_dir(slug);
        serde_json::from_str(&self.git(&["show", &format!("main:{dir}/state.json")])).unwrap()
    }

    /// The last run's directory.
    pub fn last_run(&self) -> Option<PathBuf> {
        runs::latest_run(&self.repo)
            .unwrap()
            .map(|r| r.path().to_path_buf())
    }

    /// The last run's events.
    pub fn events(&self) -> Vec<serde_json::Value> {
        let Some(dir) = self.last_run() else {
            return Vec::new();
        };
        std::fs::read_to_string(dir.join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The last run's report.
    pub fn report(&self) -> String {
        self.last_run()
            .and_then(|d| std::fs::read_to_string(d.join("report.txt")).ok())
            .unwrap_or_default()
    }

    /// The last run's prompts, `(file stem, text)`, by name.
    pub fn prompts(&self) -> Vec<(String, String)> {
        let Some(dir) = self.last_run() else {
            return Vec::new();
        };
        let mut out: Vec<(String, String)> = std::fs::read_dir(dir.join("sessions"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "prompt"))
                    .map(|p| {
                        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
                        (name, std::fs::read_to_string(&p).unwrap())
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    /// The stub's log, one line per invocation start and end.
    pub fn stub_log(&self) -> Vec<String> {
        let path = self.var("STUB_LOG").map(PathBuf::from).unwrap();
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A run context over the repository at the mainline head, as `run`
    /// would build it, for driving the executors in-process. The settings
    /// come from the home and this Env's variables; the harness is the
    /// recorded stub, called by its path, with every `STUB_*` variable set
    /// through its role profiles (a test process shares one environment).
    pub fn ctx(&self, job: &str) -> RunCtx {
        let config = config::load(&self.home, Some(&self.repo), &self.env).unwrap();
        let mut selected =
            harness::select(&config.settings, &config.probe, &config.profiles).unwrap();
        selected.headless[0] = self.bin.join("claude").display().to_string();
        for role in [&mut selected.profile.generate, &mut selected.profile.repair] {
            for (k, v) in self.env.iter().filter(|(k, _)| k.starts_with("STUB_")) {
                role.env.insert(k.clone(), v.clone());
            }
        }
        let repo = git::Repo::open(&self.repo).unwrap();
        let head = repo.rev_parse("main").unwrap().unwrap();
        let (model, _) = specs::at_commit(&repo, &head).unwrap();
        let recorded: BTreeMap<String, vitrify_core::state::State> = model
            .sdds
            .iter()
            .filter_map(|s| s.state.clone().map(|st| (s.slug.clone(), st)))
            .collect();
        let run_dir = runs::RunDir::create(&self.repo, job).unwrap();
        let settings = config.settings.clone();
        RunCtx {
            control: Arc::new(vitrify_cli::engine::control::Control::new(
                std::env::temp_dir()
                    .join(format!("vitrify-test-{}-{job}", std::process::id()))
                    .join("control.sock"),
            )),
            durations: Arc::new(Mutex::new(Default::default())),
            notes: Arc::new(vitrify_cli::engine::notes::NotesLog::new(run_dir.path())),
            job: job.to_string(),
            run_dir: run_dir.path().to_path_buf(),
            mainline: "main".into(),
            push: false,
            run_base: head.clone(),
            specs: RwLock::new(Arc::new(model)),
            recorded: Mutex::new(recorded),
            lock: Arc::new(Mutex::new(Guarded {
                work: head.clone(),
                seq: 0,
                tip: head,
            })),
            pool: SessionPool::new(self.worktrees.clone(), settings.run.workers),
            tests: TestCheckouts::new(self.worktrees.clone()),
            tokens: CommandPool::new(settings.run.jobs),
            started: Instant::now(),
            harness: selected,
            settings,
            repo,
        }
    }
}
