//! The calc fixture in a temporary git repository, with a temporary vitrify
//! home set up as `vitrify init` leaves it (no probe record unless asked),
//! for the `plan` and `stamp` tests. Every git call sets its own identity.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use vitrify_core::graph::Graph;
use vitrify_core::hash::GlobalRegions;
use vitrify_core::plan;
use vitrify_core::state::TestRecord;

/// A probe record in which claude works.
pub const CLAUDE_WORKS: &str = "\n[probe]\ngit = \"git version 2.40.0\"\n\n[probe.claude]\nfound = true\nheadless = [\"claude\", \"-p\"]\nprompt = \"stdin\"\n\n[probe.claude.generate]\nworks = true\n\n[probe.claude.repair]\nworks = true\n\n[probe.claude.judge]\nworks = true\n";

pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/calc")
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com");
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

pub struct Calc {
    pub tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
}

impl Calc {
    /// The calc fixture committed on `main`, without its code.
    pub fn new() -> Calc {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("repo");
        let home = base.join("home");
        copy_dir(&fixture().join("repo"), &root);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("config.toml"),
            vitrify_cli::config::DEFAULT_CONFIG,
        )
        .unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        let c = Calc { tmp, root, home };
        c.commit("calc");
        c
    }

    /// Adds a probe record to the home's `config.toml`.
    pub fn with_probe(&self, record: &str) {
        let path = self.home.join("config.toml");
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(record);
        std::fs::write(path, text).unwrap();
    }

    pub fn commit(&self, message: &str) {
        git(&self.root, &["add", "-A"]);
        git(
            &self.root,
            &["commit", "-q", "--allow-empty", "-m", message],
        );
    }

    pub fn head(&self) -> String {
        git(&self.root, &["rev-parse", "HEAD"])
    }

    /// Back to `commit`, the working tree included.
    pub fn reset(&self, commit: &str) {
        git(&self.root, &["reset", "-q", "--hard", commit]);
        git(&self.root, &["clean", "-q", "-fd"]);
    }

    pub fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }

    /// Appends a line to a file.
    pub fn append(&self, rel: &str, line: &str) {
        let mut text = self.read(rel);
        text.push_str(line);
        self.write(rel, &text);
    }

    /// Copies the reference solution in: every unit's code.
    pub fn add_code(&self) {
        copy_dir(&fixture().join("reference"), &self.root);
    }

    /// The binary, run in the repository with this home.
    pub fn vitrify(&self) -> assert_cmd::Command {
        let mut c = assert_cmd::Command::cargo_bin("vitrify").unwrap();
        c.current_dir(&self.root).env("VITRIFY_HOME", &self.home);
        for (k, _) in std::env::vars() {
            if k.starts_with("VITRIFY_") && k != "VITRIFY_HOME" {
                c.env_remove(k);
            }
        }
        c
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.vitrify().args(args).output().unwrap()
    }

    /// `vitrify plan`'s stdout, which must exit 0.
    pub fn plan(&self) -> String {
        let out = self.run(&["plan"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        stdout(&out)
    }

    /// What a passing run leaves on mainline: the code, and in `state.json`
    /// every unit's trace and code hash and the SDD's test record. Committed.
    pub fn publish(&self) {
        self.add_code();
        let repo = vitrify_cli::git::Repo::open(&self.root).unwrap();
        let (model, mut loader) = vitrify_cli::specs::working_tree(&repo).unwrap();
        let graph = Graph::from_repo(&model);
        let regions = GlobalRegions::load(&model, &mut loader).unwrap();
        let p = plan::plan(&model, &graph, &regions);
        let sdd = model.sdd("calc").unwrap();
        let sp = p.sdd("calc").unwrap();
        let mut st = sdd.state.clone().unwrap_or_default();
        for u in &sp.units {
            st.set_trace(&u.id, u.trace.clone());
            st.set_code(&u.id, u.code.clone());
        }
        st.set_test(TestRecord {
            key: sp.test_key.clone(),
            run: "run-20261127T101500Z-p4242".into(),
            seconds: 42,
        });
        self.write("specs/calc/state.json", &st.to_json());
        self.commit("vitrify: publish calc");
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}
