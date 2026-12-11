//! `vitrify status`: the current or last run, read from its run directory.
//! Reads `run.json`, `events.jsonl` and the run lock; writes nothing.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::cli::StatusArgs;
use crate::engine::events::{Event, EventTail, FORMAT};
use crate::engine::lock;
use crate::engine::report::count;
use crate::engine::runs::{self, RunDir};
use crate::engine::snapshot::{RunState, Snapshot, process_group_alive, read_format};
use crate::exit;

/// How often `--follow` looks for new events.
const FOLLOW_EVERY: Duration = Duration::from_millis(100);

pub fn run(args: &StatusArgs) -> anyhow::Result<u8> {
    let root = crate::cmd::open_repo()?.toplevel().to_path_buf();
    let Some(dir) = runs::latest_run(&root)? else {
        if args.json {
            say("null");
        } else {
            say("no run yet → vitrify run");
        }
        return Ok(exit::OK);
    };
    if args.follow {
        follow(&root, &dir, args.json)
    } else {
        show(&root, &dir, args.json)
    }
}

/// Prints one line to stdout; a closed pipe is the reader's choice.
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// The run's snapshot, if it has been written in this vitrify's format.
fn read_snapshot(dir: &RunDir) -> anyhow::Result<Option<Snapshot>> {
    if dir.snapshot().exists() && older(dir).is_none() {
        Ok(Some(Snapshot::read(&dir.snapshot())?))
    } else {
        Ok(None)
    }
}

/// The format of a run's record when an older vitrify wrote it, which this
/// one does not read: `run.json`'s, else the `run-started` event's.
fn older(dir: &RunDir) -> Option<u64> {
    if let Ok(text) = fs_err::read_to_string(dir.snapshot()) {
        return read_format(&text).filter(|f| *f != u64::from(FORMAT));
    }
    let text = fs_err::read_to_string(dir.events()).ok()?;
    let first: serde_json::Value = serde_json::from_str(text.lines().next()?).ok()?;
    let format = first.get("format").and_then(|f| f.as_u64()).unwrap_or(1);
    (format != u64::from(FORMAT)).then_some(format)
}

/// The line that names a record an older vitrify wrote.
fn older_line(job: &str, format: u64) -> String {
    format!(
        "{job}  recorded by an older vitrify (format {format}); this vitrify reads format {FORMAT}"
    )
}

/// A run is dead when no process holds its lock and its record does not
/// say it ended.
fn is_dead(root: &Path, snapshot: Option<&Snapshot>) -> bool {
    snapshot.is_none_or(|s| s.state == RunState::Running) && !lock::is_held(root)
}

fn show(root: &Path, dir: &RunDir, json: bool) -> anyhow::Result<u8> {
    if let Some(format) = older(dir) {
        if json {
            say("null");
            eprintln!("{}", older_line(dir.job(), format));
        } else {
            say(&older_line(dir.job(), format));
        }
        return Ok(exit::OK);
    }
    let snapshot = read_snapshot(dir)?;
    let dead = is_dead(root, snapshot.as_ref());
    if json {
        match fs_err::read_to_string(dir.snapshot()) {
            Ok(text) => {
                let _ = write!(std::io::stdout(), "{text}");
            }
            Err(_) => say("null"),
        }
        if dead {
            eprintln!("{}", dead_notice(dir.job(), snapshot.as_ref()));
        }
        return Ok(exit::OK);
    }
    match &snapshot {
        Some(snapshot) => {
            let _ = write!(std::io::stdout(), "{}", render(snapshot, dead, dir));
        }
        None => say(&format!("{}  no record", dir.job())),
    }
    if dead {
        say(&dead_notice(dir.job(), snapshot.as_ref()));
    }
    Ok(exit::OK)
}

/// Prints each event as it is appended, until `run-ended`, and returns the
/// run's own exit status. A dead run ends the wait with status 1.
fn follow(root: &Path, dir: &RunDir, json: bool) -> anyhow::Result<u8> {
    if let Some(format) = older(dir) {
        eprintln!(
            "{}: the run was recorded by an older vitrify",
            older_line(dir.job(), format)
        );
        return Ok(exit::ERROR);
    }
    let mut tail = EventTail::new(&dir.events());
    loop {
        // judged before reading, so events appended just before the run
        // died are not missed
        let dead = is_dead(root, read_snapshot(dir)?.as_ref());
        for record in tail.poll()? {
            if json {
                say(&serde_json::to_string(&record)?);
            } else {
                say(&record.line());
            }
            if let Event::RunEnded { exit, .. } = &record.event {
                if !json && let Some(report) = read_snapshot(dir)?.and_then(|s| s.report) {
                    say(report.render().trim_end());
                }
                return Ok(*exit);
            }
        }
        if dead {
            eprintln!("{}", dead_notice(dir.job(), read_snapshot(dir)?.as_ref()));
            return Ok(exit::ERROR);
        }
        std::thread::sleep(FOLLOW_EVERY);
    }
}

/// What a dead run left behind: the process groups of its record that are
/// still alive, each with the command that ends it.
fn dead_notice(job: &str, snapshot: Option<&Snapshot>) -> String {
    let mut text = format!(
        "{job} is dead: its record says it was running, but no process holds its lock → vitrify run starts again from the work branch"
    );
    let alive: Vec<_> = snapshot
        .map(|s| {
            s.process_groups
                .iter()
                .filter(|g| process_group_alive(g.pgid))
                .collect()
        })
        .unwrap_or_default();
    for group in alive {
        text += &format!(
            "\n  process group {} is still alive ({}) → kill -TERM -- -{}",
            group.pgid, group.label, group.pgid
        );
    }
    text
}

/// How long the session's `.out` log has been silent, in whole seconds. A
/// repair of a whole SDD names no unit; its logs are `<slug>-repair-<n>`.
fn quiet(dir: &RunDir, sdd: &str, unit: &str, attempt: u32) -> Option<u64> {
    let unit = if unit.is_empty() { "repair" } else { unit };
    let log = dir.session_file(sdd, unit, attempt, "out");
    let modified = std::fs::metadata(log).ok()?.modified().ok()?;
    Some(modified.elapsed().map_or(0, |d| d.as_secs()))
}

/// The human view of a snapshot.
fn render(snap: &Snapshot, dead: bool, dir: &RunDir) -> String {
    let mut out = String::new();
    let state = if dead {
        "dead".to_string()
    } else {
        snap.state.as_str().to_string()
    };
    out.push_str(&format!("{}  {state}", snap.job));
    if let Some(exit) = snap.exit {
        out.push_str(&format!("  (exit {exit})"));
    }
    out.push('\n');
    out.push_str(&format!("  started {}", snap.started));
    if let Some(ended) = &snap.ended {
        out.push_str(&format!(" · ended {ended}"));
    }
    out.push_str(&format!(" · pid {} · mainline {}", snap.pid, snap.mainline));
    if let Some(remote) = &snap.remote {
        out.push_str(&format!(" · remote {remote}"));
    }
    out.push_str(&format!(
        " · harness {} · {} workers · {} jobs",
        snap.harness, snap.workers, snap.jobs
    ));
    if !snap.mode.is_empty() {
        out.push_str(&format!(" · mode {}", snap.mode));
    }
    out.push('\n');

    if !snap.sdds.is_empty() {
        let width = snap
            .sdds
            .keys()
            .map(|k| k.chars().count())
            .max()
            .unwrap_or(0);
        out.push_str("SDDs\n");
        for (slug, sdd) in &snap.sdds {
            out.push_str(&format!(
                "  {slug:<width$}  {:<10}  {}\n",
                sdd.phase.as_str(),
                count(sdd.passes as usize, "test pass", "test passes")
            ));
        }
    }
    if !snap.sessions.is_empty() {
        out.push_str("sessions in flight\n");
        for s in &snap.sessions {
            let subject = if s.unit.is_empty() {
                s.sdd.clone()
            } else {
                format!("{}:{}", s.sdd, s.unit)
            };
            out.push_str(&format!(
                "  {subject}  {}  attempt {}  since {}",
                s.role.as_str(),
                s.attempt,
                s.since
            ));
            if let Some(secs) = quiet(dir, &s.sdd, &s.unit, s.attempt) {
                out.push_str(&format!(
                    "  quiet {}",
                    crate::engine::report::duration(secs)
                ));
            }
            out.push('\n');
        }
    }
    if !snap.failing.is_empty() {
        out.push_str("failing steps\n");
        for f in &snap.failing {
            out.push_str(&format!(
                "  {}  {}  `{}`  log {}\n",
                f.sdd, f.step, f.command, f.log
            ));
        }
    }
    if !snap.handoff.is_empty() && snap.report.is_none() {
        out.push_str("handoff bundles\n");
        for (slug, path) in &snap.handoff {
            out.push_str(&format!("  {slug}  {path}\n"));
        }
    }
    if let Some(report) = &snap.report {
        out.push('\n');
        out.push_str(&report.render());
    }
    out
}
