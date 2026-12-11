//! `run.json`: the snapshot `vitrify status` reads. The run rewrites it
//! whole, atomically, whenever something it shows changes. Its `format` is
//! [`super::events::FORMAT`]; a `run.json` of 0.10.0 has none, counts as
//! format 1 and is not read ([`read_format`]).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use super::events::Role;
use super::report::{Report, RoleLine, WorkRef};
use crate::exit;

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    Running,
    /// Ended `Complete.`
    Complete,
    /// Ended `Blocked.`
    Blocked,
    Interrupted,
    /// Ended by an error.
    Failed,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            RunState::Running => "running",
            RunState::Complete => "complete",
            RunState::Blocked => "blocked",
            RunState::Interrupted => "interrupted",
            RunState::Failed => "failed",
        }
    }

    /// The exit status of `vitrify run` in this state; none while running.
    pub fn exit_status(self) -> Option<u8> {
        match self {
            RunState::Running => None,
            RunState::Complete => Some(exit::OK),
            RunState::Blocked => Some(exit::FINDINGS),
            RunState::Interrupted => Some(exit::INTERRUPTED),
            RunState::Failed => Some(exit::ERROR),
        }
    }
}

/// What an SDD is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// A unit of it is in a session, or waits for one.
    Generating,
    /// A test pass is running.
    Testing,
    /// A repair is in a session or waits for one.
    Repairing,
    /// Its publish commit is being built and moved onto mainline.
    Publishing,
    /// Not due: it waits for its own or an upstream SDD's work.
    Waiting,
    Published,
    Blocked,
    /// Nothing to do.
    Clean,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Generating => "generating",
            Phase::Testing => "testing",
            Phase::Repairing => "repairing",
            Phase::Publishing => "publishing",
            Phase::Waiting => "waiting",
            Phase::Published => "published",
            Phase::Blocked => "blocked",
            Phase::Clean => "clean",
        }
    }
}

/// One SDD's row of the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SddStatus {
    pub phase: Phase,
    /// Test passes finished in this run.
    pub passes: u32,
}

/// A process group the run spawned that has not ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessGroup {
    pub pgid: i32,
    /// What runs in it, e.g. `generate calc:U-004` or `test calc`.
    pub label: String,
}

/// A session that is running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInFlight {
    pub sdd: String,
    /// Empty for a repair of a whole SDD.
    #[serde(default)]
    pub unit: String,
    pub role: Role,
    pub attempt: u32,
    /// UTC time it started.
    pub since: String,
}

/// A step of a test pass that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailingStep {
    pub sdd: String,
    pub step: String,
    pub command: String,
    /// The step's log file, relative to the repository root.
    pub log: String,
}

/// The whole of `run.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// [`super::events::FORMAT`].
    pub format: u32,
    pub job: String,
    pub pid: u32,
    /// Process groups spawned and not yet ended; a dead run's survivors are
    /// the ones still alive.
    #[serde(default)]
    pub process_groups: Vec<ProcessGroup>,
    pub started: String,
    pub ended: Option<String>,
    pub state: RunState,
    pub exit: Option<u8>,
    /// `repair`, or `handoff` for `vitrify run --handoff`.
    pub mode: String,
    pub mainline: String,
    pub remote: Option<String>,
    pub harness: String,
    /// Each role's model, effort, brief and tools.
    #[serde(default)]
    pub roles: Vec<RoleLine>,
    pub workers: u32,
    pub jobs: u32,
    /// By slug.
    #[serde(default)]
    pub sdds: BTreeMap<String, SddStatus>,
    #[serde(default)]
    pub sessions: Vec<SessionInFlight>,
    #[serde(default)]
    pub failing: Vec<FailingStep>,
    /// Each handoff bundle written, by slug: its path from the repository
    /// root.
    #[serde(default)]
    pub handoff: BTreeMap<String, String>,
    /// `refs/vitrify/work` at the end: its head and base.
    #[serde(default)]
    pub work: Option<WorkRef>,
    /// Present once the run has ended with a report.
    pub report: Option<Report>,
}

impl Snapshot {
    /// The deterministic text of `run.json`: fixed field order, sorted SDDs,
    /// two-space indents and a final newline.
    pub fn to_json(&self) -> anyhow::Result<String> {
        let mut text = serde_json::to_string_pretty(self).context("cannot encode run.json")?;
        text.push('\n');
        Ok(text)
    }

    /// Writes the snapshot to `path` through a temporary file beside it and a
    /// rename, so a reader sees the old snapshot or the new one, never half.
    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("json.tmp");
        fs_err::write(&tmp, self.to_json()?)?;
        fs_err::rename(&tmp, path)?;
        Ok(())
    }

    pub fn read(path: &Path) -> anyhow::Result<Snapshot> {
        let text = fs_err::read_to_string(path)?;
        serde_json::from_str(&text).with_context(|| format!("{} does not parse", path.display()))
    }
}

/// The format a `run.json` text says it is: 1 when it says none, as 0.10.0
/// wrote it; `None` when it is not JSON.
pub fn read_format(text: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(value.get("format").and_then(|f| f.as_u64()).unwrap_or(1))
}

// A local declaration keeps the crate free of a libc dependency; signal 0 only
// tests whether a process group exists.
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// Whether the process group `pgid` has a live member. A group this user may
/// not signal still exists.
pub fn process_group_alive(pgid: i32) -> bool {
    // 0 and 1 would address the caller's own group or every process
    if pgid <= 1 {
        return false;
    }
    // SAFETY: `kill` with signal 0 sends nothing; it only checks the group.
    let status = unsafe { kill(-pgid, 0) };
    status == 0 || std::io::Error::last_os_error().raw_os_error() == Some(1)
}
