//! `vitrify status`: the current or last run, read from its run directory.
//! Reads `run.json`, `events.jsonl` and the run lock; writes nothing.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::cli::StatusArgs;
use crate::engine::events::{Event, EventTail};
use crate::engine::lock;
use crate::engine::report::count;
use crate::engine::runs::{self, RunDir};
use crate::engine::snapshot::{RunState, Snapshot, process_group_alive};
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

/// The run's snapshot, if it has been written.
fn read_snapshot(dir: &RunDir) -> anyhow::Result<Option<Snapshot>> {
    if dir.snapshot().exists() {
        Ok(Some(Snapshot::read(&dir.snapshot())?))
    } else {
        Ok(None)
    }
}

/// A run is dead when no process holds its lock and its record does not
/// say it ended.
fn is_dead(root: &Path, snapshot: Option<&Snapshot>) -> bool {
    snapshot.is_none_or(|s| s.state == RunState::Running) && !lock::is_held(root)
}

fn show(root: &Path, dir: &RunDir, json: bool) -> anyhow::Result<u8> {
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
            let _ = write!(std::io::stdout(), "{}", render(snapshot, dead));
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

/// The human view of a snapshot.
fn render(snap: &Snapshot, dead: bool) -> String {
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
        " · harness {} · {} workers · {} jobs\n",
        snap.harness, snap.workers, snap.jobs
    ));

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
            out.push_str(&format!(
                "  {}:{}  {}  attempt {}  since {}\n",
                s.sdd,
                s.unit,
                s.role.as_str(),
                s.attempt,
                s.since
            ));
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
    if let Some(report) = &snap.report {
        out.push('\n');
        out.push_str(&report.render());
    }
    out
}
