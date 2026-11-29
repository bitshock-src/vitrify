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
/// A job's number within the run: each session, test pass, judge call and
/// publish has its own.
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

/// Everything that reaches the scheduler thread, on its one channel.
#[derive(Debug)]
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
        unit: UnitRef,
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
    Judged {
        job: JobId,
        sdd: Slug,
        ask: u32,
        out: Result<JudgeResult, ExecError>,
    },
    Published {
        job: JobId,
        sdd: Slug,
        out: Result<PublishOut, ExecError>,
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

/// One session to run: a unit's `n`th of the run, in pool slot `slot`, on
/// the work branch at `base`.
#[derive(Debug, Clone)]
pub struct SessionInput {
    pub unit: UnitRef,
    pub role: Role,
    pub n: u32,
    pub slot: usize,
    pub base: Oid,
    pub evidence: Option<Evidence>,
}

/// What a repair session is given: its unit's failing steps, the paths
/// dropped from its earlier sessions, and the judge's hint.
#[derive(Debug, Clone, Default)]
pub struct Evidence {
    pub steps: Vec<StepRecord>,
    pub dropped: Vec<String>,
    pub hint: Option<String>,
}

/// How a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEnd {
    Done {
        notes: String,
    },
    Question {
        question: String,
    },
    Environment {
        cause: String,
    },
    /// No report line: a timeout, a crash, or a stream without one.
    NoReport {
        cause: String,
    },
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct SessionResult {
    pub end: SessionEnd,
    /// Set when the session ended `Done` and its work landed.
    pub landed: Option<LandOutput>,
    /// The shell commands the session ran, from its log's tool calls.
    pub commands: Vec<String>,
    pub cost_usd: Option<f64>,
    pub millis: u64,
    pub log: PathBuf,
    pub stderr_tail: String,
}

/// A landing on the work branch.
#[derive(Debug, Clone)]
pub struct LandOutput {
    pub head: Oid,
    pub seq: u64,
    /// The owned paths that landed (added, edited or deleted).
    pub files: Vec<String>,
    /// The changed paths the unit does not own, which did not land.
    pub dropped: Vec<String>,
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
    /// Units whose rows run in the next test pass (§6.10), against mainline's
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

#[derive(Debug, Clone)]
pub struct TestResult {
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

/// One judge call: the failing steps and the units it may act on, with the
/// repairs each has had.
#[derive(Debug, Clone)]
pub struct JudgeInput {
    pub sdd: Slug,
    pub ask: u32,
    pub steps: Vec<StepRecord>,
    pub candidates: Vec<(UnitRef, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JudgeAction {
    Repair { unit: UnitRef, hint: String },
    Block { unit: UnitRef, question: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Actions {
        actions: Vec<JudgeAction>,
        environment: Option<String>,
    },
    Unreadable {
        tail: String,
    },
}

#[derive(Debug, Clone)]
pub struct JudgeResult {
    pub verdict: Verdict,
    pub cost_usd: Option<f64>,
    pub millis: u64,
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
    fn spawn_judge(&self, job: JobId, input: JudgeInput, cancel: Cancel, tx: Sender<Msg>);
    fn spawn_publish(&self, job: JobId, input: PublishInput, tx: Sender<Msg>);
    /// Places a failing pass's steps on units, inline.
    fn attribute(&self, sdd: &str, result: &TestResult, changed: &BTreeSet<UnitRef>)
    -> Attribution;
    /// Milliseconds since the run started.
    fn now_ms(&self) -> u64;
}

/// Where the scheduler's events and snapshots go: the run's records, or a
/// vector in tests.
pub trait Records {
    fn event(&mut self, event: Event);
    fn snapshot(&mut self, snapshot: &Snapshot);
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
    pub repair_attempts: u32,
    pub repair_cycles: u32,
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
