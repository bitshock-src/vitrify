//! `events.jsonl`: one JSON object per line, appended as the run goes and
//! flushed per event, so `vitrify status --follow` and a post-mortem read the
//! run as it happened. Also the UTC clock the records use.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use super::report::{Figures, count, duration};
use super::snapshot::RunState;

/// Which kind of session an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Generate,
    Repair,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Generate => "generate",
            Role::Repair => "repair",
        }
    }
}

/// How a failure was placed on units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Placed {
    /// By the paths the failing step's output names, or the rows that list it.
    Path,
    /// By one `judge` call.
    Judge,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One thing that happened in a run. Units are written `U-004`, SDDs by slug.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    /// The run began: its identity and settings.
    RunStarted {
        job: String,
        pid: u32,
        /// The commit the run builds.
        base: String,
        mainline: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote: Option<String>,
        harness: String,
        workers: u32,
        jobs: u32,
    },
    /// A session started.
    Dispatched {
        sdd: String,
        unit: String,
        role: Role,
        attempt: u32,
    },
    /// A session's work landed on the work branch.
    Landed {
        sdd: String,
        unit: String,
        role: Role,
        attempt: u32,
        /// Files written to the work branch.
        files: u32,
        /// Paths the session changed that its unit does not own; they did not land.
        #[serde(default)]
        dropped: Vec<String>,
        /// The shell commands the session ran, from its log's tool calls.
        #[serde(default)]
        commands: Vec<String>,
    },
    /// A session ended without a usable report.
    SessionFailed {
        sdd: String,
        unit: String,
        role: Role,
        attempt: u32,
        cause: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log: Option<String>,
        /// Whether the unit is dispatched again.
        #[serde(default, skip_serializing_if = "is_false")]
        retry: bool,
    },
    /// A unit or an SDD stopped, with its cause.
    Blocked {
        sdd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        cause: String,
    },
    /// A test pass began.
    TestStarted { sdd: String, pass: u32 },
    /// One step of a test pass ended.
    Step {
        sdd: String,
        pass: u32,
        /// `bootstrap`, `build`, `lint`, `row` or `test`.
        step: String,
        command: String,
        /// The exit status; -1 when a signal ended it.
        exit: i32,
        millis: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log: Option<String>,
        /// A row that failed beside other commands and passed alone.
        #[serde(default, skip_serializing_if = "is_false")]
        flaky: bool,
    },
    /// A test pass ended.
    TestFinished {
        sdd: String,
        pass: u32,
        passed: bool,
        /// The SDD's first test pass of this run.
        first_pass: bool,
        millis: u64,
        /// Stopped before its end; a cancelled pass counts in no figure.
        #[serde(default, skip_serializing_if = "is_false")]
        cancelled: bool,
    },
    /// A failing step was placed on units.
    Attributed {
        sdd: String,
        step: String,
        units: Vec<String>,
        placed: Placed,
        /// More than one unit, or a unit other than the one whose row failed.
        across_units: bool,
    },
    /// The judge replied.
    Judged {
        sdd: String,
        #[serde(default)]
        repair: Vec<String>,
        #[serde(default)]
        block: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// An SDD reached mainline.
    Published {
        sdd: String,
        commit: String,
        #[serde(default)]
        generated: Vec<String>,
        #[serde(default)]
        repaired: Vec<String>,
        test_passes: u32,
        /// The primary checkout was left as it was: what is in the way, and
        /// the fix.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        behind: Option<String>,
    },
    /// The run ended: its state, exit status and the report's figures.
    RunEnded {
        state: RunState,
        exit: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figures: Option<Figures>,
    },
}

impl Event {
    /// One line saying what happened, for `status --follow`.
    pub fn summary(&self) -> String {
        match self {
            Event::RunStarted {
                job,
                base,
                mainline,
                harness,
                workers,
                jobs,
                ..
            } => format!(
                "run-started {job} at {} on {mainline} · harness {harness} · {workers} workers · {jobs} jobs",
                short(base)
            ),
            Event::Dispatched {
                sdd,
                unit,
                role,
                attempt,
            } => format!("dispatched {sdd}:{unit} {} {attempt}", role.as_str()),
            Event::Landed {
                sdd,
                unit,
                role,
                attempt,
                files,
                dropped,
                commands,
            } => {
                let mut s = format!(
                    "landed {sdd}:{unit} {} {attempt} · {}",
                    role.as_str(),
                    count(*files as usize, "file", "files")
                );
                if !dropped.is_empty() {
                    s += &format!(" · dropped {}", dropped.join(", "));
                }
                if !commands.is_empty() {
                    s += &format!(" · ran {}", count(commands.len(), "command", "commands"));
                }
                s
            }
            Event::SessionFailed {
                sdd,
                unit,
                role,
                attempt,
                cause,
                log,
                retry,
            } => {
                let mut s = format!(
                    "session-failed {sdd}:{unit} {} {attempt}: {cause}",
                    role.as_str()
                );
                if *retry {
                    s += " · dispatched again";
                }
                if let Some(log) = log {
                    s += &format!(" · log {log}");
                }
                s
            }
            Event::Blocked { sdd, unit, cause } => match unit {
                Some(unit) => format!("blocked {sdd}:{unit}: {cause}"),
                None => format!("blocked {sdd}: {cause}"),
            },
            Event::TestStarted { sdd, pass } => format!("test-started {sdd} pass {pass}"),
            Event::Step {
                sdd,
                pass,
                step,
                exit,
                millis,
                flaky,
                ..
            } => {
                let verdict = if *exit == 0 { "ok" } else { "failed" };
                let mut s = format!(
                    "step {sdd} pass {pass} {step} {verdict} · exit {exit} · {}",
                    duration(millis / 1000)
                );
                if *flaky {
                    s += " · flaky";
                }
                s
            }
            Event::TestFinished {
                sdd,
                pass,
                passed,
                first_pass,
                millis,
                cancelled,
            } => format!(
                "test-finished {sdd} pass {pass} {}{} · {}",
                if *cancelled {
                    "cancelled"
                } else if *passed {
                    "passed"
                } else {
                    "failed"
                },
                if *first_pass { " (first pass)" } else { "" },
                duration(millis / 1000)
            ),
            Event::Attributed {
                sdd,
                step,
                units,
                placed,
                across_units,
            } => format!(
                "attributed {sdd} {step} to {} by {}{}",
                if units.is_empty() {
                    "no unit".to_string()
                } else {
                    units.join(", ")
                },
                match placed {
                    Placed::Path => "path",
                    Placed::Judge => "the judge",
                },
                if *across_units {
                    " · across units"
                } else {
                    ""
                }
            ),
            Event::Judged {
                sdd,
                repair,
                block,
                environment,
            } => {
                let mut s = format!(
                    "judged {sdd}: repair {} · block {}",
                    repair.len(),
                    block.len()
                );
                if let Some(env) = environment {
                    s += &format!(" · environment: {env}");
                }
                s
            }
            Event::Published {
                sdd,
                commit,
                test_passes,
                behind,
                ..
            } => {
                let mut s = format!(
                    "published {sdd} {} · {}",
                    short(commit),
                    count(*test_passes as usize, "test pass", "test passes")
                );
                if let Some(behind) = behind {
                    s += &format!(" · {behind}");
                }
                s
            }
            Event::RunEnded { state, exit, .. } => {
                format!("run-ended {} · exit {exit}", state.as_str())
            }
        }
    }
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// An event with its UTC timestamp, as one line of `events.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub ts: String,
    #[serde(flatten)]
    pub event: Event,
}

impl Record {
    /// `HH:MM:SS` of the timestamp, then the event's summary.
    pub fn line(&self) -> String {
        let time = self.ts.get(11..19).unwrap_or(&self.ts);
        format!("{time} {}", self.event.summary())
    }
}

/// The appender: one object per line, each written with one `write` and
/// flushed, so a reader sees whole events and at worst one torn last line.
pub struct EventLog {
    file: fs_err::File,
}

impl EventLog {
    /// Opens `events.jsonl` for appending, creating it.
    pub fn open(path: &Path) -> anyhow::Result<EventLog> {
        let file = fs_err::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(EventLog { file })
    }

    /// Appends the event stamped with the time now.
    pub fn append(&mut self, event: Event) -> anyhow::Result<()> {
        self.append_record(&Record {
            ts: now_utc(),
            event,
        })
    }

    /// Appends a record with its own timestamp.
    pub fn append_record(&mut self, record: &Record) -> anyhow::Result<()> {
        let mut line = serde_json::to_string(record).context("cannot encode an event")?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.file.flush()?;
        Ok(())
    }
}

/// Parses the whole lines of `bytes`, and a last line without a newline when
/// it is complete JSON. Returns the records and how many bytes they used; a
/// torn last line is left unused. A bad line before the last is an error.
fn parse_lines(bytes: &[u8]) -> anyhow::Result<(Vec<Record>, usize)> {
    let mut records = Vec::new();
    let mut used = 0;
    while used < bytes.len() {
        let rest = &bytes[used..];
        let (line, next, whole) = match rest.iter().position(|b| *b == b'\n') {
            Some(i) => (&rest[..i], used + i + 1, true),
            None => (rest, bytes.len(), false),
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            used = next;
            continue;
        }
        match serde_json::from_slice::<Record>(line) {
            Ok(record) => records.push(record),
            Err(_) if !whole => break,
            Err(err) => anyhow::bail!("a line of events.jsonl does not parse: {err}"),
        }
        used = next;
    }
    Ok((records, used))
}

/// Reads every event of `events.jsonl`, ignoring a torn last line. A file
/// that does not exist has no events.
pub fn read_events(path: &Path) -> anyhow::Result<Vec<Record>> {
    let bytes = match fs_err::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    Ok(parse_lines(&bytes)?.0)
}

/// Reads an `events.jsonl` as it grows: each [`poll`](EventTail::poll)
/// returns the events appended since the last, and holds back a line still
/// being written.
pub struct EventTail {
    path: PathBuf,
    offset: u64,
}

impl EventTail {
    pub fn new(path: &Path) -> EventTail {
        EventTail {
            path: path.to_path_buf(),
            offset: 0,
        }
    }

    pub fn poll(&mut self) -> anyhow::Result<Vec<Record>> {
        let mut file = match fs_err::File::open(&self.path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (records, used) = parse_lines(&bytes)?;
        self.offset += used as u64;
        Ok(records)
    }
}

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The time now as `2026-11-27T10:15:00Z`.
pub fn now_utc() -> String {
    format_utc(now_secs())
}

/// Year, month and day of a count of days since 1970-01-01 in the proleptic
/// Gregorian calendar (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Year, month, day, hour, minute and second of Unix seconds.
fn civil(secs: u64) -> (i64, u32, u32, u64, u64, u64) {
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    (y, m, d, rem / 3_600, rem % 3_600 / 60, rem % 60)
}

/// Unix seconds as `2026-11-27T10:15:00Z`.
pub fn format_utc(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Unix seconds as `20261127T101500Z`, the form inside a job id.
pub fn format_stamp(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}
