//! A machine for tests: a temporary vitrify home, a working directory, and
//! a bin directory where the stub-worker stands in for the harness CLIs
//! under the names `claude`, `codex` and `opencode`. Nothing reaches a
//! model or the real `~/.vitrify`.
//!
//! Use it from a test crate with `mod setup_kit;`:
//!
//! ```ignore
//! let m = setup_kit::Machine::new(&["claude"]);
//! m.set_up();                       // `vitrify init`, which must succeed
//! m.vitrify().arg("plan").assert().success();
//! ```
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

/// The settings variables a developer's shell might set; tests clear them.
pub const SETTING_VARS: [&str; 10] = [
    "VITRIFY_MAINLINE",
    "VITRIFY_AUTHORING_APPROVAL",
    "VITRIFY_RUN_WORKERS",
    "VITRIFY_RUN_JOBS",
    "VITRIFY_RUN_SESSION_TIMEOUT_MINUTES",
    "VITRIFY_RUN_REPAIR_ATTEMPTS",
    "VITRIFY_RUN_REPAIR_CYCLES",
    "VITRIFY_RUN_WORKTREE_DIR",
    "VITRIFY_LINT_READSET_BUDGET_BYTES",
    "VITRIFY_HARNESS_PREFERRED",
];

/// The stub-worker binary, built once per test process and copied aside,
/// so a later build that relinks `target/debug/stub-worker` cannot pull it
/// from under a running test.
pub fn stub_worker() -> &'static Path {
    static STUB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    let (_, path) = STUB.get_or_init(|| {
        let vitrify = PathBuf::from(env!("CARGO_BIN_EXE_vitrify"));
        let built = vitrify.with_file_name("stub-worker");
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

/// Makes `dir` a bin directory holding the stub under each of `names`.
pub fn stub_bin(dir: &Path, names: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    for name in names {
        let link = dir.join(name);
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(stub_worker(), &link).unwrap();
    }
}

pub struct Machine {
    pub tmp: tempfile::TempDir,
    /// `VITRIFY_HOME`.
    pub home: PathBuf,
    /// The stub harness CLIs.
    pub bin: PathBuf,
    /// The working directory commands run in.
    pub cwd: PathBuf,
    /// More variables for every command, `STUB_*` among them.
    pub env: Vec<(String, String)>,
}

impl Machine {
    /// A machine with the stub installed as each of `harnesses`, and a home
    /// `vitrify init` has not set up.
    pub fn new(harnesses: &[&str]) -> Machine {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, bin, cwd) = (root.join("vhome"), root.join("bin"), root.join("work"));
        std::fs::create_dir_all(&cwd).unwrap();
        stub_bin(&bin, harnesses);
        Machine {
            tmp,
            home,
            bin,
            cwd,
            env: Vec::new(),
        }
    }

    /// Sets a variable for every later command.
    pub fn with_env(&mut self, key: &str, value: &str) -> &mut Machine {
        self.env.retain(|(k, _)| k != key);
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    /// PATH: the stub bin directory, then the system's, for git and sh.
    pub fn path_var(&self) -> String {
        format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", self.bin.display())
    }

    fn prepare(&self, c: &mut Command) {
        c.current_dir(&self.cwd)
            .env("VITRIFY_HOME", &self.home)
            .env("PATH", self.path_var())
            .env("VITRIFY_PROBE_TIMEOUT_SECS", "20");
        for var in SETTING_VARS {
            c.env_remove(var);
        }
        for (k, _) in std::env::vars() {
            if k.starts_with("STUB_") {
                c.env_remove(k);
            }
        }
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
    }

    /// `vitrify` on this machine, as an assert_cmd command.
    pub fn vitrify(&self) -> assert_cmd::Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        self.prepare(&mut c);
        assert_cmd::Command::from_std(c)
    }

    /// `vitrify <args>` with `answer` on stdin, or a closed stdin for `None`.
    pub fn run_with_stdin(&self, args: &[&str], answer: Option<&str>) -> Output {
        use std::io::Write;
        let mut c = Command::new(env!("CARGO_BIN_EXE_vitrify"));
        self.prepare(&mut c);
        c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        match answer {
            Some(a) => {
                let mut child = c.stdin(Stdio::piped()).spawn().unwrap();
                child.stdin.take().unwrap().write_all(a.as_bytes()).unwrap();
                child.wait_with_output().unwrap()
            }
            None => c.stdin(Stdio::null()).output().unwrap(),
        }
    }

    /// `vitrify init`, which must succeed: the home is set up and the
    /// record says the installed stubs work.
    pub fn set_up(&self) {
        self.vitrify().arg("init").assert().success();
    }

    pub fn config_path(&self) -> PathBuf {
        self.home.join("config.toml")
    }

    pub fn config_text(&self) -> String {
        std::fs::read_to_string(self.config_path()).unwrap()
    }

    pub fn config(&self) -> toml::Table {
        self.config_text().parse().unwrap()
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
