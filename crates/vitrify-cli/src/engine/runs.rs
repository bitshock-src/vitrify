//! Where a run's records live: `.vitrify/runs/<job>/` under the repository
//! root, with the files and directories the run writes there, and the
//! retention that keeps the last 20 runs.

use std::path::{Path, PathBuf};

use super::events::format_stamp;

/// How many run directories are kept.
pub const KEEP_RUNS: usize = 20;

/// `<root>/.vitrify`.
pub fn vitrify_dir(root: &Path) -> PathBuf {
    root.join(".vitrify")
}

/// Creates `.vitrify/` with a `.gitignore` when it has none: it ignores
/// everything but a repository's own `config.toml`, so the run's scratch
/// never shows in `git status` and the settings file can be committed.
pub fn ensure_vitrify_dir(root: &Path) -> anyhow::Result<PathBuf> {
    let dir = vitrify_dir(root);
    fs_err::create_dir_all(&dir)?;
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        fs_err::write(ignore, "*\n!config.toml\n")?;
    }
    Ok(dir)
}

/// `<root>/.vitrify/run.lock`.
pub fn lock_path(root: &Path) -> PathBuf {
    vitrify_dir(root).join("run.lock")
}

/// `<root>/.vitrify/runs`.
pub fn runs_dir(root: &Path) -> PathBuf {
    vitrify_dir(root).join("runs")
}

/// The job id of a run started at Unix time `secs` by process `pid`:
/// `run-20261127T101500Z-p4242`.
pub fn job_id(secs: u64, pid: u32) -> String {
    format!("run-{}-p{pid}", format_stamp(secs))
}

/// One run's directory and the paths inside it.
#[derive(Debug, Clone)]
pub struct RunDir {
    job: String,
    path: PathBuf,
}

impl RunDir {
    /// The directory of an existing or future run, without touching the disk.
    pub fn new(root: &Path, job: &str) -> RunDir {
        RunDir {
            job: job.to_string(),
            path: runs_dir(root).join(job),
        }
    }

    /// Creates the directory and its `sessions/`.
    pub fn create(root: &Path, job: &str) -> anyhow::Result<RunDir> {
        ensure_vitrify_dir(root)?;
        let dir = RunDir::new(root, job);
        fs_err::create_dir_all(dir.sessions_dir())?;
        Ok(dir)
    }

    pub fn job(&self) -> &str {
        &self.job
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn events(&self) -> PathBuf {
        self.path.join("events.jsonl")
    }

    pub fn snapshot(&self) -> PathBuf {
        self.path.join("run.json")
    }

    pub fn report(&self) -> PathBuf {
        self.path.join("report.txt")
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.path.join("sessions")
    }

    /// `sessions/<slug>-<unit>-<n>.<ext>`; `ext` is `prompt`, `out` or `err`.
    pub fn session_file(&self, slug: &str, unit: &str, attempt: u32, ext: &str) -> PathBuf {
        self.sessions_dir()
            .join(format!("{slug}-{unit}-{attempt}.{ext}"))
    }

    /// `tests/<slug>/<pass>/<step>.log`, with its directory made. Characters
    /// of `step` that are not letters, digits, `.`, `_` or `-` become `_`.
    pub fn test_log(&self, slug: &str, pass: u32, step: &str) -> anyhow::Result<PathBuf> {
        let dir = self.path.join("tests").join(slug).join(pass.to_string());
        fs_err::create_dir_all(&dir)?;
        let step: String = step
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Ok(dir.join(format!("{step}.log")))
    }
}

/// The job ids that have a directory, oldest first: in the order of their
/// UTC stamps, then of their pids.
pub fn list_runs(root: &Path) -> anyhow::Result<Vec<String>> {
    let entries = match fs_err::read_dir(runs_dir(root)) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut jobs = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(name) = entry.file_name().to_str()
            && name.starts_with("run-")
        {
            jobs.push(name.to_string());
        }
    }
    jobs.sort_by(|a, b| start_order(a).cmp(&start_order(b)));
    Ok(jobs)
}

/// The order runs started in: by the UTC stamp of the job id, then by its
/// pid as a number, since two runs can start within one second
/// (`…-p999` before `…-p1000`).
fn start_order(job: &str) -> (&str, u64, &str) {
    match job.rsplit_once("-p") {
        Some((stamp, pid)) => (stamp, pid.parse().unwrap_or(u64::MAX), job),
        None => (job, 0, job),
    }
}

/// The newest run's directory, if there is a run.
pub fn latest_run(root: &Path) -> anyhow::Result<Option<RunDir>> {
    Ok(list_runs(root)?.pop().map(|job| RunDir::new(root, &job)))
}

/// Deletes the oldest run directories until [`KEEP_RUNS`] remain, never
/// `current`. Returns the job ids removed.
pub fn prune(root: &Path, current: &str) -> anyhow::Result<Vec<String>> {
    let jobs = list_runs(root)?;
    let mut excess = jobs.len().saturating_sub(KEEP_RUNS);
    let mut removed = Vec::new();
    for job in jobs {
        if excess == 0 {
            break;
        }
        if job == current {
            continue;
        }
        fs_err::remove_dir_all(runs_dir(root).join(&job))?;
        removed.push(job);
        excess -= 1;
    }
    Ok(removed)
}
