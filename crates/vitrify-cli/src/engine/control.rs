//! The run's control socket: how a session's `vitrify check` and `vitrify
//! note` reach the run that started it.
//!
//! The run listens on a Unix socket, `control.sock` in its scratch
//! directory (short, since socket paths are length-limited). Each session
//! gets `VITRIFY_CONTROL`, the socket's path; `VITRIFY_SESSION`, a token
//! naming it; and a `PATH` with the running vitrify's directory first, so
//! `vitrify` inside a session is the binary that started it.
//!
//! A request is one JSON line, and so is its answer:
//!
//! | Request | Answer |
//! |---|---|
//! | `context` | the session's SDD, subject, worktree, owned paths, the SDD's `check` command and the files it runs on, each check label with its command and last duration, and the cap |
//! | `preview` | what would land now, what would be dropped and why |
//! | `token` | one command-pool token at the session's SDD priority, held until the connection closes, so a check that crashes gives its token back |
//! | `checked` | a check's result, which the run records as a `check` event |
//! | `note`, `notes` | append to, or read, the notes log of the SDD and its upstream SDDs |
//!
//! `vitrify repair` serves its own sessions the same way.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};

use serde::{Deserialize, Serialize};
use vitrify_core::spec::{self, Sdd};

use super::durations::Durations;
use super::job::{Msg, Prio, UnitRef};
use super::notes::{Note, NotesLog};
use super::pool::CommandPool;

/// One command a session may run by label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    /// `bootstrap`, `build`, `lint`, `test`, or `U-###.<n>`: the unit's
    /// n-th row. Labels are stable, unlike a pass's `row-<k>`.
    pub label: String,
    pub command: String,
    /// Its last duration on this machine, when it has run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_millis: Option<u64>,
}

/// What a session's checks run against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub sdd: String,
    /// `calc:U-004`, or `calc` for a repair of a whole SDD.
    pub subject: String,
    /// `generate` or `repair`.
    pub role: String,
    /// The session's worktree, where checks run.
    pub worktree: PathBuf,
    /// The globs the session may land.
    pub owns: Vec<String>,
    /// The SDD's `check` command; `None` when it has none.
    #[serde(default)]
    pub check: Option<String>,
    /// The files `check` runs on: the owned files that exist, or for a
    /// repair of a whole SDD, the owned files it changed.
    #[serde(default)]
    pub check_files: Vec<String>,
    pub labels: Vec<Label>,
    /// `run.check_seconds`.
    pub cap_seconds: u64,
    /// The SDD's test checkout: Bootstrap's environment lives there after
    /// its first pass.
    pub test_checkout: PathBuf,
}

/// What would land if the session ended now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    /// Changed paths that will land.
    pub land: Vec<String>,
    /// Of those, untracked files: they land as new files.
    pub untracked: Vec<String>,
    /// Changed paths that will be dropped, each with why.
    pub dropped: Vec<(String, String)>,
}

/// One check a session ran, or was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRecord {
    /// The label, `check` for the SDD's check command, or the narrowed
    /// command itself.
    pub label: String,
    pub command: String,
    /// -1 when it was refused or cut off.
    pub exit: i32,
    pub millis: u64,
    /// Refused before it ran: its last run took longer than the cap.
    #[serde(default)]
    pub refused: bool,
    /// Cut off at the cap.
    #[serde(default)]
    pub capped: bool,
}

/// A request on the socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    Context { session: String },
    Preview { session: String },
    Token { session: String },
    Checked { session: String, check: CheckRecord },
    Note { session: String, text: String },
    Notes { session: String },
}

/// An answer: `ok`, with what was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Context>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
}

impl Answer {
    fn ok() -> Answer {
        Answer {
            ok: true,
            ..Answer::default()
        }
    }

    fn error(why: impl Into<String>) -> Answer {
        Answer {
            ok: false,
            error: Some(why.into()),
            ..Answer::default()
        }
    }
}

/// A session the socket serves.
#[derive(Debug, Clone)]
pub struct Registered {
    pub context: Context,
    /// The command-pool priority of its SDD.
    pub prio: Prio,
    /// The units whose paths it may land.
    pub scope: Vec<UnitRef>,
    /// The SDDs whose notes it reads: its own and its upstream SDDs.
    pub notes_from: Vec<String>,
}

/// What the socket's handlers share with the run.
pub struct Shared {
    pub repo: crate::git::Repo,
    pub specs: Box<dyn Fn() -> Arc<spec::Repo> + Send + Sync>,
    pub tokens: CommandPool<Prio>,
    pub notes: Arc<NotesLog>,
    pub tx: Sender<Msg>,
}

/// The socket and the sessions it serves.
pub struct Control {
    pub path: PathBuf,
    sessions: Mutex<BTreeMap<String, Registered>>,
}

impl Control {
    pub fn new(path: PathBuf) -> Control {
        Control {
            path,
            sessions: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn register(&self, token: &str, session: Registered) {
        self.lock().insert(token.to_string(), session);
    }

    pub fn unregister(&self, token: &str) {
        self.lock().remove(token);
    }

    fn session(&self, token: &str) -> Option<Registered> {
        self.lock().get(token).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Registered>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The variables a session gets: the socket, its token, and a `PATH`
    /// with this binary's directory first.
    pub fn session_env(&self, token: &str) -> Vec<(String, String)> {
        let mut env = vec![
            (
                "VITRIFY_CONTROL".to_string(),
                self.path.display().to_string(),
            ),
            ("VITRIFY_SESSION".to_string(), token.to_string()),
        ];
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            let path = std::env::var("PATH").unwrap_or_default();
            env.push(("PATH".to_string(), format!("{}:{path}", dir.display())));
        }
        env
    }

    /// Binds the socket and answers on it from a thread of its own until
    /// the control is dropped: each connection has a thread.
    pub fn serve(control: &Arc<Control>, shared: Arc<Shared>) -> std::io::Result<()> {
        if let Some(dir) = control.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _ = std::fs::remove_file(&control.path);
        let listener = UnixListener::bind(&control.path)?;
        let weak: Weak<Control> = Arc::downgrade(control);
        std::thread::Builder::new()
            .name("control".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Some(control) = weak.upgrade() else {
                        return;
                    };
                    let Ok(stream) = stream else { continue };
                    let shared = Arc::clone(&shared);
                    let _ = std::thread::Builder::new()
                        .name("control-conn".into())
                        .spawn(move || handle(&control, &shared, stream));
                }
            })?;
        Ok(())
    }
}

/// Answers one connection: one request, one answer; a `token` is held
/// until the client closes the connection.
fn handle(control: &Control, shared: &Shared, stream: UnixStream) {
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut out = stream;
    let request: Request = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(e) => {
            let _ = reply(&mut out, &Answer::error(format!("a bad request: {e}")));
            return;
        }
    };
    let token = match &request {
        Request::Context { session }
        | Request::Preview { session }
        | Request::Token { session }
        | Request::Checked { session, .. }
        | Request::Note { session, .. }
        | Request::Notes { session } => session.clone(),
    };
    let Some(session) = control.session(&token) else {
        let _ = reply(
            &mut out,
            &Answer::error(format!(
                "no session {token} is running in this run: vitrify check and vitrify note serve the session that runs them"
            )),
        );
        return;
    };
    match request {
        Request::Context { .. } => {
            // the files `check` runs on are those that exist now
            let mut context = session.context.clone();
            context.check_files = owned_files(shared, &context);
            let _ = reply(
                &mut out,
                &Answer {
                    context: Some(context),
                    ..Answer::ok()
                },
            );
        }
        Request::Preview { .. } => {
            let answer = match preview(shared, &session) {
                Ok(p) => Answer {
                    preview: Some(p),
                    ..Answer::ok()
                },
                Err(e) => Answer::error(format!("{e:#}")),
            };
            let _ = reply(&mut out, &answer);
        }
        Request::Token { .. } => {
            let held = shared.tokens.acquire(session.prio.clone());
            if reply(&mut out, &Answer::ok()).is_ok() {
                // held until the client closes, or dies
                let mut sink = Vec::new();
                let _ = reader.read_to_end(&mut sink);
            }
            drop(held);
        }
        Request::Checked { check, .. } => {
            let _ = shared.tx.send(Msg::Checked {
                sdd: session.context.sdd.clone(),
                subject: session.context.subject.clone(),
                check,
            });
            let _ = reply(&mut out, &Answer::ok());
        }
        Request::Note { text, .. } => {
            let note = Note {
                ts: super::events::now_utc(),
                sdd: session.context.sdd.clone(),
                by: session.context.subject.clone(),
                kind: "note".to_string(),
                text: text.clone(),
            };
            let answer = match shared.notes.append(&note) {
                Ok(()) => {
                    let _ = shared.tx.send(Msg::Noted {
                        sdd: note.sdd,
                        subject: note.by,
                        text,
                    });
                    Answer::ok()
                }
                Err(e) => Answer::error(format!("cannot keep the note: {e:#}")),
            };
            let _ = reply(&mut out, &answer);
        }
        Request::Notes { .. } => {
            let _ = reply(
                &mut out,
                &Answer {
                    notes: Some(shared.notes.for_prompt(&session.notes_from)),
                    ..Answer::ok()
                },
            );
        }
    }
}

fn reply(out: &mut UnixStream, answer: &Answer) -> std::io::Result<()> {
    let mut line = serde_json::to_string(answer).map_err(std::io::Error::other)?;
    line.push('\n');
    out.write_all(line.as_bytes())?;
    out.flush()
}

/// The files of the session's worktree it may land, as they are now.
fn owned_files(shared: &Shared, context: &Context) -> Vec<String> {
    let globs: Vec<vitrify_core::glob::Glob> = context
        .owns
        .iter()
        .filter_map(|g| vitrify_core::glob::Glob::new(g).ok())
        .collect();
    let Ok(wt) = shared.repo.worktree(&context.worktree) else {
        return Vec::new();
    };
    let mut files = wt.files().unwrap_or_default();
    files.retain(|p| globs.iter().any(|g| g.matches(p)));
    files
}

/// What would land from the session's worktree now.
fn preview(shared: &Shared, session: &Registered) -> anyhow::Result<Preview> {
    let model = (shared.specs)();
    let wt = shared.repo.worktree(&session.context.worktree)?;
    let mut out = Preview::default();
    for (code, path) in wt.status()? {
        match super::land::why_dropped(&model, &session.scope, &path) {
            None => {
                if code == "??" {
                    out.untracked.push(path.clone());
                }
                out.land.push(path);
            }
            Some(why) => out.dropped.push((path, why)),
        }
    }
    Ok(out)
}

/// The labels of an SDD's commands and rows, with their last durations.
pub fn labels(sdd: &Sdd, durations: &Durations) -> Vec<Label> {
    let mut out = Vec::new();
    for step in spec::Commands::STEPS {
        if let Some(command) = sdd.commands.runs(step) {
            out.push(Label {
                label: step.to_string(),
                command: command.to_string(),
                last_millis: durations.last(&sdd.slug, step, command).map(|l| l.millis),
            });
        }
    }
    for unit in &sdd.units {
        for (i, row) in unit.rows.iter().enumerate() {
            out.push(Label {
                label: format!("{}.{}", unit.id, i + 1),
                command: row.command.clone(),
                last_millis: durations
                    .last(&sdd.slug, "row", &row.command)
                    .map(|l| l.millis),
            });
        }
    }
    out
}

/// Sends one request and reads its answer; the stream stays open, so a
/// `token` is held until it is dropped.
pub fn ask(socket: &Path, request: &Request) -> anyhow::Result<(Answer, UnixStream)> {
    let mut stream = UnixStream::connect(socket).map_err(|e| {
        anyhow::anyhow!(
            "cannot reach the run at {}: {e} (the run that started this session has ended?)",
            socket.display()
        )
    })?;
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    let answer: Answer = serde_json::from_str(answer.trim())
        .map_err(|e| anyhow::anyhow!("the run's answer does not parse: {e}"))?;
    Ok((answer, stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_answers_read_back() {
        let r = Request::Checked {
            session: "s1".into(),
            check: CheckRecord {
                label: "test".into(),
                command: "make test".into(),
                exit: -1,
                millis: 0,
                refused: true,
                capped: false,
            },
        };
        let text = serde_json::to_string(&r).unwrap();
        assert!(text.starts_with("{\"op\":\"checked\""), "{text}");
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), r);
        let a = Answer::error("no");
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            "{\"ok\":false,\"error\":\"no\"}"
        );
    }
}
