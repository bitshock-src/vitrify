//! What a session does with its prompt. [`respond`] gets the request the
//! harness CLI parsed and returns the reply: the steps the assistant takes
//! (text, file writes, shell commands), in order, which
//! [`crate::harness_cli`] carries out and streams in the harness's format.
//!
//! A prompt whose first line is `vitrify generate <slug>:<U-###>`,
//! `vitrify repair <slug>:<U-###>` or `vitrify repair <slug>` (a repair of
//! the SDD's whole failure) is a session, scripted through variables:
//!
//! - `STUB_REFERENCE`: the reference tree, mirroring repository paths, the
//!   unit's files are copied from.
//! - `STUB_DEFECTS`: the defects, laid out `<kind>/<repository path>`;
//!   default `$STUB_REFERENCE/../defects`.
//! - `STUB_STATE`: a directory of attempt counters. Attempt n of a unit is
//!   its nth invocation across roles and runs, claimed by creating
//!   `<slug>-<U-###>-<n>` (`<slug>-repair-<n>` for an SDD's repair).
//! - `STUB_LOG`: a file that gets one line as each invocation starts and
//!   ends, `start|end <role> <subject> <n> <unix ms>`.
//! - `STUB_COST_USD`: the cost reported (default 0.01).
//! - `STUB_SCRIPT`: the rules of [`crate::script`]; a session no rule
//!   covers copies its files: a unit's own, or for an SDD's repair those of
//!   every unit of the SDD and its upstream SDDs.
//!
//! Any other prompt keeps the probe behaviour: `Reply with the single word
//! OK` answers `OK`, anything else fails. `STUB_RUN=<command>` makes any
//! session run that shell command first.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::harness_cli::Request;
use crate::script::{self, Action};
use crate::unit;

/// One thing the session does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Assistant text; the last one is the session's final text.
    Text(String),
    /// A shell command the session runs, through the harness's shell tool.
    Shell(String),
    /// A file the session writes, relative to its directory, through the
    /// harness's write tool.
    Write { path: String, content: Vec<u8> },
    /// A command run with no tool call to show for it.
    Exec(String),
    /// A pause with no output at all.
    Pause(u64),
    /// A pause that writes a stream line every 200 ms.
    Beat(u64),
}

/// The session's reply.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub steps: Vec<Step>,
    /// The harness's exit status.
    pub exit: u8,
    /// The cost the harness reports, where its format carries one.
    pub cost_usd: f64,
    /// Whether the stream ends with its final text and result; a crash
    /// stops after the steps.
    pub finished: bool,
    /// Written to stderr after the stream.
    pub stderr: Option<String>,
    /// The `STUB_LOG` line written when the session has ended.
    pub end_log: Option<String>,
    /// The stream ends on this error kind (`rate-limit`) instead of a
    /// result.
    pub error: Option<String>,
}

impl Reply {
    pub fn text(text: impl Into<String>) -> Reply {
        Reply {
            steps: vec![Step::Text(text.into())],
            exit: 0,
            cost_usd: 0.01,
            finished: true,
            stderr: None,
            end_log: None,
            error: None,
        }
    }
}

/// The prompt `vitrify init` and `vitrify probe` send.
const PROBE_PROMPT: &str = "Reply with the single word OK";

pub fn respond(request: &Request) -> Reply {
    let mut reply = answer(request);
    if let Ok(command) = std::env::var("STUB_RUN") {
        reply.steps.insert(0, Step::Shell(command));
    }
    reply
}

/// Called once the reply has been carried out and streamed.
pub fn ended(reply: &Reply) {
    if let Some(line) = &reply.end_log {
        log(line);
    }
}

fn answer(request: &Request) -> Reply {
    if let Some(marker) = Marker::read(&request.prompt) {
        return scripted(request, &marker);
    }
    if request.prompt.trim() == PROBE_PROMPT {
        return Reply::text("OK");
    }
    // the probe of a check tool's boundary: the allowed call, the refused
    // one, then the answer
    if request.prompt.contains("`vitrify check --probe`") {
        return Reply {
            steps: vec![
                Step::Shell("vitrify check --probe".into()),
                Step::Shell("touch vitrify-probe-denied".into()),
                Step::Text("OK".into()),
            ],
            ..Reply::text("")
        };
    }
    Reply {
        exit: 1,
        ..Reply::text(format!(
            "stub: nothing is scripted for this {} prompt",
            request.harness.name()
        ))
    }
}

/// What a prompt's first line says.
struct Marker {
    /// `generate` or `repair`.
    role: String,
    slug: String,
    /// `None` for a repair of the SDD's whole failure.
    unit: Option<String>,
}

impl Marker {
    fn read(prompt: &str) -> Option<Marker> {
        let first = prompt.lines().next()?.trim();
        let mut words = first.strip_prefix("vitrify ")?.split(' ');
        let (role, subject) = (words.next()?, words.next()?);
        if words.next().is_some() {
            return None;
        }
        match role {
            "generate" | "repair" if subject.contains(':') => {
                let (slug, unit) = subject.split_once(':')?;
                unit.starts_with("U-").then(|| Marker {
                    role: role.to_string(),
                    slug: slug.to_string(),
                    unit: Some(unit.to_string()),
                })
            }
            "repair" => Some(Marker {
                role: role.to_string(),
                slug: subject.to_string(),
                unit: None,
            }),
            _ => None,
        }
    }

    /// `calc:U-004`, or `calc:repair`: the subject of its script rules.
    fn subject(&self) -> String {
        match &self.unit {
            Some(unit) => format!("{}:{unit}", self.slug),
            None => format!("{}:repair", self.slug),
        }
    }

    /// The name of its attempt counters, without the attempt.
    fn counter(&self) -> String {
        format!("{}-{}", self.slug, self.unit.as_deref().unwrap_or("repair"))
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn log(line: &str) {
    let Some(path) = env("STUB_LOG") else {
        return;
    };
    if let Ok(mut f) = std::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Claims the next attempt of `counter` in `STUB_STATE`: 1 without one.
fn claim(counter: &str) -> u32 {
    let Some(dir) = env("STUB_STATE") else {
        return 1;
    };
    let _ = std::fs::create_dir_all(&dir);
    (1..10_000)
        .find(|n| {
            std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(Path::new(&dir).join(format!("{counter}-{n}")))
                .is_ok()
        })
        .unwrap_or(1)
}

/// A reply that fails the way a broken script should: loudly.
fn script_error(cause: String) -> Reply {
    Reply {
        exit: 2,
        finished: false,
        stderr: Some(format!("stub: {cause}")),
        ..Reply::text("")
    }
}

fn scripted(request: &Request, marker: &Marker) -> Reply {
    let n = claim(&marker.counter());
    let subject = match &marker.unit {
        Some(_) => marker.subject(),
        None => marker.slug.clone(),
    };
    let line = |what: &str| format!("{what} {} {subject} {n} {}", marker.role, now_ms());
    log(&line("start"));
    let script = env("STUB_SCRIPT").unwrap_or_default();
    let actions = match script::actions_for(&script, &marker.subject(), n) {
        Some(Ok(actions)) => actions,
        Some(Err(e)) => return script_error(e),
        None => vec![Action::Copy],
    };
    if let Some(ms) = actions.iter().find_map(|a| match a {
        Action::Sleep(ms) => Some(*ms),
        _ => None,
    }) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let cost = env("STUB_COST_USD")
        .and_then(|c| c.parse().ok())
        .unwrap_or(0.01);
    let mut reply = session(request, &marker.slug, marker.unit.as_deref(), &actions);
    reply.cost_usd = cost;
    reply.end_log = Some(line("end"));
    reply
}

fn reference() -> Result<PathBuf, String> {
    env("STUB_REFERENCE")
        .map(PathBuf::from)
        .ok_or_else(|| "STUB_REFERENCE is not set".to_string())
}

fn defects() -> Result<PathBuf, String> {
    match env("STUB_DEFECTS") {
        Some(d) => Ok(PathBuf::from(d)),
        None => Ok(reference()?.join("..").join("defects")),
    }
}

/// The writes that put each reference file `owns` matches in place, with
/// the files of `overlay` (when given) in place of those it also has.
fn copy_steps(owns: &[String], overlay: Option<&Path>) -> Result<Vec<Step>, String> {
    let root = reference()?;
    let mut steps = Vec::new();
    let defects: Vec<String> = overlay.map_or_else(Vec::new, |d| unit::owned_files(d, owns));
    let mut paths = unit::owned_files(&root, owns);
    paths.extend(defects.iter().cloned());
    paths.sort();
    paths.dedup();
    for path in paths {
        let from = match overlay {
            Some(dir) if defects.contains(&path) => dir.join(&path),
            _ => root.join(&path),
        };
        let content = std::fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        steps.push(Step::Write { path, content });
    }
    Ok(steps)
}

/// A session of a unit (`unit` set), or a repair of the SDD's whole
/// failure, whose `copy` copies every unit's files in its scope.
fn session(request: &Request, slug: &str, unit: Option<&str>, actions: &[Action]) -> Reply {
    let owns = match unit {
        Some(unit) => match unit::owns(&request.cwd, slug, unit) {
            Ok(owns) => owns,
            Err(e) => return script_error(e),
        },
        None => {
            let mut all = Vec::new();
            for s in unit::scope(&request.cwd, slug) {
                for u in unit::units(&request.cwd, &s) {
                    match unit::owns(&request.cwd, &s, &u) {
                        Ok(owns) => all.extend(owns),
                        Err(e) => return script_error(e),
                    }
                }
            }
            all
        }
    };
    let first_unit = unit::units(&request.cwd, slug)
        .into_iter()
        .next()
        .unwrap_or_else(|| "U-001".to_string());
    let mut steps = Vec::new();
    let mut questions: Vec<String> = Vec::new();
    let mut environment: Option<String> = None;
    let mut elsewhere: Option<String> = None;
    let mut problems: Vec<String> = Vec::new();
    let mut decisions: Vec<String> = Vec::new();
    let mut report = true;
    let mut did = Vec::new();
    for action in actions {
        let more = match action {
            Action::Copy => copy_steps(&owns, None),
            Action::Defect(kind) => match defects() {
                Ok(d) => copy_steps(&owns, Some(&d.join(kind))),
                Err(e) => Err(e),
            },
            Action::Outside(paths) => Ok(paths
                .iter()
                .map(|p| Step::Write {
                    path: p.clone(),
                    content: format!(
                        "written by the stub outside {slug}:{}'s owns\n",
                        unit.unwrap_or("repair")
                    )
                    .into_bytes(),
                })
                .collect()),
            Action::Shell(c) => Ok(vec![Step::Shell(c.clone())]),
            Action::Exec(c) => Ok(vec![Step::Exec(c.clone())]),
            Action::Question(q) => {
                questions.push(q.clone());
                Ok(Vec::new())
            }
            Action::Environment(e) => {
                environment = Some(e.clone());
                Ok(Vec::new())
            }
            Action::Elsewhere(e) => {
                elsewhere = Some(e.clone());
                Ok(Vec::new())
            }
            Action::Problem(p) => {
                problems.push(p.clone());
                Ok(Vec::new())
            }
            Action::Decide(d) => {
                decisions.push(d.clone());
                Ok(Vec::new())
            }
            Action::Check(args) => Ok(vec![Step::Shell(
                format!("vitrify check {args}").trim_end().to_string(),
            )]),
            Action::Note(text) => Ok(vec![Step::Shell(format!(
                "vitrify note '{}'",
                text.replace('\'', "'\\''")
            ))]),
            Action::Stall(ms) => Ok(vec![Step::Pause(*ms)]),
            Action::Beat(ms) => Ok(vec![Step::Beat(*ms)]),
            Action::RateLimit => {
                return Reply {
                    steps,
                    exit: 1,
                    error: Some("rate-limit".to_string()),
                    stderr: Some("API Error: 429 rate limit exceeded".to_string()),
                    ..Reply::text("")
                };
            }
            Action::Silent => {
                report = false;
                Ok(Vec::new())
            }
            Action::Crash => {
                return Reply {
                    steps,
                    exit: 1,
                    finished: false,
                    stderr: Some("stub: crashed".to_string()),
                    ..Reply::text("")
                };
            }
            Action::Sleep(_) | Action::Noop => Ok(Vec::new()),
        };
        match more {
            Ok(more) => steps.extend(more),
            Err(e) => return script_error(e),
        }
        did.push(action.name());
    }
    let who = match unit {
        Some(u) => format!("{slug}:{u}"),
        None => format!("{slug} repair"),
    };
    let mut text = format!("stub {who}: {}", did.join(", "));
    if report {
        let blocked = !questions.is_empty() || environment.is_some() || elsewhere.is_some();
        let mut line = serde_json::json!({
            "outcome": if blocked { "blocked" } else { "done" },
            "environment": environment,
            "elsewhere": elsewhere,
            "decisions": decisions,
            "problems": problems,
            "notes": text.clone(),
        });
        match unit {
            Some(u) => {
                line["unit"] = serde_json::Value::String(u.to_string());
                line["questions"] = serde_json::json!(questions);
            }
            None => {
                // a question of an SDD's repair names the unit it parks:
                // `<slug>:U-### text`, else the SDD's first unit
                let named: Vec<serde_json::Value> = questions
                    .iter()
                    .map(|q| {
                        let (u, text) = match q.split_once(' ') {
                            Some((u, rest)) if u.contains(":U-") => (u.to_string(), rest),
                            _ => (format!("{slug}:{first_unit}"), q.as_str()),
                        };
                        serde_json::json!({"unit": u, "question": text})
                    })
                    .collect();
                line["sdd"] = serde_json::Value::String(slug.to_string());
                line["questions"] = serde_json::Value::Array(named);
            }
        }
        text = format!("{text}\n{line}");
    }
    steps.push(Step::Text(text));
    Reply {
        steps,
        ..Reply::text("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_names_the_role_and_subject() {
        let m = Marker::read("vitrify repair calc:U-004\n\nbody").unwrap();
        assert_eq!(
            (m.role.as_str(), m.subject()),
            ("repair", "calc:U-004".to_string())
        );
        let r = Marker::read("vitrify repair calc\n").unwrap();
        assert_eq!(r.subject(), "calc:repair");
        assert_eq!(r.counter(), "calc-repair");
        assert!(Marker::read("Reply with the single word OK").is_none());
        assert!(Marker::read("vitrify generate calc").is_none());
    }
}
