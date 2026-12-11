//! The types the scheduler and the executors share: the messages on the
//! scheduler's one channel, each job's input and result, cancellation, the
//! lock over the work branch and mainline, and the seam that lets the
//! scheduler run against a fake executor in its tests.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use super::cmd::KillHandle;
use super::events::Event;
pub use super::events::Role;
use super::snapshot::Snapshot;

/// A git object id, lowercase hex.
pub type Oid = String;
/// An SDD's slug.
pub type Slug = String;
/// A job's number within the run: each session, test pass and publish has
/// its own.
pub type JobId = u64;

/// A unit named with its SDD, printed `calc:U-004`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitRef {
    pub sdd: Slug,
    pub unit: String,
}

impl UnitRef {
    pub fn new(sdd: impl Into<String>, unit: impl Into<String>) -> UnitRef {
        UnitRef {
            sdd: sdd.into(),
            unit: unit.into(),
        }
    }

    /// Reads `<slug>:<U-###>`.
    pub fn parse(text: &str) -> Option<UnitRef> {
        let (sdd, unit) = text.split_once(':')?;
        (!sdd.is_empty() && unit.starts_with("U-")).then(|| UnitRef::new(sdd, unit))
    }
}

impl fmt::Display for UnitRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.sdd, self.unit)
    }
}

/// What a session works on: one unit, or one SDD's whole failure.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    Unit(UnitRef),
    Sdd(Slug),
}

impl Subject {
    /// The SDD it belongs to.
    pub fn sdd(&self) -> &str {
        match self {
            Subject::Unit(u) => &u.sdd,
            Subject::Sdd(s) => s,
        }
    }

    /// The unit, for a unit's session.
    pub fn unit(&self) -> Option<&UnitRef> {
        match self {
            Subject::Unit(u) => Some(u),
            Subject::Sdd(_) => None,
        }
    }

    /// The unit id records name it by; empty for a whole SDD.
    pub fn unit_id(&self) -> &str {
        self.unit().map_or("", |u| u.unit.as_str())
    }

    /// `<slug>-<unit>-<n>` or `<slug>-repair-<n>`: the name of a session's
    /// prompt and logs.
    pub fn stem(&self, n: u32) -> String {
        match self {
            Subject::Unit(u) => format!("{}-{}-{n}", u.sdd, u.unit),
            Subject::Sdd(s) => format!("{s}-repair-{n}"),
        }
    }

    /// Where its unlanded work is kept.
    pub fn partial_ref(&self) -> String {
        match self {
            Subject::Unit(u) => super::partial::unit_ref(u),
            Subject::Sdd(s) => super::partial::sdd_ref(s),
        }
    }
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Subject::Unit(u) => u.fmt(f),
            Subject::Sdd(s) => f.write_str(s),
        }
    }
}

/// Everything that reaches the scheduler thread, on its one channel. A
/// message is moved once, from its job to the scheduler, so a session's
/// result travels unboxed.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Msg {
    /// A signal arrived (from the signal watcher).
    Signal(i32),
    /// The channel was quiet for a second.
    Tick,
    /// A child process started (`alive`) or was reaped.
    Group {
        job: JobId,
        pgid: u32,
        label: String,
        alive: bool,
    },
    /// One step of a test pass ended.
    Step {
        job: JobId,
        sdd: Slug,
        pass: u32,
        step: StepRecord,
    },
    SessionDone {
        job: JobId,
        subject: Subject,
        role: Role,
        n: u32,
        slot: usize,
        out: Result<SessionResult, ExecError>,
    },
    TestDone {
        job: JobId,
        sdd: Slug,
        pass: u32,
        out: Result<TestResult, ExecError>,
    },
    Published {
        job: JobId,
        sdd: Slug,
        out: Result<PublishOut, ExecError>,
    },
    /// A session ran a check through `vitrify check`, or was refused one.
    Checked {
        sdd: Slug,
        /// `calc:U-004`, or `calc` for a repair of a whole SDD.
        subject: String,
        check: super::control::CheckRecord,
    },
    /// A session kept a note through `vitrify note`.
    Noted {
        sdd: Slug,
        subject: String,
        text: String,
    },
}

/// A job that could not do its work. While a signal is pending, an error is
/// the interrupt reaching vitrify's own children, not a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecError {
    pub message: String,
    pub interrupted: bool,
}

impl ExecError {
    /// An error from a job thread; `interrupted` when a signal is pending.
    pub fn new(message: impl Into<String>) -> ExecError {
        ExecError {
            message: message.into(),
            interrupted: super::signals::pending().is_some(),
        }
    }
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExecError {}

/// Stops one job: a flag its thread checks, and every child it registered
/// killed by process group.
#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelInner>);

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    children: Mutex<Vec<KillHandle>>,
}

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// Sets the flag and kills every registered child.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let children = match self.0.children.lock() {
            Ok(children) => children,
            Err(poisoned) => poisoned.into_inner(),
        };
        for child in children.iter() {
            child.kill();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// Registers a running child; kills it at once when the job is already
    /// cancelled.
    pub fn watch(&self, child: KillHandle) {
        {
            let mut children = match self.0.children.lock() {
                Ok(children) => children,
                Err(poisoned) => poisoned.into_inner(),
            };
            children.push(child.clone());
        }
        if self.is_cancelled() {
            child.kill();
        }
    }
}

impl fmt::Debug for Cancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cancel")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// What the one lock guards: the work branch's head and how many times it
/// moved, and the mainline tip as this run last saw it. It is held for every
/// move of `refs/vitrify/work`, for publishing, and for adding, removing and
/// pruning worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guarded {
    pub work: Oid,
    pub seq: u64,
    pub tip: Oid,
}

pub type RepoLock = Arc<Mutex<Guarded>>;

/// One session to run: its subject's `n`th of the run, in pool slot
/// `slot`, on the work branch at `base`.
#[derive(Debug, Clone)]
pub struct SessionInput {
    pub subject: Subject,
    pub role: Role,
    pub n: u32,
    pub slot: usize,
    pub base: Oid,
    /// For a repair: what it repairs.
    pub repair: Option<RepairInput>,
    /// Why the last session of this subject in this run ended without
    /// landing, for the prompt's "Your previous attempt".
    pub previous: Option<String>,
    /// The units without landed code on the work branch at dispatch: a
    /// generate prompt says which producers of its contracts have landed.
    pub unlanded: BTreeSet<UnitRef>,
    /// Its SDD's command-pool priority, which its checks wait at.
    pub prio: Prio,
}

/// What a repair session is given.
#[derive(Debug, Clone, Default)]
pub struct RepairInput {
    /// The failing steps of the pass it repairs, in pass order.
    pub steps: Vec<StepRecord>,
    /// The leads: for each failing step, by its name, the units attribution
    /// points to.
    pub leads: Vec<(String, Vec<UnitRef>)>,
    /// Repair session `cycle` of `cycles` for this SDD in this run; `cycles`
    /// 0 outside a run (`vitrify repair`).
    pub cycle: u32,
    pub cycles: u32,
    /// The earlier sessions of this run of the units in scope, and of this
    /// SDD's repairs, oldest first.
    pub earlier: Vec<Attempt>,
    /// The hint the agent gave (`vitrify repair --hint`).
    pub hint: Option<String>,
}

/// One session that ended, as later repairs and the handoff bundle tell of
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attempt {
    /// `calc:U-004`, or `calc` for a repair of a whole SDD.
    pub subject: String,
    pub role: String,
    pub n: u32,
    /// `done`, `blocked`, `failed` or `cancelled`.
    pub outcome: String,
    /// Why it ended, when it did not land.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub closing: String,
    /// The paths its landing wrote.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landed: Vec<String>,
    /// The paths dropped from its landing, with nothing landed for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<String>,
    /// Its landing commit on the work branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing: Option<Oid>,
    /// The commit its unlanded work was kept in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<Oid>,
    /// The diff of its landing, bounded; filled where git is at hand.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diff: String,
}

pub use crate::harness::ErrorKind;

/// How a session ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SessionEnd {
    Done,
    /// Blocked on gaps in the spec: every question, each with the unit it
    /// parks.
    Questions {
        questions: Vec<(UnitRef, String)>,
    },
    /// Blocked by a cause in the machine.
    Environment {
        cause: String,
    },
    /// Blocked because the fix lies in a path the session may not change.
    Elsewhere {
        cause: String,
    },
    /// No readable report: stopped for silence, a crash, a non-zero exit, a
    /// failed call, or a stream without a report line.
    NoReport {
        cause: String,
    },
    #[default]
    Cancelled,
}

impl SessionEnd {
    /// The outcome word records use: `done`, `blocked`, `failed` or
    /// `cancelled`.
    pub fn word(&self) -> &'static str {
        match self {
            SessionEnd::Done => "done",
            SessionEnd::Questions { .. }
            | SessionEnd::Environment { .. }
            | SessionEnd::Elsewhere { .. } => "blocked",
            SessionEnd::NoReport { .. } => "failed",
            SessionEnd::Cancelled => "cancelled",
        }
    }
}

/// What a session's report says besides its outcome, kept with any
/// outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reported {
    pub decisions: Vec<String>,
    pub problems: Vec<String>,
    pub notes: String,
    /// The reply's last text before its report line, at most 2 KiB.
    pub closing: String,
}

#[derive(Debug, Clone, Default)]
pub struct SessionResult {
    pub end: SessionEnd,
    /// What its report said besides the outcome; `None` without a report.
    pub report: Option<Reported>,
    /// Set when the session ended `Done` and its work landed.
    pub landed: Option<LandOutput>,
    /// The calls of `vitrify check` and `vitrify note` that ran.
    pub checks: Vec<String>,
    /// Every other shell command that ran.
    pub commands: Vec<String>,
    /// The shell commands its harness refused.
    pub refused: Vec<String>,
    pub cost_usd: Option<f64>,
    pub millis: u64,
    pub log: PathBuf,
    pub stderr_tail: String,
    /// Stopped by the backstop: its output stayed silent too long.
    pub stalled: bool,
    /// The kind of error a failed call reported, from its stream.
    pub error: Option<ErrorKind>,
    /// The last lines of its output, for the cause a stop is told by.
    pub output_tail: String,
    /// The commit its unlanded work was kept in
    /// (`refs/vitrify/partial/…`).
    pub kept: Option<Oid>,
}

/// A landing on the work branch.
#[derive(Debug, Clone, Default)]
pub struct LandOutput {
    pub head: Oid,
    pub seq: u64,
    /// The owned paths that landed (added, edited or deleted).
    pub files: Vec<String>,
    /// The changed paths the session may not land, which did not.
    pub dropped: Vec<String>,
    /// The paths another landing changed on the work branch since the
    /// session's base, which did not land either.
    pub conflicts: Vec<String>,
    /// The units whose files landed.
    pub units: Vec<UnitRef>,
    /// Whether any file changed; a landing with none still records the trace.
    pub changed: bool,
    pub facts: TreeFacts,
}

/// What the scheduler needs to know about the work branch at one head,
/// computed after the move numbered `seq`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeFacts {
    pub head: Oid,
    pub seq: u64,
    pub sdds: BTreeMap<Slug, SddFacts>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SddFacts {
    /// The SDD's test key at the head.
    pub key: String,
    /// Units whose rows run in the next test pass, against mainline's
    /// recorded state.
    pub dirty: BTreeSet<String>,
    /// Units whose trace on the work branch does not match their spec.
    pub needs_code: BTreeSet<String>,
}

/// One test pass to run.
#[derive(Debug, Clone)]
pub struct TestInput {
    pub sdd: Slug,
    pub pass: u32,
    pub commit: Oid,
    pub key: String,
    pub dirty: BTreeSet<String>,
    pub prio: Prio,
}

/// Command-pool priority: the greatest is served first, so the longest
/// recorded test time wins, then upstream SDDs (lower topological rank),
/// then slug order.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Prio {
    pub seconds: u64,
    pub rank: Reverse<u32>,
    pub slug: Reverse<Slug>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepKind {
    Bootstrap,
    Build,
    Lint,
    Row,
    Test,
}

/// One step of a test pass.
#[derive(Debug, Clone)]
pub struct StepRecord {
    pub kind: StepKind,
    /// `bootstrap`, `build`, `lint`, `row-<k>` or `test`.
    pub name: String,
    pub command: String,
    /// For a row: the units whose Verification tables list it.
    pub row_units: Vec<String>,
    pub passed: bool,
    /// -1 when a signal ended it.
    pub exit: i32,
    pub millis: u64,
    pub log: PathBuf,
    /// For a failing step: its last 200 lines, at most 16 KiB.
    pub tail: String,
    /// A row that failed beside others and passed alone.
    pub flaky: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TestResult {
    /// The pass's number in the run.
    pub pass: u32,
    pub commit: Oid,
    pub key: String,
    pub passed: bool,
    pub steps: Vec<StepRecord>,
    pub millis: u64,
    pub cancelled: bool,
}

/// A failing step placed on units: `step` indexes the pass's steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub step: usize,
    pub units: Vec<UnitRef>,
    /// Placed on more than one unit, or on a unit other than the one whose
    /// row failed.
    pub across: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attribution {
    pub placed: Vec<Placement>,
    /// Failing steps no path or row places.
    pub unplaced: Vec<usize>,
}

/// One SDD to publish.
#[derive(Debug, Clone)]
pub struct PublishInput {
    pub sdd: Slug,
    /// The commit whose tree passed, or the work head when no pass was needed.
    pub commit: Oid,
    /// The passing test key and its seconds; `None` keeps the recorded test.
    pub pass: Option<(String, u64)>,
    /// False for a publish of questions only.
    pub code: bool,
    pub generated: Vec<String>,
    pub repaired: Vec<String>,
    /// Units a person fixed by hand (`vitrify land`).
    pub hand_fixed: Vec<String>,
    /// (unit, question) pairs to append to decisions.md.
    pub questions: Vec<(String, String)>,
}

/// What became of the primary checkout after a publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    NotCheckedOut,
    Followed,
    Behind { warning: String },
}

#[derive(Debug, Clone)]
pub enum PublishOut {
    Published {
        commit: Oid,
        follow: Follow,
        rejections: u32,
        /// The `Q-###` ids appended.
        asked: Vec<String>,
    },
    /// Mainline changed an input or the spec: it was merged into the work
    /// branch, and the SDD is tested again.
    Retest {
        facts: TreeFacts,
    },
    Blocked {
        cause: String,
    },
}

/// The scheduler's view of the executors. The real one spawns threads; the
/// scheduler's tests use a fake that records each call and answers it from
/// a script.
pub trait Exec {
    fn spawn_session(&self, job: JobId, input: SessionInput, cancel: Cancel, tx: Sender<Msg>);
    fn spawn_test(&self, job: JobId, input: TestInput, cancel: Cancel, tx: Sender<Msg>);
    fn spawn_publish(&self, job: JobId, input: PublishInput, tx: Sender<Msg>);
    /// Places a failing pass's steps on units of `scope` (the SDD and its
    /// upstream SDDs), inline.
    fn attribute(
        &self,
        sdd: &str,
        scope: &[Slug],
        result: &TestResult,
        changed: &BTreeSet<UnitRef>,
    ) -> Attribution;
    /// The units of the SDDs `scope`, with their owned and reading-set
    /// paths: what a handoff bundle lists.
    fn scope_units(&self, scope: &[Slug]) -> Vec<super::handoff::ScopeUnit>;
    /// Milliseconds since the run started.
    fn now_ms(&self) -> u64;
}

/// Where the scheduler's events and snapshots go: the run's records, or a
/// vector in tests.
pub trait Records {
    fn event(&mut self, event: Event);
    fn snapshot(&mut self, snapshot: &Snapshot);
    /// Writes an SDD's handoff bundle.
    fn handoff(&mut self, bundle: super::handoff::Bundle);
}

/// What the scheduler starts from.
#[derive(Debug, Clone)]
pub struct RunPlan {
    pub job: String,
    /// In topological order, upstream first.
    pub sdds: Vec<SddPlan>,
    pub facts: TreeFacts,
    /// Units the previous work branch supplied.
    pub carried: Vec<UnitRef>,
    /// Of those, units a person fixed by hand (`vitrify land`).
    pub hand_fixed: Vec<UnitRef>,
}

#[derive(Debug, Clone)]
pub struct SddPlan {
    pub slug: Slug,
    pub upstream: BTreeSet<Slug>,
    pub downstream: BTreeSet<Slug>,
    /// A lint error, or an upstream SDD's, that keeps it from building.
    pub blocked: Option<String>,
    pub recorded_key: Option<String>,
    pub recorded_seconds: u64,
    pub units: Vec<UnitPlan>,
}

#[derive(Debug, Clone)]
pub struct UnitPlan {
    pub id: String,
    /// Why the unit needs code, when it does.
    pub needs_code: Option<String>,
    /// Why the unit gets no session, when it is blocked.
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct SchedCfg {
    pub workers: usize,
    pub repair_cycles: u32,
    /// `vitrify run --handoff`: a failing pass is handed off, not repaired.
    pub handoff: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_ref_prints_and_parses_as_slug_colon_id() {
        let unit = UnitRef::new("calc", "U-004");
        assert_eq!(unit.to_string(), "calc:U-004");
        assert_eq!(UnitRef::parse("calc:U-004"), Some(unit));
        assert_eq!(UnitRef::parse("calc"), None);
        assert_eq!(UnitRef::parse(":U-004"), None);
    }

    #[test]
    fn priority_serves_the_longest_test_time_then_upstream_then_slug() {
        let p = |seconds, rank, slug: &str| Prio {
            seconds,
            rank: Reverse(rank),
            slug: Reverse(slug.to_string()),
        };
        let mut all = [p(10, 1, "b"), p(90, 2, "c"), p(10, 0, "z"), p(10, 1, "a")];
        all.sort();
        all.reverse();
        let order: Vec<&str> = all.iter().map(|p| p.slug.0.as_str()).collect();
        assert_eq!(order, ["c", "z", "a", "b"]);
    }

    #[test]
    fn cancel_flags_the_job_for_every_clone() {
        let cancel = Cancel::new();
        let clone = cancel.clone();
        assert!(!clone.is_cancelled());
        cancel.cancel();
        assert!(clone.is_cancelled());
    }
}
