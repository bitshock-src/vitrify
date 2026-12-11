//! The notes log: one per SDD, `.vitrify/runs/<job>/notes/<slug>.jsonl`,
//! written only by the run.
//!
//! It is fed by `vitrify note "<text>"` from sessions with the check tool,
//! through the control socket, and by every session's report: its notes,
//! decisions and problems. Every later generate or repair prompt for the
//! SDD, or for one downstream of it, shows the notes of the SDD and its
//! upstream SDDs, newest last, at most [`PROMPT_BYTES`], the oldest dropped
//! first. A session's worktree never sees a later landing, so a log the run
//! serves is as current as a file on the work branch would be, and needs no
//! exception in ownership, test keys or publishing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// The most of the notes a prompt shows.
pub const PROMPT_BYTES: usize = 8 * 1024;

/// One entry of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// UTC time it was written.
    pub ts: String,
    pub sdd: String,
    /// Who wrote it: `calc:U-004`, or `calc` for an SDD repair.
    pub by: String,
    /// `note`, `decision` or `problem`.
    pub kind: String,
    pub text: String,
}

impl Note {
    /// `calc:U-004 note: …`, as a prompt shows it.
    pub fn line(&self) -> String {
        format!("- {} {}: {}", self.by, self.kind, self.text)
    }
}

/// The logs of one run.
#[derive(Debug)]
pub struct NotesLog {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl NotesLog {
    /// The logs under `<run_dir>/notes`.
    pub fn new(run_dir: &Path) -> NotesLog {
        NotesLog {
            dir: run_dir.join("notes"),
            lock: Mutex::new(()),
        }
    }

    /// `notes/<slug>.jsonl`.
    pub fn path(&self, slug: &str) -> PathBuf {
        self.dir.join(format!("{slug}.jsonl"))
    }

    /// Appends one entry to its SDD's log.
    pub fn append(&self, note: &Note) -> anyhow::Result<()> {
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        fs_err::create_dir_all(&self.dir)?;
        let mut line = serde_json::to_string(note)?;
        line.push('\n');
        let mut f = fs_err::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(&note.sdd))?;
        f.write_all(line.as_bytes())?;
        Ok(())
    }

    /// Every entry of the SDDs `slugs`' logs, oldest first.
    pub fn read(&self, slugs: &[String]) -> Vec<Note> {
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut all: Vec<Note> = slugs
            .iter()
            .flat_map(|s| {
                fs_err::read_to_string(self.path(s))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Note>(l).ok())
                    .collect::<Vec<_>>()
            })
            .collect();
        all.sort_by(|a, b| a.ts.cmp(&b.ts));
        all
    }

    /// The notes of `slugs` as a prompt shows them: newest last, at most
    /// [`PROMPT_BYTES`], the oldest dropped first.
    pub fn for_prompt(&self, slugs: &[String]) -> Vec<String> {
        let mut lines: Vec<String> = self.read(slugs).iter().map(Note::line).collect();
        let mut total: usize = lines.iter().map(|l| l.len() + 1).sum();
        while total > PROMPT_BYTES && !lines.is_empty() {
            total -= lines[0].len() + 1;
            lines.remove(0);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_read_back_newest_last_and_fit_the_prompt() {
        let tmp = tempfile::tempdir().unwrap();
        let log = NotesLog::new(tmp.path());
        let note = |ts: &str, sdd: &str, text: String| Note {
            ts: ts.into(),
            sdd: sdd.into(),
            by: format!("{sdd}:U-001"),
            kind: "note".into(),
            text,
        };
        log.append(&note("2026-12-10T10:00:02Z", "calc", "second".into()))
            .unwrap();
        log.append(&note("2026-12-10T10:00:01Z", "lib", "first".into()))
            .unwrap();
        let lines = log.for_prompt(&["calc".into(), "lib".into()]);
        assert_eq!(
            lines,
            ["- lib:U-001 note: first", "- calc:U-001 note: second"]
        );
        for i in 0..100 {
            log.append(&note(
                &format!("2026-12-10T11:{i:02}:00Z"),
                "calc",
                "x".repeat(200),
            ))
            .unwrap();
        }
        let lines = log.for_prompt(&["calc".into(), "lib".into()]);
        let total: usize = lines.iter().map(|l| l.len() + 1).sum();
        assert!(total <= PROMPT_BYTES, "{total}");
        assert!(
            !lines.iter().any(|l| l.contains("first")),
            "oldest first out"
        );
    }
}
