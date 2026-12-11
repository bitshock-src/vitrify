//! The recorder: the one handle the scheduler keeps for a run's records. It
//! owns the run directory, the event log and the in-memory snapshot, and
//! keeps all three in step.

use std::collections::BTreeMap;
use std::path::Path;

use super::events::{Event, EventLog, FORMAT, now_secs, now_utc};
use super::report::{Report, RoleLine};
use super::runs::{self, RunDir};
use super::snapshot::{RunState, SddStatus, Snapshot};

/// What a run knows about itself when it starts.
#[derive(Debug, Clone)]
pub struct RunInfo {
    /// The commit the run builds.
    pub base: String,
    pub mainline: String,
    pub remote: Option<String>,
    pub harness: String,
    /// `repair`, or `handoff` for `vitrify run --handoff`.
    pub mode: String,
    /// Each role's model, effort, brief and tools.
    pub roles: Vec<RoleLine>,
    pub workers: u32,
    pub jobs: u32,
    /// Every SDD of the run, with the phase it starts in.
    pub sdds: BTreeMap<String, SddStatus>,
}

pub struct Recorder {
    dir: RunDir,
    log: EventLog,
    snapshot: Snapshot,
}

impl Recorder {
    /// Starts the records of a run: names the job, creates its directory
    /// (and `.vitrify/` with its ignore file), prunes the older runs, writes
    /// the first snapshot and the `run-started` event. Call it while holding
    /// the [`RunLock`](super::lock::RunLock).
    pub fn start(root: &Path, info: RunInfo) -> anyhow::Result<Recorder> {
        let secs = now_secs();
        let pid = std::process::id();
        let job = runs::job_id(secs, pid);
        let dir = RunDir::create(root, &job)?;
        // retention must never stop a run
        let _ = runs::prune(root, &job);
        let started = now_utc();
        let snapshot = Snapshot {
            format: FORMAT,
            job: job.clone(),
            pid,
            process_groups: Vec::new(),
            started,
            ended: None,
            state: RunState::Running,
            exit: None,
            mode: info.mode.clone(),
            mainline: info.mainline.clone(),
            remote: info.remote.clone(),
            harness: info.harness.clone(),
            roles: info.roles.clone(),
            workers: info.workers,
            jobs: info.jobs,
            sdds: info.sdds,
            sessions: Vec::new(),
            failing: Vec::new(),
            handoff: BTreeMap::new(),
            work: None,
            report: None,
        };
        snapshot.write(&dir.snapshot())?;
        let mut log = EventLog::open(&dir.events())?;
        log.append(Event::RunStarted {
            format: FORMAT,
            job,
            pid,
            base: info.base,
            mainline: info.mainline,
            remote: info.remote,
            harness: info.harness,
            mode: info.mode,
            roles: info.roles,
            workers: info.workers,
            jobs: info.jobs,
        })?;
        Ok(Recorder { dir, log, snapshot })
    }

    /// The run's directory, for the paths of logs, prompts and the report.
    pub fn dir(&self) -> &RunDir {
        &self.dir
    }

    pub fn job(&self) -> &str {
        self.dir.job()
    }

    /// The snapshot as last written.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Appends an event, stamped now. Does not touch `run.json`.
    pub fn emit(&mut self, event: Event) -> anyhow::Result<()> {
        self.log.append(event)
    }

    /// Changes the snapshot, then rewrites `run.json` atomically.
    pub fn update(&mut self, change: impl FnOnce(&mut Snapshot)) -> anyhow::Result<()> {
        change(&mut self.snapshot);
        self.snapshot.write(&self.dir.snapshot())
    }

    /// Ends the records: sets the state and its exit status, keeps the
    /// report in `report.txt` and in `run.json`, rewrites `run.json`, and
    /// appends `run-ended` last, so a reader that sees the event finds
    /// everything else written. Returns the exit status of the run.
    pub fn finish(mut self, state: RunState, report: Option<Report>) -> anyhow::Result<u8> {
        let exit = state.exit_status().unwrap_or(crate::exit::ERROR);
        if let Some(report) = &report {
            fs_err::write(self.dir.report(), report.render())?;
        }
        let figures = report.as_ref().map(|r| r.figures.clone());
        self.snapshot.state = state;
        self.snapshot.exit = Some(exit);
        self.snapshot.work = report.as_ref().and_then(|r| r.work.clone());
        self.snapshot.ended = Some(now_utc());
        self.snapshot.process_groups.clear();
        self.snapshot.sessions.clear();
        self.snapshot.report = report;
        self.snapshot.write(&self.dir.snapshot())?;
        self.log.append(Event::RunEnded {
            state,
            exit,
            figures,
        })?;
        Ok(exit)
    }
}
