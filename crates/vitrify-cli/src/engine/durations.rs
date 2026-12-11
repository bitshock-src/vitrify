//! `.vitrify/durations.json`: how long each command of each SDD last took
//! on this machine.
//!
//! ```json
//! {
//!   "format": 1,
//!   "sdds": {
//!     "calc": {
//!       "build": {"millis": 1200, "exit": 0, "at": "2026-12-10T10:15:00Z", "job": "run-…"},
//!       "row: python3 -m unittest tests/test_cli.py": {"millis": 800, "exit": 1, "at": "…", "job": "run-…"}
//!     }
//!   }
//! }
//! ```
//!
//! Per SDD and per step (`bootstrap`, `build`, `lint`, `test`, and each row
//! by its command), the last duration in milliseconds, its exit status,
//! when it ran and the job that ran it. The run writes it after every test
//! step that was not cancelled, and serves it to sessions, whose check tool
//! refuses a command that last took longer than `run.check_seconds`.
//! Durations describe the machine, so the file is machine-local and never
//! committed; `state.json` keeps only each SDD's `test.seconds`. A file of
//! another format is replaced.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The format of `durations.json`.
pub const FORMAT: u32 = 1;

/// One command's last run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub millis: u64,
    pub exit: i32,
    /// UTC time it ended.
    pub at: String,
    pub job: String,
}

/// The whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Durations {
    pub format: u32,
    /// By slug, then by step key ([`key`]).
    #[serde(default)]
    pub sdds: BTreeMap<String, BTreeMap<String, Last>>,
}

impl Default for Durations {
    fn default() -> Durations {
        Durations {
            format: FORMAT,
            sdds: BTreeMap::new(),
        }
    }
}

/// The key a step is kept under: its name for the four commands, `row:
/// <command>` for a row, since a pass's `row-<k>` numbering depends on the
/// pass.
pub fn key(step: &str, command: &str) -> String {
    match step {
        "bootstrap" | "build" | "lint" | "test" => step.to_string(),
        _ => format!("row: {command}"),
    }
}

/// `<root>/.vitrify/durations.json`.
pub fn path(root: &Path) -> PathBuf {
    super::runs::vitrify_dir(root).join("durations.json")
}

impl Durations {
    /// The file under `root`; a missing one, one that does not parse and one
    /// of another format all read as empty.
    pub fn load(root: &Path) -> Durations {
        fs_err::read_to_string(path(root))
            .ok()
            .and_then(|t| serde_json::from_str::<Durations>(&t).ok())
            .filter(|d| d.format == FORMAT)
            .unwrap_or_default()
    }

    /// Writes the file through a temporary file and a rename.
    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        super::runs::ensure_vitrify_dir(root)?;
        let to = path(root);
        let tmp = to.with_extension("json.tmp");
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        fs_err::write(&tmp, text)?;
        fs_err::rename(&tmp, &to)?;
        Ok(())
    }

    /// Records a step that ended.
    pub fn record(&mut self, sdd: &str, step: &str, command: &str, last: Last) {
        self.sdds
            .entry(sdd.to_string())
            .or_default()
            .insert(key(step, command), last);
    }

    /// The last run of a step of an SDD.
    pub fn last(&self, sdd: &str, step: &str, command: &str) -> Option<&Last> {
        self.sdds.get(sdd)?.get(&key(step, command))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_kept_by_name_and_rows_by_command() {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = Durations::load(tmp.path());
        assert_eq!(d, Durations::default());
        let last = |millis| Last {
            millis,
            exit: 0,
            at: "2026-12-10T10:15:00Z".into(),
            job: "run-1".into(),
        };
        d.record("calc", "test", "make test", last(372_000));
        d.record("calc", "row-1", "pytest tests/a.py", last(800));
        d.record("calc", "row-7", "pytest tests/a.py", last(900));
        d.save(tmp.path()).unwrap();
        let back = Durations::load(tmp.path());
        assert_eq!(back.last("calc", "test", "").unwrap().millis, 372_000);
        assert_eq!(
            back.last("calc", "row-2", "pytest tests/a.py")
                .unwrap()
                .millis,
            900
        );
        // another format is replaced
        fs_err::write(path(tmp.path()), "{\"format\": 9, \"sdds\": {}}").unwrap();
        assert_eq!(Durations::load(tmp.path()), Durations::default());
    }
}
