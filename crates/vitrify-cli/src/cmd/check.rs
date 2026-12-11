//! `vitrify check`: a session checks its own work, through the run that
//! started it.
//!
//! - `vitrify check` previews the landing (the changed paths that will
//!   land, those that will be dropped and why, the untracked files that
//!   land as new files), then runs the SDD's `check` command, when it has
//!   one, on the session's owned files. It is always fast.
//! - `vitrify check <label>` runs one command the prompt lists: `bootstrap`,
//!   `build`, `lint`, `test`, or a row as `<U-###>.<n>`.
//! - `vitrify check -- <command…>` runs a narrowed command, such as one test
//!   file; one that runs git is refused, since landing owns the work branch.
//!
//! Every command holds one token of the run's command pool while it runs,
//! and is cut off at `run.check_seconds`; one whose last run took longer is
//! refused, since the test phase runs it after landing. Each prints its exit
//! status, duration and output tail, and the run records it as a `check`
//! event. Outside a session it refuses.
//!
//! `vitrify check --probe` answers `vitrify probe`'s boundary check: it
//! only shows that the session's shell reached it with the run's variables.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cli::CheckArgs;
use crate::engine::cmd::{self, Spec};
use crate::engine::control::{self, Answer, CheckRecord, Context, Request};
use crate::engine::report::duration;
use crate::exit;

/// Exit status of a check that failed or was cut off.
const FAILED: u8 = exit::FINDINGS;

/// The session's socket and token, from the variables the run sets.
pub fn session_vars() -> anyhow::Result<(PathBuf, String)> {
    let control = std::env::var_os("VITRIFY_CONTROL").filter(|v| !v.is_empty());
    let session = std::env::var("VITRIFY_SESSION")
        .ok()
        .filter(|v| !v.is_empty());
    match (control, session) {
        (Some(c), Some(s)) => Ok((PathBuf::from(c), s)),
        _ => Err(exit::refuse(
            "vitrify check and vitrify note run inside a session of `vitrify run` or `vitrify repair`",
            "outside a session, run the SDD's commands yourself, in its checkout",
        )),
    }
}

/// One request, answered `ok`, or the run's refusal as an error.
fn ask(socket: &Path, request: &Request) -> anyhow::Result<Answer> {
    let (answer, _) = control::ask(socket, request)?;
    if answer.ok {
        Ok(answer)
    } else {
        Err(exit::refuse(
            answer.error.unwrap_or_else(|| "the run refused".into()),
            "run vitrify check from the session the run started",
        ))
    }
}

pub fn run(args: &CheckArgs) -> anyhow::Result<u8> {
    if args.probe {
        return probe();
    }
    let (socket, session) = session_vars()?;
    let answer = ask(
        &socket,
        &Request::Context {
            session: session.clone(),
        },
    )?;
    let Some(context) = answer.context else {
        return Err(anyhow::anyhow!("the run sent no context"));
    };
    let checker = Checker {
        socket,
        session,
        context,
    };
    match (&args.label, args.command.is_empty()) {
        (None, true) => checker.preview_and_check(),
        (Some(label), true) => checker.label(label),
        (None, false) => checker.narrowed(&args.command),
        (Some(_), false) => Err(exit::refuse(
            "a label and a command were both given",
            "run `vitrify check <label>` or `vitrify check -- <command…>`",
        )),
    }
}

/// `vitrify check --probe`: shows the probe that a session's shell reached
/// this binary with the run's variables, by leaving a mark beside the
/// socket the probe named.
fn probe() -> anyhow::Result<u8> {
    let (socket, session) = session_vars()?;
    let dir = socket.parent().unwrap_or(Path::new("."));
    fs_err::create_dir_all(dir)?;
    fs_err::write(dir.join(format!("probe-{session}.ok")), "ok\n")?;
    println!(
        "vitrify check: this session reaches vitrify with VITRIFY_CONTROL and VITRIFY_SESSION"
    );
    Ok(exit::OK)
}

struct Checker {
    socket: PathBuf,
    session: String,
    context: Context,
}

impl Checker {
    /// The landing preview, then the SDD's `check` command.
    fn preview_and_check(&self) -> anyhow::Result<u8> {
        let answer = ask(
            &self.socket,
            &Request::Preview {
                session: self.session.clone(),
            },
        )?;
        let preview = answer.preview.unwrap_or_default();
        if preview.land.is_empty() && preview.dropped.is_empty() {
            println!("will land: nothing has changed yet");
        }
        for path in &preview.land {
            let new = if preview.untracked.contains(path) {
                " (new file)"
            } else {
                ""
            };
            println!("will land: {path}{new}");
        }
        for (path, why) in &preview.dropped {
            println!("dropped:   {path}: {why}");
        }
        let Some(check) = self.context.check.clone() else {
            println!("the SDD has no check command; `vitrify check <label>` runs its commands");
            return Ok(if preview.dropped.is_empty() {
                exit::OK
            } else {
                FAILED
            });
        };
        let mut command = check;
        for f in &self.context.check_files {
            command.push(' ');
            command.push_str(&quote(f));
        }
        let status = self.run_capped("check", &command, None)?;
        Ok(if preview.dropped.is_empty() {
            status
        } else {
            status.max(FAILED)
        })
    }

    /// One command by its label.
    fn label(&self, label: &str) -> anyhow::Result<u8> {
        let Some(found) = self.context.labels.iter().find(|l| l.label == label) else {
            let known: Vec<&str> = self
                .context
                .labels
                .iter()
                .map(|l| l.label.as_str())
                .collect();
            return Err(exit::refuse(
                format!("no command is labelled `{label}`"),
                format!("use one of: {}", known.join(", ")),
            ));
        };
        self.run_capped(&found.label, &found.command, found.last_millis)
    }

    /// A narrowed command.
    fn narrowed(&self, words: &[String]) -> anyhow::Result<u8> {
        let command = words
            .iter()
            .map(|w| {
                if words.len() == 1 {
                    w.clone()
                } else {
                    quote(w)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if runs_git(&command) {
            self.record(CheckRecord {
                label: command.clone(),
                command: command.clone(),
                exit: -1,
                millis: 0,
                refused: true,
                capped: false,
            });
            return Err(exit::refuse(
                format!("`{command}` runs git"),
                "landing owns the work branch: check the code, and leave git to the run",
            ));
        }
        self.run_capped(&command, &command, None)
    }

    /// Runs `command` in the worktree under a token and the cap; refused
    /// when its last run took longer than the cap.
    fn run_capped(&self, label: &str, command: &str, last: Option<u64>) -> anyhow::Result<u8> {
        let cap = Duration::from_secs(self.context.cap_seconds);
        let why = |took: &str| {
            format!("{took}; the test phase runs it after landing, once every unit has landed")
        };
        if let Some(millis) = last.filter(|m| *m > cap.as_millis() as u64) {
            self.record(CheckRecord {
                label: label.to_string(),
                command: command.to_string(),
                exit: -1,
                millis: 0,
                refused: true,
                capped: false,
            });
            println!(
                "vitrify check {label}: refused: {}",
                why(&format!(
                    "took {} in the last test pass, over the {} cap",
                    duration(millis / 1000),
                    duration(cap.as_secs())
                ))
            );
            return Ok(exit::REFUSED);
        }
        println!("vitrify check {label}: `{command}`");
        // the token is held while the connection is open
        let (answer, token) = control::ask(
            &self.socket,
            &Request::Token {
                session: self.session.clone(),
            },
        )?;
        if !answer.ok {
            return Err(anyhow::anyhow!(
                "no command token: {}",
                answer.error.unwrap_or_default()
            ));
        }
        let scratch = std::env::temp_dir();
        let log = scratch.join(format!("vitrify-check-{}.log", std::process::id()));
        let started = Instant::now();
        let outcome = Spec::shell(command, &self.context.worktree, &scratch, &log)
            .env("VITRIFY_TEST_CHECKOUT", &self.context.test_checkout)
            .timeout(cap)
            .run();
        drop(token);
        let millis = started.elapsed().as_millis() as u64;
        let tail = cmd::tail_file(&log);
        let _ = std::fs::remove_file(&log);
        let outcome = outcome?;
        let capped = outcome.timed_out;
        let exit_code = if capped {
            -1
        } else {
            outcome.code().unwrap_or(-1)
        };
        self.record(CheckRecord {
            label: label.to_string(),
            command: command.to_string(),
            exit: exit_code,
            millis,
            refused: false,
            capped,
        });
        if !tail.trim().is_empty() {
            println!("{}", tail.trim_end());
        }
        if capped {
            println!(
                "vitrify check {label}: cut off: {}",
                why(&format!("it ran past the {} cap", duration(cap.as_secs())))
            );
            return Ok(FAILED);
        }
        println!(
            "vitrify check {label}: exit {exit_code} · {}",
            duration(millis / 1000)
        );
        Ok(if outcome.success() { exit::OK } else { FAILED })
    }

    /// Tells the run what ran; a run that cannot hear it loses a figure only.
    fn record(&self, check: CheckRecord) {
        let _ = control::ask(
            &self.socket,
            &Request::Checked {
                session: self.session.clone(),
                check,
            },
        );
    }
}

/// `text` quoted for `sh`, unless it needs no quoting.
pub fn quote(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// Whether a shell command runs git: a word that is `git`, or a path
/// ending in `/git`, in command position or not.
pub fn runs_git(command: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || ";|&()`$<>".contains(c))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"'))
        .any(|w| w == "git" || w.ends_with("/git"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_for_the_shell() {
        assert_eq!(quote("calc/tokenizer.py"), "calc/tokenizer.py");
        assert_eq!(quote("a b.py"), "'a b.py'");
        assert_eq!(quote("it's"), "'it'\\''s'");
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn a_narrowed_command_that_runs_git_is_found() {
        assert!(runs_git("git status"));
        assert!(runs_git("pytest -q && git commit -am x"));
        assert!(runs_git("/usr/bin/git log"));
        assert!(runs_git("echo x | git apply"));
        assert!(!runs_git("pytest tests/test_git_helpers.py"));
        assert!(!runs_git("python3 -m unittest tests/test_cli.py"));
        assert!(!runs_git("gitk"));
    }
}
