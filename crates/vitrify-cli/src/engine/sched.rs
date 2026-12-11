//! The scheduler: the one thread that makes every decision of a run. It reads
//! one channel of [`Msg`]s, keeps the state of every unit and every SDD,
//! dispatches sessions, test passes and publishes through an [`Exec`], and
//! records what happens through [`Records`]: an event at each transition,
//! the run's progress in the snapshot after each batch of messages, and a
//! handoff bundle for each SDD that ends blocked with a failing pass. It
//! never calls git and never waits on anything but its channel.
//!
//! A unit is `Clean`, `Queued` for a generate session, `Running` one,
//! `Landed`, or `Blocked`. An SDD is `Idle` until it is due, `Testing`, then
//! `Idle` again with a pass, or with a failure that is `SetAside` until its
//! upstream SDDs pass and is then acted on: attributed, counted, and either
//! handed off (`vitrify run --handoff`, or its budget spent) or given one
//! repair session that reads the whole failure (`Repairing`); with a pass at
//! its current key it is `Publishing`, then `Published`; it may end `Clean`
//! (nothing to do) or `Blocked`. Each transition has one function below,
//! and the predicates that decide them are named (`due`, `passed_now`,
//! `publishable`, …).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use super::events::{Event, now_utc};
use super::handoff::{self, Bundle};
use super::job::{
    Attempt, Cancel, Exec, ExecError, Follow, JobId, Msg, Oid, Prio, PublishInput, PublishOut,
    Records, RepairInput, Role, RunPlan, SchedCfg, SessionEnd, SessionInput, SessionResult, Slug,
    StepKind, StepRecord, Subject, TestInput, TestResult, TreeFacts, UnitRef,
};
use super::report::{
    Failures, Figures, FirstPass, Flaky, Outcome, Report, Reported, SddLine, Sessions,
    Verdict as ReportVerdict,
};
use super::snapshot::{
    FailingStep, Phase, ProcessGroup, RunState, SddStatus, SessionInFlight, Snapshot,
};
use crate::exit;

/// How long a stopping run waits for its jobs to answer.
const DRAIN_MS: u64 = 30_000;
/// The harness check looks at this many first sessions of the run …
const HARNESS_SESSIONS: usize = 3;
/// … each ending without a report within this long.
const HARNESS_MS: u64 = 60_000;
/// How long the loop waits on its channel before it ticks.
const TICK: Duration = Duration::from_secs(1);
/// The first back-off after a transient error (a rate limit, an overloaded
/// service), doubled with each in a row …
const BACKOFF_MS: u64 = 30_000;
/// … up to this.
const BACKOFF_MAX_MS: u64 = 15 * 60_000;

/// How a run ended: what `cmd::run` records, prints and exits with.
#[derive(Debug, Clone)]
pub struct RunEnd {
    pub state: RunState,
    pub exit: u8,
    pub report: Report,
    /// The last line of stderr for a run that failed: `error: <cause> → <fix>`.
    pub error: Option<String>,
    /// Process groups not yet reaped when the run stopped.
    pub groups: Vec<ProcessGroup>,
}

/// Drives the scheduler until it is done: waits on the channel up to a second
/// (a quiet second is a [`Msg::Tick`]), handles every message waiting, pumps
/// once per batch, and ends with [`Sched::finish`]. Calls [`Sched::start`]
/// first.
pub fn run_loop<E: Exec, R: Records>(mut sched: Sched<E, R>, rx: Receiver<Msg>) -> RunEnd {
    sched.start();
    sched.pump();
    while !sched.done() {
        // the scheduler holds a sender itself, so the channel never closes
        let first = rx.recv_timeout(TICK).unwrap_or(Msg::Tick);
        sched.handle(first);
        while let Ok(msg) = rx.try_recv() {
            sched.handle(msg);
        }
        sched.pump();
    }
    sched.finish()
}

/// Copies the part of a snapshot the scheduler keeps onto the recorder's:
/// the live process groups, each SDD's phase and passes, the sessions in
/// flight, the failing steps and the handoff bundles. The rest is the
/// recorder's.
pub fn copy_progress(from: &Snapshot, to: &mut Snapshot) {
    to.process_groups = from.process_groups.clone();
    to.sdds = from.sdds.clone();
    to.sessions = from.sessions.clone();
    to.failing = from.failing.clone();
    to.handoff = from.handoff.clone();
}

/// Why a unit is blocked, as far as the scheduler acts on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    /// Parked on questions: its SDD is tested and may publish without it.
    Question,
    /// Its session failed, or named a cause in the machine or elsewhere:
    /// it has no code, and its SDD is not tested while it has none.
    NoCode,
    /// Anything else: a lint block, a landing that still needs code.
    Other,
}

#[derive(Debug, Clone)]
struct Block {
    cause: String,
    kind: BlockKind,
}

#[derive(Debug, Clone, Default)]
enum UnitSt {
    /// Nothing to do: its code matches its spec, or it waits for its SDD.
    #[default]
    Clean,
    /// Queued for a generate session.
    Queued,
    Running,
    Landed,
    Blocked(Block),
}

#[derive(Debug, Default)]
struct Unit {
    st: UnitSt,
    /// Sessions of the unit in this run, retries included; names its logs.
    n: u32,
    /// The session now queued or running retries one that ended without a report.
    retried: bool,
    /// A generate session of it landed in this run.
    generated: bool,
    /// A repair landed its files in this run.
    repaired: bool,
    /// A person fixed it by hand, on the previous work branch.
    hand_fixed: bool,
    /// Its code changed in this run, or the previous work branch supplied it.
    changed: bool,
    /// The questions a session raised …
    questions: Vec<String>,
    /// … and their `Q-###` once a publish appended them to decisions.md.
    asked: Vec<String>,
    /// Why its last session in this run ended without landing; its next
    /// session hears it.
    previous: Option<String>,
    /// Transient errors in a row; each doubles the back-off.
    backoff: u32,
    /// Queued after a transient error: not dispatched before this time.
    not_before: u64,
    prio: (Prio, Reverse<String>),
}

#[derive(Debug, Default)]
enum SddSt {
    #[default]
    Idle,
    Testing {
        job: JobId,
    },
    /// A failing pass waiting for its upstream SDDs to pass.
    SetAside(Box<TestResult>),
    /// A failing pass given its one repair session.
    Repairing(Cycle),
    Publishing,
    Published {
        key: String,
    },
    Clean,
    Blocked(String),
}

/// One repair cycle: the one session a failing pass gets.
#[derive(Debug)]
struct Cycle {
    /// The session's job once it runs; `None` while it is queued.
    job: Option<JobId>,
    last: TestResult,
}

/// The failing pass an SDD was last acted on with: what its repair reads
/// and its bundle holds.
#[derive(Debug, Clone)]
struct Failing {
    result: TestResult,
    /// For each failing step, by name, the units attribution points to.
    leads: Vec<(String, Vec<UnitRef>)>,
}

#[derive(Debug, Clone)]
struct Pass {
    key: String,
    commit: Oid,
    seconds: u64,
}

/// A unit landed since its SDD's last publish, and how.
#[derive(Debug, Clone, Copy, Default)]
struct Fresh {
    generated: bool,
    repaired: bool,
    hand_fixed: bool,
}

/// A repair to score at its SDD's next pass: the checks it was given.
#[derive(Debug)]
struct Given {
    checks: Vec<String>,
}

#[derive(Debug, Default)]
struct Sdd {
    st: SddSt,
    upstream: BTreeSet<Slug>,
    downstream: BTreeSet<Slug>,
    units: Vec<UnitRef>,
    prio: Prio,
    recorded_key: Option<String>,
    /// The last passing pass of this run.
    pass: Option<Pass>,
    /// A pass of this run not yet published.
    pass_unpublished: bool,
    /// Passes that ended, not cancelled: the report's and the budget's count.
    passes: u32,
    /// Passes started, cancelled ones included: numbers each pass's logs.
    started: u32,
    /// Whether its first counted pass of the run passed.
    first: Option<bool>,
    /// Repair cycles that changed a file and led to another pass.
    cycles: u32,
    fresh: BTreeMap<String, Fresh>,
    given: Vec<Given>,
    /// The units whose questions blocked it.
    asks: Vec<UnitRef>,
    /// A questions-only publish of it failed; it is not tried again.
    questions_failed: bool,
    /// Its last publish commit in this run.
    published: Option<Oid>,
    /// Repair sessions given in this run, one per cycle.
    repairs: u32,
    /// Sessions of its repair in this run, retries included; names logs.
    repair_n: u32,
    /// The repair session queued or running retries one without a report.
    repair_retried: bool,
    /// Why its last repair session ended without landing.
    repair_previous: Option<String>,
    repair_backoff: u32,
    repair_not_before: u64,
    /// The failing pass it was last acted on with.
    failing: Option<Failing>,
    /// Its handoff bundle was written.
    bundled: bool,
}

#[derive(Debug)]
enum Work {
    Session {
        subject: Subject,
        role: Role,
        n: u32,
        slot: usize,
    },
    Test {
        sdd: Slug,
        pass: u32,
    },
    Publish {
        sdd: Slug,
        key: String,
        code: bool,
        generated: Vec<String>,
        repaired: Vec<String>,
        hand_fixed: Vec<String>,
        questions: Vec<UnitRef>,
    },
}

#[derive(Debug)]
struct Job {
    work: Work,
    /// None for a publish, which runs to its end.
    cancel: Option<Cancel>,
    since: u64,
}

#[derive(Debug, Clone)]
enum Stop {
    Interrupted,
    Failed(String),
}

/// Time in which at least one job of a kind ran: the union of their intervals.
#[derive(Debug, Default)]
struct Busy {
    running: u32,
    since: u64,
    total: u64,
}

impl Busy {
    fn begin(&mut self, now: u64) {
        if self.running == 0 {
            self.since = now;
        }
        self.running += 1;
    }

    fn end(&mut self, now: u64) {
        self.running = self.running.saturating_sub(1);
        if self.running == 0 {
            self.total += now.saturating_sub(self.since);
        }
    }

    fn seconds(&self, now: u64) -> u64 {
        let open = if self.running > 0 {
            now.saturating_sub(self.since)
        } else {
            0
        };
        (self.total + open) / 1000
    }
}

/// The report's counters, kept as the run goes.
#[derive(Debug, Default)]
struct Tally {
    sessions: Sessions,
    failures: Failures,
    reported: Reported,
    /// Every problem a session reported: `calc U-004 problem: …`.
    problems: Vec<String>,
    cost: Option<f64>,
    generate: Busy,
    test: Busy,
    /// The run's first sessions, and whether each ended without a report
    /// within [`HARNESS_MS`] (None while it runs).
    first: Vec<(JobId, Option<bool>)>,
    flaky: Vec<Flaky>,
    /// Every session that ended, oldest first: later repairs and the
    /// bundles tell of them.
    history: Vec<Attempt>,
}

impl Tally {
    fn add_cost(&mut self, cost: Option<f64>) {
        if let Some(cost) = cost {
            *self.cost.get_or_insert(0.0) += cost;
        }
    }
}

/// The scheduler. See the module documentation.
pub struct Sched<E: Exec, R: Records> {
    cfg: SchedCfg,
    exec: E,
    rec: R,
    tx: Sender<Msg>,
    job: String,
    /// Kept until [`Sched::start`] applies it.
    plan: Option<RunPlan>,
    /// Topological order, upstream first.
    order: Vec<Slug>,
    sdds: BTreeMap<Slug, Sdd>,
    units: BTreeMap<UnitRef, Unit>,
    /// The newest facts: those with the highest `seq`.
    facts: TreeFacts,
    jobs: BTreeMap<JobId, Job>,
    next_job: JobId,
    /// Free session slots.
    free: BTreeSet<usize>,
    stopping: Option<Stop>,
    stopped_at: u64,
    /// The drain deadline passed with jobs still in flight.
    gave_up: bool,
    /// Nothing is left to do or publish.
    ended: bool,
    tally: Tally,
    groups: BTreeMap<u32, String>,
    sessions: BTreeMap<JobId, SessionInFlight>,
    failing: BTreeMap<Slug, Vec<FailingStep>>,
    notes: Vec<String>,
    snapshot: Snapshot,
}

impl<E: Exec, R: Records> Sched<E, R> {
    pub fn new(plan: RunPlan, cfg: SchedCfg, exec: E, rec: R, tx: Sender<Msg>) -> Sched<E, R> {
        let seconds: BTreeMap<&str, u64> = plan
            .sdds
            .iter()
            .filter(|p| p.blocked.is_none())
            .map(|p| (p.slug.as_str(), p.recorded_seconds))
            .collect();
        // the run's SDDs only: one may name an SDD the run leaves out
        let slugs: BTreeSet<&str> = plan.sdds.iter().map(|p| p.slug.as_str()).collect();
        let within = |set: &BTreeSet<Slug>| -> BTreeSet<Slug> {
            set.iter()
                .filter(|s| slugs.contains(s.as_str()))
                .cloned()
                .collect()
        };
        let mut sdds = BTreeMap::new();
        let mut units = BTreeMap::new();
        for (rank, p) in plan.sdds.iter().enumerate() {
            // the longest recorded test among the SDDs a change here re-tests
            let longest = std::iter::once(&p.slug)
                .chain(&p.downstream)
                .filter_map(|s| seconds.get(s.as_str()).copied())
                .max()
                .unwrap_or(0);
            let prio = Prio {
                seconds: longest,
                rank: Reverse(rank as u32),
                slug: Reverse(p.slug.clone()),
            };
            let refs: Vec<UnitRef> = p
                .units
                .iter()
                .map(|u| UnitRef::new(&p.slug, &u.id))
                .collect();
            for r in &refs {
                let prio = (prio.clone(), Reverse(r.unit.clone()));
                units.insert(
                    r.clone(),
                    Unit {
                        prio,
                        ..Unit::default()
                    },
                );
            }
            sdds.insert(
                p.slug.clone(),
                Sdd {
                    upstream: within(&p.upstream),
                    downstream: within(&p.downstream),
                    units: refs,
                    prio,
                    recorded_key: p.recorded_key.clone(),
                    ..Sdd::default()
                },
            );
        }
        let workers = cfg.workers.max(1);
        let snapshot = Snapshot {
            format: super::events::FORMAT,
            job: plan.job.clone(),
            pid: std::process::id(),
            process_groups: Vec::new(),
            started: now_utc(),
            ended: None,
            state: RunState::Running,
            exit: None,
            mode: mode(&cfg).to_string(),
            mainline: String::new(),
            remote: None,
            harness: String::new(),
            roles: Vec::new(),
            workers: workers as u32,
            jobs: 0,
            sdds: BTreeMap::new(),
            sessions: Vec::new(),
            failing: Vec::new(),
            handoff: BTreeMap::new(),
            work: None,
            report: None,
        };
        Sched {
            cfg,
            exec,
            rec,
            tx,
            job: plan.job.clone(),
            order: plan.sdds.iter().map(|p| p.slug.clone()).collect(),
            facts: plan.facts.clone(),
            plan: Some(plan),
            sdds,
            units,
            jobs: BTreeMap::new(),
            next_job: 1,
            free: (0..workers).collect(),
            stopping: None,
            stopped_at: 0,
            gave_up: false,
            ended: false,
            tally: Tally::default(),
            groups: BTreeMap::new(),
            sessions: BTreeMap::new(),
            failing: BTreeMap::new(),
            notes: Vec::new(),
            snapshot,
        }
    }

    /// Applies the plan: a lint-blocked SDD is blocked and builds nothing; a
    /// unit with an open question is blocked; a unit the previous work
    /// branch supplied has landed; a unit that needs code is queued to be
    /// generated; an SDD with nothing queued, nothing supplied and its key
    /// recorded is clean; every other SDD is idle.
    pub fn start(&mut self) {
        let Some(plan) = self.plan.take() else {
            return;
        };
        let carried: BTreeSet<&UnitRef> = plan.carried.iter().collect();
        let by_hand: BTreeSet<&UnitRef> = plan.hand_fixed.iter().collect();
        for p in &plan.sdds {
            if let Some(cause) = &p.blocked {
                self.block_sdd(&p.slug, cause.clone());
            }
            for u in &p.units {
                let r = UnitRef::new(&p.slug, &u.id);
                if let Some(cause) = &u.blocked {
                    self.block_unit(&r, cause.clone(), BlockKind::Question);
                } else if carried.contains(&r) {
                    self.carry(&r, by_hand.contains(&r));
                } else if p.blocked.is_none() && u.needs_code.is_some() {
                    self.queue(&r);
                }
            }
            if p.blocked.is_none() && self.needs_nothing(&p.slug) {
                self.sdd_mut(&p.slug).st = SddSt::Clean;
            }
        }
        self.reconcile();
    }

    /// Handles one message.
    pub fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Signal(_) => self.stop(Stop::Interrupted),
            // a wake-up: the drain deadline is looked at in `pump`
            Msg::Tick => {}
            Msg::Group {
                pgid, label, alive, ..
            } => {
                if alive {
                    self.groups.insert(pgid, label);
                } else {
                    self.groups.remove(&pgid);
                }
            }
            Msg::Step {
                sdd, pass, step, ..
            } => self.on_step(&sdd, pass, step),
            Msg::SessionDone { job, out, .. } => self.on_session(job, out),
            Msg::TestDone { job, out, .. } => self.on_test(job, out),
            Msg::Published { job, out, .. } => self.on_published(job, out),
            Msg::Checked {
                sdd,
                subject,
                check,
            } => {
                let sessions = &mut self.tally.sessions;
                sessions.checks += 1;
                sessions.checks_refused += u32::from(check.refused);
                sessions.checks_capped += u32::from(check.capped);
                self.emit(Event::Check {
                    sdd,
                    subject,
                    label: check.label,
                    command: check.command,
                    exit: check.exit,
                    millis: check.millis,
                    refused: check.refused,
                    capped: check.capped,
                });
            }
            Msg::Noted { sdd, subject, text } => self.emit(Event::Noted { sdd, subject, text }),
        }
    }

    /// Dispatches what is due, ends the run when nothing is left, and writes
    /// the snapshot when it changed. A stopping run dispatches nothing.
    pub fn pump(&mut self) {
        if self.stopping.is_some() {
            if self.exec.now_ms().saturating_sub(self.stopped_at) >= DRAIN_MS {
                self.gave_up = true;
            }
        } else {
            self.pump_sdds();
            self.pump_sessions();
            // a session backing off is work still to do: the loop ticks on
            if self.jobs.is_empty() && !self.backing_off() {
                self.end();
            }
        }
        self.sync_snapshot();
    }

    /// Whether the run is over: everything settled and published, or a stop
    /// whose jobs have all answered or whose 30 s have passed.
    pub fn done(&self) -> bool {
        match self.stopping {
            Some(_) => self.jobs.is_empty() || self.gave_up,
            None => self.ended && self.jobs.is_empty(),
        }
    }

    /// The run's end: its state, exit status, report and live process groups.
    pub fn finish(mut self) -> RunEnd {
        self.sync_snapshot();
        let (state, error) = match &self.stopping {
            Some(Stop::Interrupted) => (RunState::Interrupted, None),
            Some(Stop::Failed(message)) => (RunState::Failed, Some(message.clone())),
            None if self.complete() => (RunState::Complete, None),
            None => (RunState::Blocked, None),
        };
        let report = self.report(state);
        RunEnd {
            state,
            exit: state.exit_status().unwrap_or(exit::ERROR),
            report,
            error,
            groups: self.snapshot.process_groups.clone(),
        }
    }

    // ---- predicates -------------------------------------------------------

    fn sdd(&self, slug: &str) -> &Sdd {
        &self.sdds[slug]
    }

    fn sdd_mut(&mut self, slug: &str) -> &mut Sdd {
        self.sdds
            .get_mut(slug)
            .expect("every SDD of the run is in the plan")
    }

    /// The SDD's test key in the newest facts.
    fn key(&self, slug: &str) -> &str {
        self.facts.sdds.get(slug).map_or("", |f| f.key.as_str())
    }

    fn upstream_in_order(&self, slug: &str) -> Vec<Slug> {
        let upstream = &self.sdd(slug).upstream;
        self.order
            .iter()
            .filter(|s| upstream.contains(*s))
            .cloned()
            .collect()
    }

    /// The SDD and its upstream SDDs, upstream first: a repair's scope.
    fn scope(&self, slug: &str) -> Vec<Slug> {
        let mut scope = self.upstream_in_order(slug);
        scope.push(slug.to_string());
        scope
    }

    fn unit_pending(&self, u: &UnitRef) -> bool {
        self.units
            .get(u)
            .is_some_and(|u| matches!(u.st, UnitSt::Queued | UnitSt::Running))
    }

    /// A unit of the SDD or of an upstream SDD is queued or in a session.
    fn pending(&self, slug: &str) -> bool {
        let sdd = self.sdd(slug);
        std::iter::once(slug)
            .chain(sdd.upstream.iter().map(String::as_str))
            .filter_map(|s| self.sdds.get(s))
            .any(|s| s.units.iter().any(|u| self.unit_pending(u)))
    }

    /// The SDD's current key has a pass, made in this run or recorded.
    fn passed_now(&self, slug: &str) -> bool {
        let key = self.key(slug);
        let sdd = self.sdd(slug);
        sdd.pass.as_ref().is_some_and(|p| p.key == key) || sdd.recorded_key.as_deref() == Some(key)
    }

    fn is_blocked(&self, slug: &str) -> bool {
        matches!(self.sdd(slug).st, SddSt::Blocked(_))
    }

    fn upstream_blocked(&self, slug: &str) -> bool {
        self.sdd(slug).upstream.iter().any(|u| self.is_blocked(u))
    }

    fn upstream_passed(&self, slug: &str) -> bool {
        self.sdd(slug).upstream.iter().all(|u| self.passed_now(u))
    }

    /// Every upstream SDD is published at its current key, or needed nothing.
    fn upstream_published(&self, slug: &str) -> bool {
        self.sdd(slug)
            .upstream
            .iter()
            .all(|u| match &self.sdd(u).st {
                SddSt::Published { key } => key == self.key(u),
                SddSt::Clean => true,
                _ => false,
            })
    }

    /// Needs testing, and nothing it reads is still being written.
    fn due(&self, slug: &str) -> bool {
        matches!(self.sdd(slug).st, SddSt::Idle)
            && !self.passed_now(slug)
            && !self.pending(slug)
            && !self.upstream_blocked(slug)
    }

    /// A unit of the SDD that has no code because its session failed or
    /// named a cause in the machine or elsewhere: testing the SDD without it
    /// would only blame its neighbours. A unit parked on a question does not
    /// count: its SDD is tested and may publish without it.
    fn without_code(&self, slug: &str) -> Option<String> {
        let needs = self.facts.sdds.get(slug).map(|f| &f.needs_code);
        self.sdd(slug)
            .units
            .iter()
            .find_map(|u| match &self.units[u].st {
                UnitSt::Blocked(b)
                    if b.kind == BlockKind::NoCode
                        && needs.is_some_and(|n| n.contains(&u.unit)) =>
                {
                    Some(format!("{} has no code: {}", u.unit, b.cause))
                }
                _ => None,
            })
    }

    fn pending_question(&self, u: &UnitRef) -> bool {
        self.units
            .get(u)
            .is_some_and(|u| !u.questions.is_empty() && u.asked.is_empty())
    }

    fn has_pending_questions(&self, slug: &str) -> bool {
        self.sdd(slug)
            .units
            .iter()
            .any(|u| self.pending_question(u))
    }

    /// Landed units, a pass or questions that mainline does not have yet.
    fn has_unpublished(&self, slug: &str) -> bool {
        let sdd = self.sdd(slug);
        !sdd.fresh.is_empty() || sdd.pass_unpublished || self.has_pending_questions(slug)
    }

    fn publishable(&self, slug: &str) -> bool {
        matches!(self.sdd(slug).st, SddSt::Idle)
            && self.passed_now(slug)
            && !self.pending(slug)
            && self.has_unpublished(slug)
            && self.upstream_published(slug)
    }

    /// Idle with a pass at its key and nothing to publish: it is settled.
    fn idle_with_nothing_to_do(&self, slug: &str) -> bool {
        matches!(self.sdd(slug).st, SddSt::Idle)
            && self.passed_now(slug)
            && !self.pending(slug)
            && !self.has_unpublished(slug)
    }

    fn settled(&self, slug: &str) -> bool {
        matches!(
            self.sdd(slug).st,
            SddSt::Published { .. } | SddSt::Clean | SddSt::Blocked(_)
        )
    }

    /// Settled with questions to append to decisions.md.
    fn questions_due(&self, slug: &str) -> bool {
        self.settled(slug) && !self.sdd(slug).questions_failed && self.has_pending_questions(slug)
    }

    fn needs_nothing(&self, slug: &str) -> bool {
        let sdd = self.sdd(slug);
        sdd.fresh.is_empty()
            && !sdd.units.iter().any(|u| self.unit_pending(u))
            && sdd.recorded_key.as_deref() == Some(self.key(slug))
    }

    fn publishing(&self) -> bool {
        self.jobs
            .values()
            .any(|j| matches!(j.work, Work::Publish { .. }))
    }

    /// A session is queued after a transient error and waits out its
    /// back-off.
    fn backing_off(&self) -> bool {
        let now = self.exec.now_ms();
        self.units
            .values()
            .any(|u| matches!(u.st, UnitSt::Queued) && u.not_before > now)
            || self.sdds.values().any(|s| {
                matches!(&s.st, SddSt::Repairing(c) if c.job.is_none()) && s.repair_not_before > now
            })
    }

    /// No unit and no SDD is blocked.
    fn complete(&self) -> bool {
        !self
            .units
            .values()
            .any(|u| matches!(u.st, UnitSt::Blocked(_)))
            && self
                .order
                .iter()
                .all(|s| matches!(self.sdd(s).st, SddSt::Published { .. } | SddSt::Clean))
    }

    // ---- dispatch ---------------------------------------------------------

    fn add_job(&mut self, work: Work, cancel: Option<Cancel>) -> JobId {
        let job = self.next_job;
        self.next_job += 1;
        let since = self.exec.now_ms();
        self.jobs.insert(
            job,
            Job {
                work,
                cancel,
                since,
            },
        );
        job
    }

    /// In topological order: a set-aside failure whose upstream SDDs passed
    /// (or whose key moved) is taken up, a due SDD is tested (or blocked,
    /// when a unit of it has no code because its session failed), and an
    /// idle one with nothing left settles; then the first publishable SDD is
    /// published, one publish at a time.
    fn pump_sdds(&mut self) {
        for slug in self.order.clone() {
            self.revisit_set_aside(&slug);
            if self.due(&slug) {
                match self.without_code(&slug) {
                    Some(cause) => self.block_sdd(&slug, cause),
                    None => self.dispatch_test(&slug),
                }
            } else if self.idle_with_nothing_to_do(&slug) {
                self.settle(&slug);
            }
        }
        if !self.publishing()
            && let Some(slug) = self.order.iter().find(|s| self.publishable(s)).cloned()
        {
            self.dispatch_publish(&slug, true);
        }
    }

    fn dispatch_test(&mut self, slug: &str) {
        let mut facts = self.facts.sdds.get(slug).cloned().unwrap_or_default();
        // a blocked unit has no code to check, so its rows would only fail
        facts.dirty.retain(|unit| {
            let r = UnitRef::new(slug, unit);
            !self
                .units
                .get(&r)
                .is_some_and(|u| matches!(u.st, UnitSt::Blocked(_)))
        });
        let sdd = self.sdd_mut(slug);
        sdd.started += 1;
        let pass = sdd.started;
        let input = TestInput {
            sdd: slug.to_string(),
            pass,
            commit: self.facts.head.clone(),
            key: facts.key,
            dirty: facts.dirty,
            prio: self.sdd(slug).prio.clone(),
        };
        let cancel = Cancel::new();
        let job = self.add_job(
            Work::Test {
                sdd: slug.to_string(),
                pass,
            },
            Some(cancel.clone()),
        );
        self.sdd_mut(slug).st = SddSt::Testing { job };
        self.failing.remove(slug);
        self.tally.test.begin(self.exec.now_ms());
        self.emit(Event::TestStarted {
            sdd: slug.to_string(),
            pass,
        });
        self.exec.spawn_test(job, input, cancel, self.tx.clone());
    }

    /// While a slot is free, the queued session with the highest priority
    /// runs: repairs before generate sessions, then by priority.
    fn pump_sessions(&mut self) {
        let now = self.exec.now_ms();
        while let Some(&slot) = self.free.first() {
            let repair = self
                .sdds
                .iter()
                .filter_map(|(slug, s)| match &s.st {
                    SddSt::Repairing(c) if c.job.is_none() && s.repair_not_before <= now => {
                        Some((&s.prio, slug))
                    }
                    _ => None,
                })
                .max_by(|a, b| a.0.cmp(b.0))
                .map(|(_, slug)| Subject::Sdd(slug.clone()));
            let generate = || {
                self.units
                    .iter()
                    .filter_map(|(r, u)| match &u.st {
                        UnitSt::Queued if u.not_before <= now => Some((&u.prio, r)),
                        _ => None,
                    })
                    .max_by(|a, b| a.0.cmp(b.0))
                    .map(|(_, r)| Subject::Unit(r.clone()))
            };
            let Some(subject) = repair.or_else(generate) else {
                break;
            };
            self.dispatch_session(&subject, slot);
        }
    }

    fn dispatch_session(&mut self, subject: &Subject, slot: usize) {
        let (role, n, previous, repair) = match subject {
            Subject::Unit(r) => {
                let Some(unit) = self.units.get_mut(r) else {
                    return;
                };
                if !matches!(unit.st, UnitSt::Queued) {
                    return;
                }
                unit.st = UnitSt::Running;
                unit.n += 1;
                (Role::Generate, unit.n, unit.previous.clone(), None)
            }
            Subject::Sdd(slug) => {
                let repair = self.repair_input(slug);
                let sdd = self.sdd_mut(slug);
                let SddSt::Repairing(c) = &sdd.st else {
                    return;
                };
                if c.job.is_some() {
                    return;
                }
                sdd.repair_n += 1;
                (
                    Role::Repair,
                    sdd.repair_n,
                    sdd.repair_previous.clone(),
                    Some(repair),
                )
            }
        };
        self.free.remove(&slot);
        let cancel = Cancel::new();
        let input = SessionInput {
            subject: subject.clone(),
            role,
            n,
            slot,
            base: self.facts.head.clone(),
            repair,
            previous,
            unlanded: self
                .facts
                .sdds
                .iter()
                .flat_map(|(slug, f)| f.needs_code.iter().map(move |u| UnitRef::new(slug, u)))
                .collect(),
            prio: self.sdd(subject.sdd()).prio.clone(),
        };
        let job = self.add_job(
            Work::Session {
                subject: subject.clone(),
                role,
                n,
                slot,
            },
            Some(cancel.clone()),
        );
        if let Subject::Sdd(slug) = subject
            && let SddSt::Repairing(c) = &mut self.sdd_mut(slug).st
        {
            c.job = Some(job);
        }
        let now = self.exec.now_ms();
        self.tally.sessions.total += 1;
        match role {
            Role::Generate => {
                self.tally.sessions.generate += 1;
                self.tally.generate.begin(now);
            }
            Role::Repair => self.tally.sessions.repair += 1,
        }
        if self.tally.first.len() < HARNESS_SESSIONS {
            self.tally.first.push((job, None));
        }
        self.sessions.insert(
            job,
            SessionInFlight {
                sdd: subject.sdd().to_string(),
                unit: subject.unit_id().to_string(),
                role,
                attempt: n,
                since: now_utc(),
            },
        );
        self.emit(Event::Dispatched {
            sdd: subject.sdd().to_string(),
            unit: subject.unit_id().to_string(),
            role,
            attempt: n,
        });
        self.exec.spawn_session(job, input, cancel, self.tx.clone());
    }

    /// What an SDD's repair session is given: its failing steps, the leads,
    /// its place in the budget, and the earlier sessions of its scope.
    fn repair_input(&mut self, slug: &str) -> RepairInput {
        let scope = self.scope(slug);
        let earlier = self
            .tally
            .history
            .iter()
            .filter(|a| in_scope(&scope, &a.subject))
            .cloned()
            .collect();
        let sdd = self.sdd(slug);
        let (steps, leads) = match &sdd.failing {
            Some(f) => (
                f.result
                    .steps
                    .iter()
                    .filter(|s| !s.passed)
                    .cloned()
                    .collect(),
                f.leads.clone(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        RepairInput {
            steps,
            leads,
            cycle: sdd.repairs,
            cycles: self.cfg.repair_cycles,
            earlier,
            hint: None,
        }
    }

    fn dispatch_publish(&mut self, slug: &str, code: bool) {
        let key = self.key(slug).to_string();
        let sdd = self.sdd(slug);
        let pass = sdd.pass.as_ref().filter(|p| code && p.key == key);
        let commit = pass.map_or_else(|| self.facts.head.clone(), |p| p.commit.clone());
        let pass = pass.map(|p| (p.key.clone(), p.seconds));
        let pick = |want: fn(&Fresh) -> bool| -> Vec<String> {
            if code {
                sdd.fresh
                    .iter()
                    .filter(|(_, f)| want(f))
                    .map(|(u, _)| u.clone())
                    .collect()
            } else {
                Vec::new()
            }
        };
        let generated = pick(|f| f.generated);
        let repaired = pick(|f| f.repaired);
        let hand_fixed = pick(|f| f.hand_fixed);
        let questions: Vec<UnitRef> = sdd
            .units
            .iter()
            .filter(|u| self.pending_question(u))
            .cloned()
            .collect();
        let input = PublishInput {
            sdd: slug.to_string(),
            commit,
            pass,
            code,
            generated: generated.clone(),
            repaired: repaired.clone(),
            hand_fixed: hand_fixed.clone(),
            questions: questions
                .iter()
                .flat_map(|u| {
                    self.units[u]
                        .questions
                        .iter()
                        .map(|q| (u.unit.clone(), q.clone()))
                })
                .collect(),
        };
        let job = self.add_job(
            Work::Publish {
                sdd: slug.to_string(),
                key,
                code,
                generated,
                repaired,
                hand_fixed,
                questions,
            },
            None,
        );
        if code {
            self.sdd_mut(slug).st = SddSt::Publishing;
        }
        self.exec.spawn_publish(job, input, self.tx.clone());
    }

    /// With nothing in flight and nothing dispatched: every SDD that is not
    /// published, clean or blocked is blocked, naming what holds it; then the
    /// questions of settled SDDs are published, one SDD at a time; then the
    /// run is over.
    fn end(&mut self) {
        for slug in self.order.clone() {
            if !self.settled(&slug) {
                let cause = self.why_unfinished(&slug);
                self.block_sdd(&slug, cause);
            }
        }
        match self.order.iter().find(|s| self.questions_due(s)).cloned() {
            Some(slug) => self.dispatch_publish(&slug, false),
            None => self.ended = true,
        }
    }

    fn why_unfinished(&mut self, slug: &str) -> String {
        if let Some(up) = self
            .upstream_in_order(slug)
            .into_iter()
            .find(|u| self.is_blocked(u))
        {
            return format!("upstream {up} is blocked");
        }
        let blocked: Vec<(UnitRef, String)> = self
            .sdd(slug)
            .units
            .iter()
            .filter_map(|u| match &self.units[u].st {
                UnitSt::Blocked(b) => Some((u.clone(), b.cause.clone())),
                _ => None,
            })
            .collect();
        if blocked.is_empty() {
            return "it waits for work that cannot run".to_string();
        }
        let asking: Vec<UnitRef> = blocked
            .iter()
            .filter(|(u, _)| !self.units[u].questions.is_empty())
            .map(|(u, _)| u.clone())
            .collect();
        if !asking.is_empty() {
            self.sdd_mut(slug).asks = asking;
        }
        blocked
            .iter()
            .map(|(u, cause)| format!("{} {cause}", u.unit))
            .collect::<Vec<_>>()
            .join("; ")
    }

    // ---- transitions ------------------------------------------------------

    fn queue(&mut self, u: &UnitRef) {
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Queued;
        }
    }

    /// Queues the SDD's repair session again (a retry, a back-off, or a
    /// session cut off by a stop).
    fn queue_repair(&mut self, slug: &str) {
        if let SddSt::Repairing(c) = &mut self.sdd_mut(slug).st {
            c.job = None;
        }
    }

    /// A unit the previous work branch supplied: landed, changed in this
    /// run's sense, and unpublished.
    fn carry(&mut self, u: &UnitRef, by_hand: bool) {
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Landed;
            unit.changed = true;
            unit.hand_fixed = by_hand;
        }
        let fresh = self
            .sdd_mut(&u.sdd)
            .fresh
            .entry(u.unit.clone())
            .or_default();
        if by_hand {
            fresh.hand_fixed = true;
        } else {
            fresh.generated = true;
        }
    }

    fn block_unit(&mut self, u: &UnitRef, cause: String, kind: BlockKind) {
        let Some(unit) = self.units.get_mut(u) else {
            return;
        };
        unit.st = UnitSt::Blocked(Block {
            cause: cause.clone(),
            kind,
        });
        self.emit(Event::Blocked {
            sdd: u.sdd.clone(),
            unit: Some(u.unit.clone()),
            cause,
        });
    }

    /// Blocks an SDD for the rest of the run; a pass or repair session of it
    /// in flight is cancelled, since nothing will act on it. An SDD with a
    /// failing pass gets its handoff bundle.
    fn block_sdd(&mut self, slug: &str, cause: String) {
        let job = match &self.sdd(slug).st {
            SddSt::Blocked(_) => return,
            SddSt::Testing { job } => Some(*job),
            SddSt::Repairing(c) => c.job,
            _ => None,
        };
        if let Some(cancel) = job
            .and_then(|j| self.jobs.get(&j))
            .and_then(|j| j.cancel.as_ref())
        {
            cancel.cancel();
        }
        self.sdd_mut(slug).st = SddSt::Blocked(cause.clone());
        self.emit(Event::Blocked {
            sdd: slug.to_string(),
            unit: None,
            cause: cause.clone(),
        });
        self.write_bundle(slug, &cause);
    }

    /// A unit's questions: the unit is parked until they are answered.
    fn raise(&mut self, u: &UnitRef, questions: Vec<String>) {
        let text = questions.join(" · ");
        if let Some(unit) = self.units.get_mut(u) {
            unit.questions = questions;
        }
        self.block_unit(u, format!("asks: {text}"), BlockKind::Question);
    }

    /// Idle with nothing left: published when it was published in this run,
    /// else clean.
    fn settle(&mut self, slug: &str) {
        let key = self.key(slug).to_string();
        let sdd = self.sdd_mut(slug);
        sdd.st = match sdd.published {
            Some(_) => SddSt::Published { key },
            None => SddSt::Clean,
        };
    }

    /// Keeps facts newer than those held, then reconciles.
    fn take_facts(&mut self, facts: TreeFacts) {
        if facts.seq <= self.facts.seq {
            return;
        }
        self.facts = facts;
        if self.stopping.is_none() {
            self.reconcile();
        }
    }

    /// Brings the states in line with the newest facts: a unit that needs
    /// code and is not queued, in a session or blocked is queued to be
    /// generated (outside blocked SDDs); a published SDD whose key moved, and
    /// a clean one whose key differs from the recorded one or that has a unit
    /// queued, goes back to idle.
    fn reconcile(&mut self) {
        let needs: Vec<UnitRef> = self
            .facts
            .sdds
            .iter()
            .filter(|(slug, _)| self.sdds.contains_key(*slug) && !self.is_blocked(slug))
            .flat_map(|(slug, f)| f.needs_code.iter().map(move |u| UnitRef::new(slug, u)))
            .filter(|u| {
                self.units.get(u).is_some_and(|u| {
                    !matches!(u.st, UnitSt::Queued | UnitSt::Running | UnitSt::Blocked(_))
                })
            })
            .collect();
        for u in needs {
            self.queue(&u);
        }
        for slug in self.order.clone() {
            let reopen = match &self.sdd(&slug).st {
                SddSt::Published { key } => key != self.key(&slug),
                SddSt::Clean => !self.needs_nothing(&slug),
                _ => false,
            };
            if reopen {
                self.sdd_mut(&slug).st = SddSt::Idle;
            }
        }
    }

    /// A landing changed the code an SDD tests: a running pass of it is
    /// cancelled, since its result could not be acted on, and a published
    /// or clean one goes back to idle, to be tested and published again.
    fn reopen(&mut self, slug: &str) {
        let Some(sdd) = self.sdds.get_mut(slug) else {
            return;
        };
        match &sdd.st {
            SddSt::Testing { job } => {
                if let Some(cancel) = self.jobs.get(job).and_then(|j| j.cancel.as_ref()) {
                    cancel.cancel();
                }
            }
            SddSt::Published { .. } | SddSt::Clean | SddSt::SetAside(_) => sdd.st = SddSt::Idle,
            _ => {}
        }
    }

    fn revisit_set_aside(&mut self, slug: &str) {
        let ready = match &self.sdd(slug).st {
            SddSt::SetAside(r) => r.key != self.key(slug) || self.upstream_passed(slug),
            _ => false,
        };
        if ready
            && let SddSt::SetAside(r) = std::mem::replace(&mut self.sdd_mut(slug).st, SddSt::Idle)
        {
            self.consider_failure(slug, *r);
        }
    }

    /// A failing pass is acted on when it is still current and every upstream
    /// SDD has passed at its key; it is set aside while one has not, and
    /// dropped (the SDD is idle, to be tested again) when its key moved.
    fn consider_failure(&mut self, slug: &str, r: TestResult) {
        if self.stopping.is_some() || r.key != self.key(slug) {
            self.sdd_mut(slug).st = SddSt::Idle;
        } else if self.upstream_passed(slug) {
            self.act(slug, r);
        } else {
            self.sdd_mut(slug).st = SddSt::SetAside(Box::new(r));
        }
    }

    /// Acts on a failing pass: places its failing steps on units within the
    /// SDD and its upstream SDDs, as leads, and counts every failure; then
    /// blocks the SDD when its repair budget is spent, hands it off in a
    /// handoff run, and otherwise queues its one repair session, which reads
    /// the whole failure. Attribution never starts work itself.
    fn act(&mut self, slug: &str, r: TestResult) {
        let scope = self.scope(slug);
        let changed: BTreeSet<UnitRef> = self
            .units
            .iter()
            .filter(|(_, u)| u.changed)
            .map(|(r, _)| r.clone())
            .collect();
        let placed = self.exec.attribute(slug, &scope, &r, &changed);
        let mut leads = Vec::new();
        for i in failing_steps(&r) {
            let step = r.steps[i].clone();
            let placement = placed.placed.iter().find(|p| p.step == i);
            let units = placement.map(|p| p.units.clone()).unwrap_or_default();
            let across = placement.is_some_and(|p| p.across);
            self.attributed(slug, &step, &units, across);
            leads.push((step.name.clone(), units));
        }
        let failures = failure_list(&r);
        let passes = self.sdd(slug).passes;
        let sdd = self.sdd_mut(slug);
        sdd.failing = Some(Failing {
            result: r.clone(),
            leads,
        });
        sdd.bundled = false;
        if passes > self.cfg.repair_cycles {
            let cause = format!("repair budget spent after {passes} test passes: {failures}");
            self.block_sdd(slug, cause);
        } else if self.cfg.handoff {
            self.block_sdd(slug, format!("handed off: {failures}"));
        } else {
            let sdd = self.sdd_mut(slug);
            sdd.repairs += 1;
            sdd.repair_retried = false;
            sdd.given.push(Given {
                checks: r.steps.iter().filter(|s| !s.passed).map(check).collect(),
            });
            sdd.st = SddSt::Repairing(Cycle { job: None, last: r });
        }
    }

    /// Starts stopping: every session and test job is cancelled and nothing
    /// more is dispatched; a publish in flight runs to its end.
    fn stop(&mut self, why: Stop) {
        if self.stopping.is_some() {
            return;
        }
        self.stopping = Some(why);
        self.stopped_at = self.exec.now_ms();
        for job in self.jobs.values() {
            if let Some(cancel) = &job.cancel {
                cancel.cancel();
            }
        }
    }

    // ---- messages ---------------------------------------------------------

    fn on_step(&mut self, slug: &str, pass: u32, step: StepRecord) {
        let log = step.log.display().to_string();
        if !step.passed {
            self.failing
                .entry(slug.to_string())
                .or_default()
                .push(FailingStep {
                    sdd: slug.to_string(),
                    step: step.name.clone(),
                    command: step.command.clone(),
                    log: log.clone(),
                });
        }
        self.emit(Event::Step {
            sdd: slug.to_string(),
            pass,
            step: kind_word(step.kind).to_string(),
            command: step.command,
            exit: step.exit,
            millis: step.millis,
            log: (!log.is_empty()).then_some(log),
            flaky: step.flaky,
        });
    }

    fn on_session(&mut self, job: JobId, out: Result<SessionResult, ExecError>) {
        let Some(Job {
            work:
                Work::Session {
                    subject,
                    role,
                    n,
                    slot,
                },
            since,
            ..
        }) = self.jobs.remove(&job)
        else {
            return;
        };
        let now = self.exec.now_ms();
        self.free.insert(slot);
        self.sessions.remove(&job);
        if role == Role::Generate {
            self.tally.generate.end(now);
        }
        let res = match out {
            Ok(res) => res,
            Err(err) => {
                self.requeue(&subject);
                if err.interrupted || self.stopping.is_some() {
                    self.stop(Stop::Interrupted);
                } else {
                    self.stop(Stop::Failed(format!(
                        "error: the {} session of {subject} failed: {err} → fix the cause, then vitrify run again",
                        role.as_str()
                    )));
                }
                return;
            }
        };
        self.tally.add_cost(res.cost_usd);
        self.tally.sessions.outside += res.commands.len() as u32;
        self.session_ended(&subject, role, n, &res);
        let transient = res.error.filter(|e| e.is_transient());
        // a transient error is the provider's, not the harness's
        let quick = matches!(res.end, SessionEnd::NoReport { .. })
            && transient.is_none()
            && now.saturating_sub(since) < HARNESS_MS;
        let tail = match &res.end {
            SessionEnd::NoReport { cause } => {
                last_line(&res.stderr_tail).unwrap_or(cause).to_string()
            }
            _ => String::new(),
        };
        let previous =
            (!matches!(res.end, SessionEnd::Done)).then(|| super::session::cause_of(&res));
        match &subject {
            Subject::Unit(u) => {
                if let Some(unit) = self.units.get_mut(u) {
                    unit.previous = previous;
                }
                self.unit_ended(u, role, n, res);
            }
            Subject::Sdd(slug) => {
                self.sdd_mut(slug).repair_previous = previous;
                self.repair_ended(slug, n, res);
            }
        }
        self.check_harness(job, quick, tail);
    }

    /// Puts a session's subject back in its queue.
    fn requeue(&mut self, subject: &Subject) {
        match subject {
            Subject::Unit(u) => self.queue(u),
            Subject::Sdd(slug) => self.queue_repair(slug),
        }
    }

    /// The `session-ended` event, the report's counts of what sessions
    /// reported, and the session's line in the run's history.
    fn session_ended(&mut self, subject: &Subject, role: Role, n: u32, res: &SessionResult) {
        let report = res.report.clone().unwrap_or_default();
        let (questions, environment, elsewhere) = match &res.end {
            SessionEnd::Questions { questions } => (
                questions
                    .iter()
                    .map(|(u, q)| {
                        if subject.unit() == Some(u) {
                            q.clone()
                        } else {
                            format!("{u}: {q}")
                        }
                    })
                    .collect(),
                None,
                None,
            ),
            SessionEnd::Environment { cause } => (Vec::new(), Some(cause.clone()), None),
            SessionEnd::Elsewhere { cause } => (Vec::new(), None, Some(cause.clone())),
            _ => (Vec::new(), None, None),
        };
        let reported = &mut self.tally.reported;
        reported.problems += report.problems.len() as u32;
        reported.decisions += report.decisions.len() as u32;
        reported.questions += questions.len() as u32;
        let who = match subject {
            Subject::Unit(u) => format!("{} {}", u.sdd, u.unit),
            Subject::Sdd(s) => format!("{s} repair"),
        };
        for problem in &report.problems {
            let note = format!("{who} problem: {problem}");
            if !self.tally.problems.contains(&note) {
                self.tally.problems.push(note);
            }
        }
        let landed = res.landed.as_ref();
        self.tally.history.push(Attempt {
            subject: subject.to_string(),
            role: role.as_str().to_string(),
            n,
            outcome: res.end.word().to_string(),
            cause: (!matches!(res.end, SessionEnd::Done)).then(|| super::session::cause_of(res)),
            notes: report.notes.clone(),
            decisions: report.decisions.clone(),
            problems: report.problems.clone(),
            closing: report.closing.clone(),
            landed: landed.map(|l| l.files.clone()).unwrap_or_default(),
            dropped: landed.map(|l| l.dropped.clone()).unwrap_or_default(),
            landing: landed.filter(|l| l.changed).map(|l| l.head.clone()),
            kept: res.kept.clone(),
            diff: String::new(),
        });
        self.emit(Event::SessionEnded {
            sdd: subject.sdd().to_string(),
            unit: subject.unit_id().to_string(),
            role,
            attempt: n,
            outcome: res.end.word().to_string(),
            questions,
            environment,
            elsewhere,
            decisions: report.decisions,
            problems: report.problems,
            notes: report.notes,
            closing: report.closing,
            cost_usd: res.cost_usd,
            millis: res.millis,
            checks: res.checks.clone(),
            commands: res.commands.clone(),
            refused: res.refused.clone(),
            kept: res.kept.clone(),
        });
    }

    /// How a generate session of a unit ended.
    fn unit_ended(&mut self, u: &UnitRef, role: Role, n: u32, res: SessionResult) {
        let transient = res.error.filter(|e| e.is_transient());
        match res.end.clone() {
            SessionEnd::Done => self.landed(u, role, n, res),
            _ if self.stopping.is_some() => self.queue(u),
            SessionEnd::Questions { questions } => {
                // a unit's own report parks the unit on every question
                let questions = questions.into_iter().map(|(_, q)| q).collect();
                self.raise(u, questions);
            }
            SessionEnd::Environment { cause } => self.block_unit(u, cause, BlockKind::NoCode),
            SessionEnd::Elsewhere { cause } => self.block_unit(
                u,
                format!("the fix lies outside what its session may change: {cause}"),
                BlockKind::NoCode,
            ),
            SessionEnd::NoReport { cause } if transient.is_some() => {
                let wait = self.back_off_unit(u);
                self.session_failed(
                    &Subject::Unit(u.clone()),
                    role,
                    n,
                    &cause,
                    &res,
                    true,
                    Some(wait),
                );
                self.queue(u);
            }
            SessionEnd::NoReport { cause } => {
                let retry = self.units.get(u).is_some_and(|u| !u.retried);
                if let Some(unit) = self.units.get_mut(u) {
                    unit.backoff = 0;
                }
                self.session_failed(
                    &Subject::Unit(u.clone()),
                    role,
                    n,
                    &cause,
                    &res,
                    retry,
                    None,
                );
                if retry {
                    self.queue(u);
                    if let Some(unit) = self.units.get_mut(u) {
                        unit.retried = true;
                    }
                } else {
                    let log = res.log.display().to_string();
                    self.block_unit(
                        u,
                        format!("session failed twice: {cause} · log {log}"),
                        BlockKind::NoCode,
                    );
                }
            }
            SessionEnd::Cancelled => self.queue(u),
        }
    }

    /// How an SDD's repair session ended: a landing tests the SDD again (one
    /// cycle); questions park the units they name and block the SDD on them;
    /// an environment cause, or a fix outside what a repair may change,
    /// blocks the SDD; no report is retried once, then blocks it.
    fn repair_ended(&mut self, slug: &str, n: u32, res: SessionResult) {
        let transient = res.error.filter(|e| e.is_transient());
        let subject = Subject::Sdd(slug.to_string());
        match res.end.clone() {
            SessionEnd::Done => self.repair_landed(slug, n, res),
            _ if self.stopping.is_some() => self.queue_repair(slug),
            SessionEnd::Questions { questions } => {
                let mut by_unit: BTreeMap<UnitRef, Vec<String>> = BTreeMap::new();
                for (u, q) in &questions {
                    by_unit.entry(u.clone()).or_default().push(q.clone());
                }
                for (u, qs) in &by_unit {
                    self.raise(u, qs.clone());
                }
                let named: Vec<String> = by_unit.keys().map(|u| label(u, slug)).collect();
                let text: Vec<String> = questions.iter().map(|(_, q)| q.clone()).collect();
                self.sdd_mut(slug).asks = by_unit.into_keys().collect();
                self.block_sdd(
                    slug,
                    format!("{} asks: {}", named.join(", "), text.join(" · ")),
                );
            }
            SessionEnd::Environment { cause } => self.block_sdd(slug, cause),
            SessionEnd::Elsewhere { cause } => self.block_sdd(
                slug,
                format!("the fix lies outside what a repair may change: {cause}"),
            ),
            SessionEnd::NoReport { cause } if transient.is_some() => {
                let now = self.exec.now_ms();
                let sdd = self.sdd_mut(slug);
                let wait = backoff(sdd.repair_backoff);
                sdd.repair_backoff += 1;
                sdd.repair_not_before = now + wait;
                self.session_failed(&subject, Role::Repair, n, &cause, &res, true, Some(wait));
                self.queue_repair(slug);
            }
            SessionEnd::NoReport { cause } => {
                let retry = !self.sdd(slug).repair_retried;
                self.sdd_mut(slug).repair_backoff = 0;
                self.session_failed(&subject, Role::Repair, n, &cause, &res, retry, None);
                if retry {
                    self.sdd_mut(slug).repair_retried = true;
                    self.queue_repair(slug);
                } else {
                    let log = res.log.display().to_string();
                    self.block_sdd(
                        slug,
                        format!("repair session failed twice: {cause} · log {log}"),
                    );
                }
            }
            SessionEnd::Cancelled => self.queue_repair(slug),
        }
    }

    /// The `session-failed` event.
    #[allow(clippy::too_many_arguments)]
    fn session_failed(
        &mut self,
        subject: &Subject,
        role: Role,
        n: u32,
        cause: &str,
        res: &SessionResult,
        retry: bool,
        wait: Option<u64>,
    ) {
        let cause = match (wait, res.error) {
            (Some(_), Some(kind)) => format!("{}: {cause}", kind.as_str()),
            _ => cause.to_string(),
        };
        self.emit(Event::SessionFailed {
            sdd: subject.sdd().to_string(),
            unit: subject.unit_id().to_string(),
            role,
            attempt: n,
            cause,
            log: Some(res.log.display().to_string()),
            retry,
            stopped: res.stalled.then(|| "silent".to_string()),
            retry_after: wait.map(|w| w / 1000),
        });
    }

    /// A transient error: the unit waits a back-off of 30 seconds, doubling
    /// with each in a row, at most 15 minutes. It counts as no attempt, and
    /// the retry starts from the work kept. Returns the wait in ms.
    fn back_off_unit(&mut self, u: &UnitRef) -> u64 {
        let now = self.exec.now_ms();
        let Some(unit) = self.units.get_mut(u) else {
            return 0;
        };
        let wait = backoff(unit.backoff);
        unit.backoff += 1;
        unit.not_before = now + wait;
        wait
    }

    /// A unit's generate session landed.
    fn landed(&mut self, u: &UnitRef, role: Role, n: u32, res: SessionResult) {
        let changed = res.landed.as_ref().is_some_and(|l| l.changed);
        let (files, dropped, conflicts) = res
            .landed
            .as_ref()
            .map(|l| (l.files.len() as u32, l.dropped.clone(), l.conflicts.clone()))
            .unwrap_or_default();
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Landed;
            unit.retried = false;
            unit.previous = None;
            unit.backoff = 0;
            unit.changed |= changed;
            unit.generated = true;
        }
        self.sdd_mut(&u.sdd)
            .fresh
            .entry(u.unit.clone())
            .or_default()
            .generated = true;
        self.emit(Event::Landed {
            sdd: u.sdd.clone(),
            unit: u.unit.clone(),
            role,
            attempt: n,
            files,
            dropped,
            conflicts,
            commands: res.commands,
        });
        let mut still = false;
        if let Some(land) = res.landed {
            still = land
                .facts
                .sdds
                .get(&u.sdd)
                .is_some_and(|f| f.needs_code.contains(&u.unit));
            self.take_facts(land.facts);
        }
        if self.stopping.is_some() {
            return;
        }
        if still {
            // facts that ask for the code just landed would dispatch the
            // unit again and again
            let cause = "still needs code after its session landed → vitrify plan shows why";
            self.block_unit(u, cause.to_string(), BlockKind::Other);
        }
    }

    /// An SDD's repair session landed: every SDD whose files landed, and
    /// every SDD downstream of it, is reopened, since only now is the
    /// session's reach known; the SDD is tested again when the landing
    /// changed a file, or when another landing changed what it tests since
    /// its failing pass (its paths then conflicted: they did not overwrite
    /// that landing), and blocked when nothing changed.
    fn repair_landed(&mut self, slug: &str, n: u32, res: SessionResult) {
        let Some(land) = res.landed else {
            self.block_sdd(slug, "its repair landed nothing".to_string());
            return;
        };
        self.emit(Event::Landed {
            sdd: slug.to_string(),
            unit: String::new(),
            role: Role::Repair,
            attempt: n,
            files: land.files.len() as u32,
            dropped: land.dropped.clone(),
            conflicts: land.conflicts.clone(),
            commands: res.commands,
        });
        let mut affected: BTreeSet<Slug> = BTreeSet::new();
        for u in &land.units {
            if let Some(unit) = self.units.get_mut(u) {
                unit.repaired = true;
                unit.changed = true;
            }
            if let Some(sdd) = self.sdds.get_mut(&u.sdd) {
                sdd.fresh.entry(u.unit.clone()).or_default().repaired = true;
                affected.insert(u.sdd.clone());
                affected.extend(sdd.downstream.iter().cloned());
            }
        }
        self.take_facts(land.facts);
        if self.stopping.is_some() {
            self.sdd_mut(slug).st = SddSt::Idle;
            return;
        }
        for s in affected.into_iter().filter(|s| s != slug) {
            self.reopen(&s);
        }
        let moved =
            matches!(&self.sdd(slug).st, SddSt::Repairing(c) if c.last.key != self.key(slug));
        let sdd = self.sdd_mut(slug);
        sdd.repair_previous = None;
        sdd.repair_backoff = 0;
        if land.changed {
            sdd.cycles += 1;
            sdd.st = SddSt::Idle;
        } else if moved {
            sdd.st = SddSt::Idle;
        } else {
            let failure = match &sdd.st {
                SddSt::Repairing(c) => failure_list(&c.last),
                _ => "the test pass failed".to_string(),
            };
            self.block_sdd(slug, format!("repairs changed nothing: {failure}"));
        }
    }

    /// Notes how one of the run's first sessions ended; when all of them
    /// ended without a report within a minute, the harness has stopped
    /// working and the run stops.
    fn check_harness(&mut self, job: JobId, quick: bool, tail: String) {
        let Some(entry) = self.tally.first.iter_mut().find(|(j, _)| *j == job) else {
            return;
        };
        entry.1 = Some(quick);
        let failing = self.tally.first.len() == HARNESS_SESSIONS
            && self.tally.first.iter().all(|(_, q)| *q == Some(true));
        if failing {
            self.stop(Stop::Failed(format!(
                "error: the harness fails: {tail} → vitrify probe"
            )));
        }
    }

    fn on_test(&mut self, job: JobId, out: Result<TestResult, ExecError>) {
        let Some(Job {
            work: Work::Test { sdd: slug, pass },
            ..
        }) = self.jobs.remove(&job)
        else {
            return;
        };
        self.tally.test.end(self.exec.now_ms());
        let current = matches!(self.sdd(&slug).st, SddSt::Testing { job: j } if j == job);
        if current {
            self.sdd_mut(&slug).st = SddSt::Idle;
        }
        let r = match out {
            Ok(r) => r,
            Err(err) => {
                if err.interrupted || self.stopping.is_some() {
                    self.stop(Stop::Interrupted);
                } else if current {
                    self.block_sdd(&slug, format!("its test checkout cannot be used: {err}"));
                }
                return;
            }
        };
        if r.cancelled {
            self.emit(Event::TestFinished {
                sdd: slug,
                pass,
                passed: false,
                first_pass: false,
                millis: r.millis,
                cancelled: true,
            });
            return;
        }
        let sdd = self.sdd_mut(&slug);
        sdd.passes += 1;
        let first = sdd.first.is_none();
        if first {
            sdd.first = Some(r.passed);
        }
        self.score_given(&slug, &r);
        for step in r.steps.iter().filter(|s| s.flaky) {
            let flaky = Flaky {
                sdd: slug.clone(),
                command: step.command.clone(),
            };
            if !self.tally.flaky.contains(&flaky) {
                self.tally.flaky.push(flaky);
            }
        }
        self.emit(Event::TestFinished {
            sdd: slug.clone(),
            pass,
            passed: r.passed,
            first_pass: first,
            millis: r.millis,
            cancelled: false,
        });
        if r.passed {
            self.failing.remove(&slug);
            let sdd = self.sdd_mut(&slug);
            sdd.failing = None;
            sdd.pass = Some(Pass {
                key: r.key,
                commit: r.commit,
                seconds: r.millis.div_ceil(1000),
            });
            sdd.pass_unpublished = true;
        } else if current {
            self.consider_failure(&slug, r);
        }
    }

    /// Scores the repairs given since the SDD's last pass: a repair fixed its
    /// failure when every check it was given passes in this pass.
    fn score_given(&mut self, slug: &str, r: &TestResult) {
        for given in std::mem::take(&mut self.sdd_mut(slug).given) {
            let fixed = r.passed
                || given
                    .checks
                    .iter()
                    .all(|c| r.steps.iter().any(|s| s.passed && check(s) == *c));
            self.tally.failures.repairs += 1;
            if fixed {
                self.tally.failures.repairs_fixed += 1;
            }
        }
    }

    /// One failing step, counted and recorded with the units it points to;
    /// none when nothing placed it.
    fn attributed(&mut self, slug: &str, step: &StepRecord, units: &[UnitRef], across: bool) {
        let failures = &mut self.tally.failures;
        failures.total += 1;
        if units.is_empty() {
            failures.unplaced += 1;
        } else {
            failures.by_path += 1;
        }
        if across {
            failures.across_units += 1;
        }
        self.emit(Event::Attributed {
            sdd: slug.to_string(),
            step: step.name.clone(),
            units: units.iter().map(UnitRef::to_string).collect(),
            across_units: across,
        });
    }

    fn on_published(&mut self, job: JobId, out: Result<PublishOut, ExecError>) {
        let Some(Job {
            work:
                Work::Publish {
                    sdd: slug,
                    key,
                    code,
                    generated,
                    repaired,
                    hand_fixed,
                    questions,
                },
            ..
        }) = self.jobs.remove(&job)
        else {
            return;
        };
        match out {
            Ok(PublishOut::Published {
                commit,
                follow,
                asked,
                ..
            }) => {
                // the ids come in the order the questions were sent: each
                // unit's, in turn
                let mut ids = asked.into_iter();
                for u in &questions {
                    let n = self.units.get(u).map_or(0, |unit| unit.questions.len());
                    let taken: Vec<String> = ids.by_ref().take(n).collect();
                    if let Some(unit) = self.units.get_mut(u) {
                        unit.asked = taken;
                    }
                }
                // a primary checkout left behind is said when it happens,
                // on the event, and again in the report
                let behind = match follow {
                    Follow::Behind { warning } => Some(warning),
                    Follow::NotCheckedOut | Follow::Followed => None,
                };
                if let Some(warning) = &behind {
                    self.note(warning.clone());
                }
                let test_passes = self.sdd(&slug).passes;
                self.emit(Event::Published {
                    sdd: slug.clone(),
                    commit: commit.clone(),
                    generated: generated.clone(),
                    repaired: repaired.clone(),
                    hand_fixed: hand_fixed.clone(),
                    test_passes,
                    behind,
                });
                if code {
                    // a landing while it published (a repair that reached
                    // it) moved its key: it is tested and published again,
                    // and what landed meanwhile stays fresh
                    let moved = key != self.key(&slug);
                    let sdd = self.sdd_mut(&slug);
                    for (units, flag) in [
                        (
                            &generated,
                            (|f: &mut Fresh| f.generated = false) as fn(&mut Fresh),
                        ),
                        (&repaired, |f: &mut Fresh| f.repaired = false),
                        (&hand_fixed, |f: &mut Fresh| f.hand_fixed = false),
                    ] {
                        for u in units {
                            if let Some(f) = sdd.fresh.get_mut(u) {
                                flag(f);
                            }
                        }
                    }
                    sdd.fresh
                        .retain(|_, f| f.generated || f.repaired || f.hand_fixed);
                    sdd.pass_unpublished = false;
                    sdd.published = Some(commit);
                    sdd.st = if moved {
                        SddSt::Idle
                    } else {
                        SddSt::Published { key }
                    };
                }
            }
            Ok(PublishOut::Retest { facts }) => {
                if code {
                    self.sdd_mut(&slug).st = SddSt::Idle;
                }
                self.take_facts(facts);
            }
            Ok(PublishOut::Blocked { cause }) => self.publish_failed(&slug, code, cause),
            // a push cut short by the interrupt counts as not published
            Err(err) if err.interrupted || self.stopping.is_some() => {
                if code {
                    self.sdd_mut(&slug).st = SddSt::Idle;
                }
            }
            Err(err) => self.publish_failed(&slug, code, err.message),
        }
    }

    fn publish_failed(&mut self, slug: &str, code: bool, cause: String) {
        if code {
            self.block_sdd(slug, cause);
        } else {
            self.sdd_mut(slug).questions_failed = true;
            self.note(format!(
                "the questions of {slug} were not published: {cause}"
            ));
        }
    }

    // ---- records ----------------------------------------------------------

    fn emit(&mut self, event: Event) {
        self.rec.event(event);
    }

    fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// `.vitrify/runs/<job>/handoff/<slug>.md`, the bundle's rendering.
    fn bundle_path(&self, slug: &str) -> String {
        format!(".vitrify/runs/{}/handoff/{slug}.md", self.job)
    }

    /// Hands the SDD's bundle to the records, once per failing pass: what
    /// the scheduler holds, and the scope's units from the executors.
    fn write_bundle(&mut self, slug: &str, cause: &str) {
        let sdd = self.sdd(slug);
        let Some(f) = sdd.failing.clone().filter(|_| !sdd.bundled) else {
            return;
        };
        let scope = self.scope(slug);
        let sessions: Vec<Attempt> = self
            .tally
            .history
            .iter()
            .filter(|a| in_scope(&scope, &a.subject))
            .cloned()
            .collect();
        let questions: Vec<String> = scope
            .iter()
            .flat_map(|s| self.sdd(s).units.iter())
            .flat_map(|u| {
                let unit = &self.units[u];
                unit.questions
                    .iter()
                    .enumerate()
                    .map(move |(i, q)| match unit.asked.get(i) {
                        Some(id) => format!("{u} asks {id}: {q}"),
                        None => format!("{u} asks: {q}"),
                    })
            })
            .collect();
        let build_failed = f
            .result
            .steps
            .iter()
            .any(|s| s.kind == StepKind::Build && !s.passed);
        let bundle = Bundle {
            format: handoff::FORMAT,
            sdd: slug.to_string(),
            job: self.job.clone(),
            cause: cause.to_string(),
            pass: f.result.pass,
            commit: f.result.commit.clone(),
            checkout: String::new(),
            build_failed,
            steps: f
                .result
                .steps
                .iter()
                .filter(|s| !s.passed)
                .map(|s| handoff::Step {
                    name: s.name.clone(),
                    command: s.command.clone(),
                    exit: s.exit,
                    millis: s.millis,
                    log: s.log.display().to_string(),
                    tail: s.tail.clone(),
                    reproduce: String::new(),
                })
                .collect(),
            leads: f
                .leads
                .iter()
                .map(|(step, units)| handoff::Lead {
                    step: step.clone(),
                    units: units.iter().map(UnitRef::to_string).collect(),
                })
                .collect(),
            scope: self.exec.scope_units(&scope),
            sessions,
            kept: Vec::new(),
            notes: Vec::new(),
            questions,
            next: handoff::next_steps(slug),
        };
        self.rec.handoff(bundle);
        let path = self.bundle_path(slug);
        self.snapshot.handoff.insert(slug.to_string(), path);
        self.sdd_mut(slug).bundled = true;
    }

    fn phase(&self, slug: &str) -> Phase {
        let sdd = self.sdd(slug);
        match &sdd.st {
            SddSt::Idle if sdd.units.iter().any(|u| self.unit_pending(u)) => Phase::Generating,
            SddSt::Idle | SddSt::SetAside(_) => Phase::Waiting,
            SddSt::Testing { .. } => Phase::Testing,
            SddSt::Repairing(_) => Phase::Repairing,
            SddSt::Publishing => Phase::Publishing,
            SddSt::Published { .. } => Phase::Published,
            SddSt::Clean => Phase::Clean,
            SddSt::Blocked(_) => Phase::Blocked,
        }
    }

    /// Rebuilds the scheduler's part of the snapshot and hands it to the
    /// records when it changed.
    fn sync_snapshot(&mut self) {
        let mut next = self.snapshot.clone();
        next.process_groups = self
            .groups
            .iter()
            .map(|(pgid, label)| ProcessGroup {
                pgid: i32::try_from(*pgid).unwrap_or(i32::MAX),
                label: label.clone(),
            })
            .collect();
        next.sdds = self
            .order
            .iter()
            .map(|s| {
                let status = SddStatus {
                    phase: self.phase(s),
                    passes: self.sdd(s).passes,
                };
                (s.clone(), status)
            })
            .collect();
        next.sessions = self.sessions.values().cloned().collect();
        next.failing = self.failing.values().flatten().cloned().collect();
        if next != self.snapshot {
            self.snapshot = next;
            self.rec.snapshot(&self.snapshot);
        }
    }

    /// `U-004 asks Q-012: "…" · Q-013: "…"` once the questions are
    /// published, else `cause`.
    fn question_text(&self, u: &UnitRef, slug: &str, cause: &str) -> String {
        let unit = &self.units[u];
        if unit.questions.is_empty() || unit.asked.len() != unit.questions.len() {
            return cause.to_string();
        }
        let asked: Vec<String> = unit
            .asked
            .iter()
            .zip(&unit.questions)
            .map(|(id, q)| format!("{id}: \"{q}\""))
            .collect();
        format!("{} asks {}", label(u, slug), asked.join(" · "))
    }

    /// The leads of an SDD's failing pass, for its report line.
    fn leads(&self, slug: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, units) in self.sdd(slug).failing.iter().flat_map(|f| f.leads.iter()) {
            for u in units {
                let l = label(u, slug);
                if !out.contains(&l) {
                    out.push(l);
                }
            }
        }
        out
    }

    fn report(&self, state: RunState) -> Report {
        let now = self.exec.now_ms();
        let named: BTreeSet<&UnitRef> = self.sdds.values().flat_map(|s| s.asks.iter()).collect();
        let mut sdds = Vec::new();
        let mut notes = Vec::new();
        for slug in &self.order {
            let sdd = self.sdd(slug);
            let count = |f: fn(&Unit) -> bool| {
                sdd.units.iter().filter(|u| f(&self.units[*u])).count() as u32
            };
            let outcome = match &sdd.st {
                SddSt::Published { .. } => Outcome::Published {
                    commit: sdd.published.clone().unwrap_or_default(),
                    generated: count(|u| u.generated),
                    repaired: count(|u| u.repaired),
                    test_passes: sdd.passes,
                },
                SddSt::Clean => Outcome::Clean,
                SddSt::Blocked(cause) => Outcome::Blocked {
                    detail: if sdd.asks.is_empty() {
                        cause.clone()
                    } else {
                        let texts: Vec<String> = sdd
                            .asks
                            .iter()
                            .map(|u| self.question_text(u, slug, cause))
                            .collect();
                        if texts.iter().all(|t| t == cause) {
                            cause.clone()
                        } else {
                            texts.join("; ")
                        }
                    },
                    leads: self.leads(slug),
                    bundle: sdd.bundled.then(|| self.bundle_path(slug)),
                },
                _ => Outcome::Blocked {
                    detail: match state {
                        RunState::Failed => "the run stopped".to_string(),
                        _ => "interrupted".to_string(),
                    },
                    leads: Vec::new(),
                    bundle: None,
                },
            };
            sdds.push(SddLine {
                slug: slug.clone(),
                outcome,
            });
            for u in &sdd.units {
                if let UnitSt::Blocked(b) = &self.units[u].st
                    && !named.contains(u)
                {
                    let text = format!("{} {}", u.unit, b.cause);
                    notes.push(format!("{slug} {}", self.question_text(u, slug, &text)));
                }
            }
        }
        notes.extend(self.notes.iter().cloned());
        notes.extend(self.tally.problems.iter().cloned());
        let units = || self.units.values();
        let figures = Figures {
            first_pass: FirstPass {
                tested: self.sdds.values().filter(|s| s.first.is_some()).count() as u32,
                passed_first: self.sdds.values().filter(|s| s.first == Some(true)).count() as u32,
                generated_units: units().filter(|u| u.generated).count() as u32,
                needed_no_repair: units().filter(|u| u.generated && !u.repaired).count() as u32,
            },
            failures: self.tally.failures.clone(),
            sessions: self.tally.sessions.clone(),
            reported: self.tally.reported.clone(),
            wall_seconds: now / 1000,
            generate_seconds: self.tally.generate.seconds(now),
            test_seconds: self.tally.test.seconds(now),
            repair_cycles: self.sdds.values().map(|s| s.cycles).sum(),
            cost_usd: self.tally.cost,
        };
        Report {
            verdict: ReportVerdict::of(state),
            mode: mode(&self.cfg).to_string(),
            sdds,
            flaky: self.tally.flaky.clone(),
            notes,
            work: None,
            roles: Vec::new(),
            figures,
        }
    }
}

/// `repair` for a plain run, `handoff` for `vitrify run --handoff`.
fn mode(cfg: &SchedCfg) -> &'static str {
    if cfg.handoff { "handoff" } else { "repair" }
}

/// The back-off after `n` transient errors in a row: 30 s, doubling, at
/// most 15 min.
fn backoff(n: u32) -> u64 {
    BACKOFF_MS
        .saturating_mul(1u64 << n.min(16))
        .min(BACKOFF_MAX_MS)
}

/// Whether a session's subject (`calc:U-004`, or `calc`) belongs to one of
/// the SDDs `scope`.
fn in_scope(scope: &[Slug], subject: &str) -> bool {
    let sdd = subject.split_once(':').map_or(subject, |(s, _)| s);
    scope.iter().any(|s| s == sdd)
}

/// A unit as its SDD's records name it: `U-004` in its own SDD, `calc:U-004`
/// in another.
fn label(u: &UnitRef, slug: &str) -> String {
    if u.sdd == slug {
        u.unit.clone()
    } else {
        u.to_string()
    }
}

fn kind_word(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Bootstrap => "bootstrap",
        StepKind::Build => "build",
        StepKind::Lint => "lint",
        StepKind::Row => "row",
        StepKind::Test => "test",
    }
}

/// What a repair is given to fix, recognisable in the next pass: a row by its
/// command (row numbers follow the dirty units), any other step by its name.
fn check(step: &StepRecord) -> String {
    match step.kind {
        StepKind::Row => format!("row {}", step.command),
        _ => step.name.clone(),
    }
}

fn failing_steps(r: &TestResult) -> Vec<usize> {
    (0..r.steps.len()).filter(|&i| !r.steps[i].passed).collect()
}

/// Every failing step of a pass, e.g. ``row `pytest a.py`, test `make test` ``.
fn failure_list(r: &TestResult) -> String {
    let all: Vec<String> = r
        .steps
        .iter()
        .filter(|s| !s.passed)
        .map(|s| format!("{} `{}`", kind_word(s.kind), s.command))
        .collect();
    if all.is_empty() {
        "the test pass failed".to_string()
    } else {
        all.join(", ")
    }
}

fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|l| !l.is_empty())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::mpsc;

    use super::*;
    use crate::engine::handoff::ScopeUnit;
    use crate::engine::job::{
        Attribution, ErrorKind, LandOutput, Placement, Reported as Said, SddFacts, SddPlan,
        UnitPlan,
    };

    // ---- the fake executor ------------------------------------------------

    #[derive(Debug, Clone)]
    enum Call {
        Session(JobId, SessionInput, Cancel),
        Test(JobId, TestInput, Cancel),
        Publish(JobId, PublishInput),
    }

    impl Call {
        fn line(&self) -> String {
            match self {
                Call::Session(_, i, _) => {
                    format!("session {} {} {}", i.subject, i.role.as_str(), i.n)
                }
                Call::Test(_, i, _) => format!("test {} {}", i.sdd, i.pass),
                Call::Publish(_, i) if i.code => format!("publish {}", i.sdd),
                Call::Publish(_, i) => format!("publish {} questions", i.sdd),
            }
        }

        fn cancelled(&self) -> bool {
            match self {
                Call::Session(_, _, c) | Call::Test(_, _, c) => c.is_cancelled(),
                Call::Publish(..) => false,
            }
        }
    }

    /// Failing steps placed by (slug, step name) on units. A failing row not
    /// listed goes to the units whose rows list it; any other step is unplaced.
    type Places = Rc<RefCell<BTreeMap<(String, String), Vec<UnitRef>>>>;

    fn place(places: &Places, sdd: &str, r: &TestResult) -> Attribution {
        let places = places.borrow();
        let mut out = Attribution::default();
        for (i, s) in r.steps.iter().enumerate().filter(|(_, s)| !s.passed) {
            let own: Vec<UnitRef> = s.row_units.iter().map(|u| UnitRef::new(sdd, u)).collect();
            let units = match places.get(&(sdd.to_string(), s.name.clone())) {
                Some(units) => units.clone(),
                None if s.kind == StepKind::Row => own.clone(),
                None => Vec::new(),
            };
            if units.is_empty() {
                out.unplaced.push(i);
            } else {
                let across = units.len() > 1 || (s.kind == StepKind::Row && units != own);
                out.placed.push(Placement {
                    step: i,
                    units,
                    across,
                });
            }
        }
        out
    }

    /// One unit per SDD of the scope: enough to see which SDDs it holds.
    fn scope_units(scope: &[Slug]) -> Vec<ScopeUnit> {
        scope
            .iter()
            .map(|s| ScopeUnit {
                unit: format!("{s}:U-001"),
                title: format!("{s} unit"),
                owns: vec![format!("src/{s}/")],
                reading: vec![format!("specs/{s}/sdd.md")],
            })
            .collect()
    }

    /// Records each call and spawns nothing; the test answers the calls.
    struct FakeExec {
        calls: Rc<RefCell<VecDeque<Call>>>,
        history: Rc<RefCell<Vec<Call>>>,
        clock: Rc<Cell<u64>>,
        places: Places,
    }

    impl FakeExec {
        fn push(&self, call: Call) {
            self.history.borrow_mut().push(call.clone());
            self.calls.borrow_mut().push_back(call);
        }
    }

    impl Exec for FakeExec {
        fn spawn_session(&self, job: JobId, i: SessionInput, c: Cancel, _: Sender<Msg>) {
            self.push(Call::Session(job, i, c));
        }
        fn spawn_test(&self, job: JobId, i: TestInput, c: Cancel, _: Sender<Msg>) {
            self.push(Call::Test(job, i, c));
        }
        fn spawn_publish(&self, job: JobId, i: PublishInput, _: Sender<Msg>) {
            self.push(Call::Publish(job, i));
        }
        fn attribute(
            &self,
            sdd: &str,
            _: &[Slug],
            r: &TestResult,
            _: &BTreeSet<UnitRef>,
        ) -> Attribution {
            place(&self.places, sdd, r)
        }
        fn scope_units(&self, scope: &[Slug]) -> Vec<ScopeUnit> {
            scope_units(scope)
        }
        fn now_ms(&self) -> u64 {
            self.clock.get()
        }
    }

    #[derive(Clone, Default)]
    struct VecRecords {
        events: Rc<RefCell<Vec<Event>>>,
        snapshots: Rc<RefCell<Vec<Snapshot>>>,
        bundles: Rc<RefCell<Vec<Bundle>>>,
    }

    impl Records for VecRecords {
        fn event(&mut self, e: Event) {
            self.events.borrow_mut().push(e);
        }
        fn snapshot(&mut self, s: &Snapshot) {
            self.snapshots.borrow_mut().push(s.clone());
        }
        fn handoff(&mut self, bundle: Bundle) {
            self.bundles.borrow_mut().push(bundle);
        }
    }

    // ---- the world: the tree without git ----------------------------------

    /// How a scripted session ends.
    #[derive(Clone)]
    struct Sess {
        end: Result<SessionEnd, ExecError>,
        changed: bool,
        ms: u64,
        commands: Vec<String>,
        dropped: Vec<String>,
        /// Paths another landing changed since its base: not landed.
        conflicts: Vec<String>,
        /// The units a repair of an SDD changes; by default the SDD's first.
        units: Option<Vec<UnitRef>>,
        tail: String,
        /// The unit still needs code after the landing.
        stays: bool,
        report: Option<Said>,
        error: Option<ErrorKind>,
        stalled: bool,
    }

    impl Sess {
        fn done() -> Sess {
            Sess {
                end: Ok(SessionEnd::Done),
                changed: true,
                ms: 1000,
                commands: Vec::new(),
                dropped: Vec::new(),
                conflicts: Vec::new(),
                units: None,
                tail: String::new(),
                stays: false,
                report: Some(Said::default()),
                error: None,
                stalled: false,
            }
        }
        fn noop() -> Sess {
            Sess {
                changed: false,
                ..Sess::done()
            }
        }
        /// A repair of an SDD that changes these units.
        fn changes(units: &[&str]) -> Sess {
            Sess {
                units: Some(units.iter().map(|x| u(x)).collect()),
                ..Sess::done()
            }
        }
        fn ends(end: SessionEnd) -> Sess {
            Sess {
                end: Ok(end),
                ..Sess::done()
            }
        }
        /// A unit's own question.
        fn ask(question: &str) -> Sess {
            Sess::ends(SessionEnd::Questions {
                questions: vec![(UnitRef::new("x", "U-000"), question.into())],
            })
        }
        /// An SDD repair's questions, each naming the unit it parks.
        fn asks(questions: &[(&str, &str)]) -> Sess {
            Sess::ends(SessionEnd::Questions {
                questions: questions
                    .iter()
                    .map(|(x, q)| (u(x), q.to_string()))
                    .collect(),
            })
        }
        fn silent(ms: u64) -> Sess {
            Sess {
                ms,
                tail: "Invalid API key\nPlease run /login\n".into(),
                ..Sess::ends(SessionEnd::NoReport {
                    cause: "no report line".into(),
                })
            }
        }
        fn rate_limited() -> Sess {
            Sess {
                ms: 100,
                error: Some(ErrorKind::RateLimit),
                tail: "API Error: 429 rate limit exceeded\n".into(),
                ..Sess::ends(SessionEnd::NoReport {
                    cause: "exited 1".into(),
                })
            }
        }
        fn fails(message: &str, interrupted: bool) -> Sess {
            Sess {
                end: Err(ExecError {
                    message: message.into(),
                    interrupted,
                }),
                ..Sess::done()
            }
        }
    }

    #[derive(Clone)]
    enum Pub {
        /// Mainline changed the SDD's inputs; these units also need code now.
        Retest(Vec<UnitRef>),
        Blocked(String),
        Behind(String),
    }

    /// The tree as the fake sees it: each unit has a code version, and an
    /// SDD's key sums the versions it reads. Answers calls from a script.
    struct World {
        /// (slug, units, upstream), upstream first.
        sdds: Vec<(String, Vec<String>, BTreeSet<String>)>,
        version: BTreeMap<UnitRef, u32>,
        needs: BTreeSet<UnitRef>,
        /// Mainline merges that changed an SDD's inputs.
        bump: BTreeMap<String, u32>,
        seq: u64,
        clock: Rc<Cell<u64>>,
        /// By subject (`calc:U-001`, or `calc` for its repairs) and session.
        sessions: BTreeMap<(String, u32), Sess>,
        /// The steps of a pass after its passing build.
        steps: BTreeMap<(String, u32), Vec<StepRecord>>,
        test_ms: u64,
        publishes: BTreeMap<(String, u32), Pub>,
        published: BTreeMap<String, u32>,
        questions: u32,
    }

    impl World {
        fn tick(&self, ms: u64) {
            self.clock.set(self.clock.get() + ms);
        }

        /// `<slug>@<the versions of its and its upstream SDDs' units, plus
        /// its mainline merges>`.
        fn key(&self, slug: &str) -> String {
            let (_, _, upstream) = self.sdds.iter().find(|s| s.0 == slug).unwrap();
            let sum: u32 = self
                .version
                .iter()
                .filter(|(u, _)| u.sdd == slug || upstream.contains(&u.sdd))
                .map(|(_, v)| v)
                .sum::<u32>()
                + self.bump.get(slug).copied().unwrap_or(0);
            format!("{slug}@{sum}")
        }

        fn facts(&self) -> TreeFacts {
            let sdds = self
                .sdds
                .iter()
                .map(|(slug, _, _)| {
                    let facts = SddFacts {
                        key: self.key(slug),
                        dirty: self
                            .version
                            .iter()
                            .filter(|(u, v)| u.sdd == *slug && (**v > 0 || self.needs.contains(u)))
                            .map(|(u, _)| u.unit.clone())
                            .collect(),
                        needs_code: self
                            .needs
                            .iter()
                            .filter(|u| u.sdd == *slug)
                            .map(|u| u.unit.clone())
                            .collect(),
                    };
                    (slug.clone(), facts)
                })
                .collect();
            TreeFacts {
                head: format!("h{}", self.seq),
                seq: self.seq,
                sdds,
            }
        }

        /// Lands a session: a unit's own files, or for a repair of an SDD
        /// the files of the units it changes.
        fn land(&mut self, subject: &Subject, s: &Sess) -> LandOutput {
            let units: Vec<UnitRef> = match subject {
                Subject::Unit(u) => vec![u.clone()],
                Subject::Sdd(slug) => s.units.clone().unwrap_or_else(|| {
                    let (_, units, _) = self.sdds.iter().find(|x| x.0 == *slug).unwrap();
                    vec![UnitRef::new(slug, &units[0])]
                }),
            };
            if s.changed {
                for u in &units {
                    *self.version.get_mut(u).unwrap() += 1;
                }
            }
            if let Subject::Unit(u) = subject
                && !s.stays
            {
                self.needs.remove(u);
            }
            self.seq += 1;
            let landed = if s.changed { units } else { Vec::new() };
            LandOutput {
                head: format!("h{}", self.seq),
                seq: self.seq,
                files: landed
                    .iter()
                    .map(|u| format!("src/{}/{}.py", u.sdd, u.unit))
                    .collect(),
                dropped: s.dropped.clone(),
                conflicts: s.conflicts.clone(),
                units: landed,
                changed: s.changed,
                facts: self.facts(),
            }
        }

        fn ask_ids(&mut self, n: usize) -> Vec<String> {
            (0..n)
                .map(|_| {
                    self.questions += 1;
                    format!("Q-{:03}", self.questions)
                })
                .collect()
        }

        fn answer(&mut self, call: Call) -> Vec<Msg> {
            match call {
                Call::Session(job, i, cancel) => {
                    let s = self
                        .sessions
                        .get(&(i.subject.to_string(), i.n))
                        .cloned()
                        .unwrap_or_else(Sess::done);
                    self.tick(s.ms);
                    let end = if cancel.is_cancelled() {
                        Ok(SessionEnd::Cancelled)
                    } else {
                        s.end.clone()
                    };
                    let out = end.map(|end| {
                        let landed =
                            matches!(end, SessionEnd::Done).then(|| self.land(&i.subject, &s));
                        SessionResult {
                            end,
                            landed,
                            commands: s.commands.clone(),
                            cost_usd: Some(0.25),
                            millis: s.ms,
                            log: PathBuf::from(format!("sessions/{}.out", i.subject.stem(i.n))),
                            stderr_tail: s.tail.clone(),
                            report: s.report.clone(),
                            error: s.error,
                            stalled: s.stalled,
                            ..SessionResult::default()
                        }
                    });
                    vec![Msg::SessionDone {
                        job,
                        subject: i.subject,
                        role: i.role,
                        n: i.n,
                        slot: i.slot,
                        out,
                    }]
                }
                Call::Test(job, i, cancel) => {
                    self.tick(self.test_ms);
                    let cancelled = cancel.is_cancelled();
                    let mut steps = Vec::new();
                    if !cancelled {
                        steps.push(step(StepKind::Build, "build", "make", true));
                        let script = self.steps.get(&(i.sdd.clone(), i.pass));
                        steps.extend(script.cloned().unwrap_or_default());
                    }
                    let mut msgs: Vec<Msg> = steps
                        .iter()
                        .map(|s| Msg::Step {
                            job,
                            sdd: i.sdd.clone(),
                            pass: i.pass,
                            step: s.clone(),
                        })
                        .collect();
                    msgs.push(Msg::TestDone {
                        job,
                        sdd: i.sdd.clone(),
                        pass: i.pass,
                        out: Ok(TestResult {
                            pass: i.pass,
                            commit: i.commit,
                            key: i.key,
                            passed: !cancelled && steps.iter().all(|s| s.passed),
                            steps,
                            millis: self.test_ms,
                            cancelled,
                        }),
                    });
                    msgs
                }
                Call::Publish(job, i) => {
                    self.tick(100);
                    let nth = {
                        let n = self.published.entry(i.sdd.clone()).or_default();
                        *n += 1;
                        *n
                    };
                    let script = self.publishes.get(&(i.sdd.clone(), nth)).cloned();
                    let follow = match &script {
                        Some(Pub::Behind(warning)) => Follow::Behind {
                            warning: warning.clone(),
                        },
                        _ => Follow::Followed,
                    };
                    let out = match script {
                        Some(Pub::Blocked(cause)) => PublishOut::Blocked { cause },
                        Some(Pub::Retest(needs)) => {
                            *self.bump.entry(i.sdd.clone()).or_default() += 1;
                            self.needs.extend(needs);
                            self.seq += 1;
                            PublishOut::Retest {
                                facts: self.facts(),
                            }
                        }
                        None | Some(Pub::Behind(_)) => PublishOut::Published {
                            commit: format!("{}-{nth}", i.sdd),
                            follow,
                            rejections: 0,
                            asked: self.ask_ids(i.questions.len()),
                        },
                    };
                    vec![Msg::Published {
                        job,
                        sdd: i.sdd,
                        out: Ok(out),
                    }]
                }
            }
        }
    }

    fn step(kind: StepKind, name: &str, command: &str, passed: bool) -> StepRecord {
        StepRecord {
            kind,
            name: name.into(),
            command: command.into(),
            row_units: Vec::new(),
            passed,
            exit: if passed { 0 } else { 1 },
            millis: 100,
            log: PathBuf::from(format!("tests/{name}.log")),
            tail: if passed {
                String::new()
            } else {
                "AssertionError".into()
            },
            flaky: false,
        }
    }

    /// A failing row of `units`.
    fn row(command: &str, units: &[&str]) -> StepRecord {
        StepRecord {
            row_units: units.iter().map(|u| u.to_string()).collect(),
            ..step(StepKind::Row, "row-1", command, false)
        }
    }

    /// A failing Test step.
    fn suite() -> StepRecord {
        step(StepKind::Test, "test", "pytest -q", false)
    }

    fn u(text: &str) -> UnitRef {
        UnitRef::parse(text).unwrap()
    }

    // ---- fixtures ---------------------------------------------------------

    struct Fx {
        world: World,
        recorded: BTreeMap<String, String>,
        seconds: BTreeMap<String, u64>,
        sdd_blocked: BTreeMap<String, String>,
        carried: Vec<UnitRef>,
        hand_fixed: Vec<UnitRef>,
        cfg: SchedCfg,
        places: Places,
    }

    impl Fx {
        /// SDDs as `(slug, units, upstream)`, upstream first; every unit
        /// needs code and no key is recorded.
        fn new(sdds: &[(&str, &[&str], &[&str])]) -> Fx {
            let mut version = BTreeMap::new();
            for (slug, units, _) in sdds {
                for unit in *units {
                    version.insert(UnitRef::new(*slug, *unit), 0);
                }
            }
            let needs = version.keys().cloned().collect();
            Fx {
                world: World {
                    sdds: sdds
                        .iter()
                        .map(|(s, units, up)| {
                            (
                                s.to_string(),
                                units.iter().map(|u| u.to_string()).collect(),
                                up.iter().map(|u| u.to_string()).collect(),
                            )
                        })
                        .collect(),
                    version,
                    needs,
                    bump: BTreeMap::new(),
                    seq: 0,
                    clock: Rc::new(Cell::new(0)),
                    sessions: BTreeMap::new(),
                    steps: BTreeMap::new(),
                    test_ms: 2000,
                    publishes: BTreeMap::new(),
                    published: BTreeMap::new(),
                    questions: 0,
                },
                recorded: BTreeMap::new(),
                seconds: BTreeMap::new(),
                sdd_blocked: BTreeMap::new(),
                carried: Vec::new(),
                hand_fixed: Vec::new(),
                cfg: SchedCfg {
                    workers: 4,
                    repair_cycles: 5,
                    handoff: false,
                },
                places: Rc::new(RefCell::new(BTreeMap::new())),
            }
        }

        fn workers(mut self, n: usize) -> Fx {
            self.cfg.workers = n;
            self
        }
        fn cycles(mut self, n: u32) -> Fx {
            self.cfg.repair_cycles = n;
            self
        }
        /// `vitrify run --handoff`.
        fn handoff(mut self) -> Fx {
            self.cfg.handoff = true;
            self
        }
        /// Its units' code matches their spec and its key is recorded.
        fn clean(mut self, slug: &str) -> Fx {
            self.world.needs.retain(|u| u.sdd != slug);
            self.recorded.insert(slug.into(), self.world.key(slug));
            self
        }
        fn seconds(mut self, slug: &str, s: u64) -> Fx {
            self.seconds.insert(slug.into(), s);
            self
        }
        fn blocked(mut self, slug: &str, cause: &str) -> Fx {
            self.sdd_blocked.insert(slug.into(), cause.into());
            self
        }
        /// The previous work branch supplies the unit.
        fn carried(mut self, unit: &str) -> Fx {
            self.world.needs.remove(&u(unit));
            self.carried.push(u(unit));
            self
        }
        /// The previous work branch supplies the unit, fixed by hand.
        fn hand_fixed(mut self, unit: &str) -> Fx {
            self.hand_fixed.push(u(unit));
            self.carried(unit)
        }
        /// How session `n` of `subject` (`calc:U-001`, or `calc` for the
        /// SDD's repairs) ends.
        fn session(mut self, subject: &str, n: u32, s: Sess) -> Fx {
            self.world.sessions.insert((subject.into(), n), s);
            self
        }
        /// The steps of pass `pass` after its passing build.
        fn pass(mut self, slug: &str, pass: u32, steps: Vec<StepRecord>) -> Fx {
            self.world.steps.insert((slug.into(), pass), steps);
            self
        }
        fn publish(mut self, slug: &str, nth: u32, p: Pub) -> Fx {
            self.world.publishes.insert((slug.into(), nth), p);
            self
        }
        fn place(self, slug: &str, step: &str, units: &[&str]) -> Fx {
            let units = units.iter().map(|x| u(x)).collect();
            self.places
                .borrow_mut()
                .insert((slug.into(), step.into()), units);
            self
        }

        fn plan(&self) -> RunPlan {
            let w = &self.world;
            let sdds = w
                .sdds
                .iter()
                .map(|(slug, units, upstream)| SddPlan {
                    slug: slug.clone(),
                    upstream: upstream.clone(),
                    downstream: w
                        .sdds
                        .iter()
                        .filter(|(_, _, up)| up.contains(slug))
                        .map(|(s, _, _)| s.clone())
                        .collect(),
                    blocked: self.sdd_blocked.get(slug).cloned(),
                    recorded_key: self.recorded.get(slug).cloned(),
                    recorded_seconds: self.seconds.get(slug).copied().unwrap_or(0),
                    units: units
                        .iter()
                        .map(|id| UnitPlan {
                            id: id.clone(),
                            needs_code: w
                                .needs
                                .contains(&UnitRef::new(slug, id))
                                .then(|| "new".to_string()),
                            blocked: None,
                        })
                        .collect(),
                })
                .collect();
            RunPlan {
                job: "run-test".into(),
                sdds,
                facts: w.facts(),
                carried: self.carried.clone(),
                hand_fixed: self.hand_fixed.clone(),
            }
        }

        fn start(self) -> Run {
            let calls = Rc::new(RefCell::new(VecDeque::new()));
            let history = Rc::new(RefCell::new(Vec::new()));
            let exec = FakeExec {
                calls: Rc::clone(&calls),
                history: Rc::clone(&history),
                clock: Rc::clone(&self.world.clock),
                places: Rc::clone(&self.places),
            };
            let rec = VecRecords::default();
            let (tx, rx) = mpsc::channel();
            let mut sched = Sched::new(self.plan(), self.cfg, exec, rec.clone(), tx);
            sched.start();
            sched.pump();
            Run {
                sched: Some(sched),
                world: self.world,
                calls,
                history,
                rec,
                _rx: rx,
            }
        }
    }

    struct Run {
        sched: Option<Sched<FakeExec, VecRecords>>,
        world: World,
        calls: Rc<RefCell<VecDeque<Call>>>,
        history: Rc<RefCell<Vec<Call>>>,
        rec: VecRecords,
        _rx: mpsc::Receiver<Msg>,
    }

    impl Run {
        fn s(&mut self) -> &mut Sched<FakeExec, VecRecords> {
            self.sched.as_mut().unwrap()
        }

        fn handle(&mut self, msg: Msg) {
            self.s().handle(msg);
            self.s().pump();
        }

        fn answer(&mut self, call: Call) {
            for msg in self.world.answer(call) {
                self.s().handle(msg);
            }
            self.s().pump();
        }

        /// Takes the waiting call printed `line` out of the queue.
        fn take(&mut self, line: &str) -> Call {
            let mut calls = self.calls.borrow_mut();
            let Some(i) = calls.iter().position(|c| c.line() == line) else {
                panic!("no call `{line}` waits; waiting: {:?}", lines(&calls));
            };
            calls.remove(i).unwrap()
        }

        fn answer_line(&mut self, line: &str) {
            let call = self.take(line);
            self.answer(call);
        }

        /// Answers every call in the order it was made, until none waits.
        fn drain(&mut self) {
            loop {
                let next = self.calls.borrow_mut().pop_front();
                match next {
                    Some(call) => self.answer(call),
                    None => break,
                }
            }
        }

        /// Answers the generate sessions waiting, in order.
        fn drain_sessions(&mut self) {
            while let Some(line) = self
                .waiting()
                .into_iter()
                .find(|l| l.contains(" generate "))
            {
                self.answer_line(&line);
            }
        }

        fn waiting(&self) -> Vec<String> {
            lines(&self.calls.borrow())
        }

        /// Every call made, in order.
        fn log(&self) -> Vec<String> {
            self.history.borrow().iter().map(Call::line).collect()
        }

        /// The calls printed `line`, in order.
        fn made(&self, line: &str) -> Vec<Call> {
            let history = self.history.borrow();
            history
                .iter()
                .filter(|c| c.line() == line)
                .cloned()
                .collect()
        }

        fn events(&self) -> Vec<Event> {
            self.rec.events.borrow().clone()
        }

        fn bundles(&self) -> Vec<Bundle> {
            self.rec.bundles.borrow().clone()
        }

        fn position(&self, pred: impl Fn(&Event) -> bool) -> Option<usize> {
            self.events().iter().position(pred)
        }

        fn last_snapshot(&self) -> Snapshot {
            self.rec.snapshots.borrow().last().cloned().unwrap()
        }

        fn finish(mut self) -> (RunEnd, Vec<Event>, Vec<String>) {
            assert!(
                self.s().done(),
                "the run is not done; waiting: {:?}",
                self.waiting()
            );
            let events = self.events();
            let log = self.log();
            (self.sched.take().unwrap().finish(), events, log)
        }

        /// Drains, then finishes.
        fn end(mut self) -> (RunEnd, Vec<Event>, Vec<String>) {
            self.drain();
            self.finish()
        }
    }

    fn lines(calls: &VecDeque<Call>) -> Vec<String> {
        calls.iter().map(Call::line).collect()
    }

    fn session_input(call: &Call) -> &SessionInput {
        match call {
            Call::Session(_, i, _) => i,
            other => panic!("not a session: {}", other.line()),
        }
    }

    fn repair_input(call: &Call) -> &RepairInput {
        session_input(call)
            .repair
            .as_ref()
            .unwrap_or_else(|| panic!("no repair input: {}", call.line()))
    }

    fn publish_input(call: &Call) -> &PublishInput {
        match call {
            Call::Publish(_, i) => i,
            other => panic!("not a publish: {}", other.line()),
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn is_published(e: &Event, slug: &str) -> bool {
        matches!(e, Event::Published { sdd, .. } if sdd == slug)
    }

    const CALC: (&str, &[&str], &[&str]) = ("calc", &["U-001", "U-002"], &[]);
    const ROW: &str = "pytest tests/test_x.py";
    const A: (&str, &[&str], &[&str]) = ("a", &["U-001"], &[]);
    const B_ON_A: (&str, &[&str], &[&str]) = ("b", &["U-001"], &["a"]);
    const C_ON_A: (&str, &[&str], &[&str]) = ("c", &["U-001"], &["a"]);

    // ---- generation -------------------------------------------------------

    #[test]
    fn every_unit_that_needs_code_is_dispatched_at_once_up_to_the_workers() {
        let units: &[&str] = &["U-001", "U-002", "U-003", "U-004", "U-005"];
        let mut run = Fx::new(&[("calc", units, &[])]).workers(3).start();
        assert_eq!(
            run.log(),
            [
                "session calc:U-001 generate 1",
                "session calc:U-002 generate 1",
                "session calc:U-003 generate 1"
            ]
        );
        run.answer_line("session calc:U-001 generate 1");
        let fourth = run.take("session calc:U-004 generate 1");
        assert_eq!(
            session_input(&fourth).slot,
            0,
            "the freed slot is used again"
        );
        assert_eq!(
            session_input(&fourth).base,
            "h1",
            "at the work head after the landing"
        );
        run.answer(fourth);
        let (end, _, log) = run.end();
        assert_eq!(&log[5..], ["test calc 1", "publish calc"]);
        assert_eq!((end.state, end.exit), (RunState::Complete, 0));
        assert_eq!(end.report.figures.sessions.generate, 5);
        assert_eq!(end.report.mode, "repair");
    }

    #[test]
    fn the_unit_holding_up_the_longest_test_goes_first() {
        let run = Fx::new(&[
            ("a", &["U-002"], &[]),
            ("b", &["U-001"], &["a"]),
            ("c", &["U-001"], &[]),
        ])
        .seconds("b", 300)
        .seconds("c", 200)
        .workers(1)
        .start();
        // a's unit holds up b's 300 s pass, which outranks c's 200 s
        assert_eq!(run.log(), ["session a:U-002 generate 1"]);
    }

    #[test]
    fn repairs_are_dispatched_ahead_of_generation() {
        let mut run = Fx::new(&[A, ("b", &["U-001", "U-002"], &[])])
            .seconds("a", 100)
            .workers(1)
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.answer_line("session a:U-001 generate 1");
        assert_eq!(run.waiting(), ["test a 1", "session b:U-001 generate 1"]);
        run.answer_line("test a 1");
        run.answer_line("session b:U-001 generate 1");
        assert_eq!(run.waiting(), ["session a repair 1"]);
        let (end, _, log) = run.end();
        assert_eq!(
            log,
            [
                "session a:U-001 generate 1",
                "test a 1",
                "session b:U-001 generate 1",
                "session a repair 1",
                "test a 2",
                "session b:U-002 generate 1",
                "publish a",
                "test b 1",
                "publish b"
            ]
        );
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn units_the_work_branch_supplies_get_no_session_and_are_published() {
        let run = Fx::new(&[CALC]).carried("calc:U-001").start();
        assert_eq!(run.log(), ["session calc:U-002 generate 1"]);
        let (end, _, log) = run.end();
        let publish = log.iter().position(|l| l == "publish calc").unwrap();
        assert_eq!(log[1], "test calc 1");
        assert!(publish > 1);
        assert_eq!(end.state, RunState::Complete);
        assert_eq!(end.report.figures.first_pass.generated_units, 1);
    }

    #[test]
    fn a_supplied_unit_is_published_as_generated_or_as_fixed_by_hand() {
        let mut run = Fx::new(&[CALC])
            .carried("calc:U-001")
            .hand_fixed("calc:U-002")
            .start();
        assert_eq!(run.log(), ["test calc 1"]);
        run.drain();
        let publish = run.made("publish calc");
        let publish = publish_input(&publish[0]);
        assert_eq!(publish.generated, ["U-001"]);
        assert_eq!(publish.hand_fixed, ["U-002"]);
        assert!(publish.repaired.is_empty());
        let (end, events, _) = run.finish();
        assert_eq!(end.state, RunState::Complete);
        assert!(
            events.iter().any(
                |e| matches!(e, Event::Published { hand_fixed, .. } if hand_fixed == &["U-002"])
            )
        );
    }

    // ---- tests and publishes ----------------------------------------------

    #[test]
    fn an_sdd_is_tested_once_after_its_own_and_its_upstream_units_landed() {
        let mut run = Fx::new(&[
            ("a", &["U-001", "U-002"], &[]),
            ("b", &["U-001", "U-002"], &["a"]),
        ])
        .start();
        assert_eq!(run.waiting().len(), 4);
        run.answer_line("session b:U-001 generate 1");
        run.answer_line("session b:U-002 generate 1");
        run.answer_line("session a:U-001 generate 1");
        assert!(run.waiting().iter().all(|c| c.starts_with("session")));
        run.answer_line("session a:U-002 generate 1");
        assert_eq!(run.waiting(), ["test a 1", "test b 1"]);
        // b passes first, and waits for a to be published
        run.answer_line("test b 1");
        assert!(run.waiting().iter().all(|c| !c.starts_with("publish")));
        run.answer_line("test a 1");
        assert_eq!(run.waiting(), ["publish a"]);
        let (end, events, log) = run.end();
        assert_eq!(
            &log[4..],
            ["test a 1", "test b 1", "publish a", "publish b"]
        );
        let landed = events
            .iter()
            .rposition(|e| matches!(e, Event::Landed { .. }))
            .unwrap();
        let tested = events
            .iter()
            .position(|e| matches!(e, Event::TestStarted { .. }))
            .unwrap();
        assert!(landed < tested);
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_failing_pass_waits_for_its_upstream_to_pass_then_is_acted_on() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("b", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain_sessions();
        assert_eq!(run.waiting(), ["test a 1", "test b 1"]);
        run.answer_line("test b 1");
        assert_eq!(
            run.position(|e| matches!(e, Event::Attributed { .. })),
            None
        );
        assert_eq!(run.last_snapshot().sdds["b"].phase, Phase::Waiting);
        run.answer_line("test a 1");
        assert_eq!(run.waiting(), ["publish a", "session b repair 1"]);
        let a_passed = run
            .position(|e| matches!(e, Event::TestFinished { sdd, .. } if sdd == "a"))
            .unwrap();
        let attributed = run
            .position(|e| matches!(e, Event::Attributed { .. }))
            .unwrap();
        assert!(a_passed < attributed);
        let (end, events, _) = run.end();
        let a = events.iter().position(|e| is_published(e, "a")).unwrap();
        let b = events.iter().position(|e| is_published(e, "b")).unwrap();
        assert!(a < b);
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_set_aside_pass_is_dropped_when_an_upstream_repair_moves_its_key() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .pass("b", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain_sessions();
        run.answer_line("test b 1");
        run.answer_line("test a 1");
        assert_eq!(run.waiting(), ["session a repair 1"]);
        run.answer_line("session a repair 1");
        assert_eq!(run.waiting(), ["test a 2", "test b 2"]);
        let (end, events, _) = run.end();
        let b_attributed = events
            .iter()
            .any(|e| matches!(e, Event::Attributed { sdd, .. } if sdd == "b"));
        assert!(!b_attributed, "b's failure was never acted on");
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_running_pass_is_cancelled_when_a_repair_lands_upstream() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain_sessions();
        let b_pass = run.take("test b 1");
        run.answer_line("test a 1");
        // the repair's reach is known only when it lands
        assert!(!b_pass.cancelled());
        run.answer_line("session a repair 1");
        assert!(b_pass.cancelled());
        run.answer(b_pass);
        let cancelled = run.position(
            |e| matches!(e, Event::TestFinished { sdd, cancelled: true, .. } if sdd == "b"),
        );
        assert!(cancelled.is_some());
        let (end, _, log) = run.end();
        assert!(log.contains(&"test b 2".to_string()));
        let report = end.report.render();
        assert!(
            report.contains("a      published  a-1  generated 1 · repaired 1 · 2 test passes"),
            "{report}"
        );
        assert!(
            report.contains("b      published  b-1  generated 1 · 1 test pass\n"),
            "{report}"
        );
        assert_eq!(end.report.figures.first_pass.tested, 2);
        assert_eq!(end.report.figures.first_pass.passed_first, 1);
    }

    // ---- repair -----------------------------------------------------------

    #[test]
    fn a_failing_sdd_gets_one_repair_session_that_reads_the_whole_failure() {
        let mut run = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"]), suite()])
            .start();
        run.drain();
        let repair = run.made("session calc repair 1");
        let publish = run.made("publish calc");
        let (end, events, log) = run.finish();
        assert_eq!(
            log,
            [
                "session calc:U-001 generate 1",
                "session calc:U-002 generate 1",
                "test calc 1",
                "session calc repair 1",
                "test calc 2",
                "publish calc"
            ]
        );
        // one session for both failing steps, with every step and its lead
        let input = session_input(&repair[0]);
        assert_eq!(input.subject, Subject::Sdd("calc".into()));
        assert_eq!(input.role, Role::Repair);
        let r = repair_input(&repair[0]);
        let steps: Vec<(&str, &str)> = r
            .steps
            .iter()
            .map(|s| (s.command.as_str(), s.tail.as_str()))
            .collect();
        assert_eq!(
            steps,
            [(ROW, "AssertionError"), ("pytest -q", "AssertionError")]
        );
        assert_eq!(
            r.leads,
            [
                ("row-1".to_string(), vec![u("calc:U-001")]),
                ("test".to_string(), vec![])
            ]
        );
        assert_eq!((r.cycle, r.cycles), (1, 5));
        let earlier: Vec<&str> = r.earlier.iter().map(|a| a.subject.as_str()).collect();
        assert_eq!(earlier, ["calc:U-001", "calc:U-002"]);
        assert_eq!(r.hint, None);
        let publish = publish_input(&publish[0]);
        assert_eq!(publish.generated, ["U-001", "U-002"]);
        assert_eq!(publish.repaired, ["U-001"]);
        assert_eq!(publish.pass, Some(("calc@3".to_string(), 2)));
        assert_eq!(publish.commit, "h3", "the tree that passed");
        assert!(publish.code);
        // the repair's landing names no unit: it is the SDD's
        assert!(events.iter().any(|e| matches!(e,
            Event::Landed { sdd, unit, role: Role::Repair, files: 1, .. } if sdd == "calc" && unit.is_empty())));
        let report = end.report.render();
        assert!(report.starts_with("Complete.\n"), "{report}");
        assert!(report.contains(
            "failures    2: 1 placed by path, 1 unplaced · 0 across units · repairs that fixed their failure: 1 of 1"
        ), "{report}");
        assert!(
            report.contains("sessions    3: 2 generate, 1 repair"),
            "{report}"
        );
        assert!(report.contains(
            "first pass  0 of 1 tested SDDs passed their first test pass · 1 of 2 generated units needed no repair"
        ), "{report}");
        assert!(report.contains("1 repair cycle"), "{report}");
        assert_eq!(end.exit, 0);
    }

    #[test]
    fn a_second_repair_hears_the_first_and_its_place_in_the_budget() {
        let mut run = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .pass("calc", 2, vec![row(ROW, &["U-001"])])
            .start();
        run.drain();
        let second = run.made("session calc repair 2");
        let r = repair_input(&second[0]);
        assert_eq!((r.cycle, r.cycles), (2, 5));
        let last = r.earlier.last().unwrap();
        assert_eq!(
            (last.subject.as_str(), last.role.as_str(), last.n),
            ("calc", "repair", 1)
        );
        assert_eq!(last.landed, ["src/calc/U-001.py"]);
        let (end, ..) = run.finish();
        assert_eq!(end.report.figures.repair_cycles, 2);
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn several_failing_sdds_get_their_repairs_side_by_side() {
        let mut run = Fx::new(&[A, ("c", &["U-001"], &[])])
            .pass("a", 1, vec![suite()])
            .pass("c", 1, vec![suite()])
            .start();
        run.drain_sessions();
        run.answer_line("test a 1");
        run.answer_line("test c 1");
        assert_eq!(run.waiting(), ["session a repair 1", "session c repair 1"]);
        let (end, ..) = run.end();
        assert_eq!(end.state, RunState::Complete);
        assert_eq!(end.report.figures.sessions.repair, 2);
    }

    #[test]
    fn a_landing_upstream_reopens_the_published_upstream_and_its_downstream() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("b", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .session("b", 1, Sess::changes(&["a:U-001"]))
            .start();
        run.drain_sessions();
        run.answer_line("test a 1");
        run.answer_line("publish a");
        assert_eq!(run.last_snapshot().sdds["a"].phase, Phase::Published);
        run.answer_line("test b 1");
        assert_eq!(run.waiting(), ["session b repair 1"]);
        let r = repair_input(&run.made("session b repair 1")[0]).clone();
        assert_eq!(r.leads, [("test".to_string(), vec![u("a:U-001")])]);
        // nothing is reopened before the landing
        assert_eq!(run.last_snapshot().sdds["a"].phase, Phase::Published);
        run.answer_line("session b repair 1");
        assert_eq!(run.waiting(), ["test a 2", "test b 2"]);
        let (end, events, log) = run.end();
        assert_eq!(
            &log[log.len() - 5..],
            [
                "session b repair 1",
                "test a 2",
                "test b 2",
                "publish a",
                "publish b"
            ]
        );
        assert!(events.iter().any(|e| matches!(e,
            Event::Attributed { sdd, units, across_units: false, .. }
            if sdd == "b" && units == &["a:U-001"])));
        let report = end.report.render();
        assert!(
            report.contains("a      published  a-2  generated 1 · repaired 1 · 2 test passes"),
            "{report}"
        );
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_clean_upstream_is_reopened_by_a_downstream_repair() {
        let mut run = Fx::new(&[A, B_ON_A])
            .clean("a")
            .pass("b", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .session("b", 1, Sess::changes(&["a:U-001"]))
            .start();
        assert_eq!(run.log(), ["session b:U-001 generate 1"]);
        run.drain();
        let (end, _, log) = run.finish();
        assert_eq!(
            log,
            [
                "session b:U-001 generate 1",
                "test b 1",
                "session b repair 1",
                "test a 1",
                "test b 2",
                "publish a",
                "publish b"
            ]
        );
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_conflict_does_not_overwrite_the_other_landing_and_its_sdd_is_tested_again() {
        let conflicted = Sess {
            changed: false,
            conflicts: strings(&["src/a/U-001.py"]),
            ..Sess::changes(&["a:U-001"])
        };
        let mut run = Fx::new(&[A, B_ON_A, C_ON_A])
            .pass("b", 1, vec![suite()])
            .pass("c", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .place("c", "test", &["a:U-001"])
            .session("b", 1, Sess::changes(&["a:U-001"]))
            .session("c", 1, conflicted)
            .start();
        run.drain_sessions();
        run.answer_line("test a 1");
        run.answer_line("test b 1");
        run.answer_line("test c 1");
        assert!(run.waiting().contains(&"session b repair 1".to_string()));
        assert!(run.waiting().contains(&"session c repair 1".to_string()));
        run.answer_line("session b repair 1");
        run.answer_line("session c repair 1");
        run.drain();
        // b's repair landed in a while a's first publish was in flight: a is
        // tested and published again, naming the repair
        let publishes = run.made("publish a");
        assert_eq!(publishes.len(), 2);
        assert_eq!(publish_input(&publishes[0]).repaired, Vec::<String>::new());
        assert_eq!(publish_input(&publishes[1]).repaired, ["U-001"]);
        let (end, events, log) = run.finish();
        // c's paths conflicted with b's landing: nothing of c's landed, and
        // c is tested again on b's fix instead of being blocked
        assert!(events.iter().any(|e| matches!(e,
            Event::Landed { sdd, conflicts, files: 0, .. }
            if sdd == "c" && conflicts == &["src/a/U-001.py"])));
        assert!(log.contains(&"test c 2".to_string()));
        assert_eq!(end.state, RunState::Complete, "{}", end.report.render());
    }

    #[test]
    fn the_budget_blocks_the_sdd_with_its_bundle() {
        let mut run = Fx::new(&[CALC])
            .cycles(1)
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .pass("calc", 2, vec![row(ROW, &["U-001"])])
            .start();
        run.drain();
        let bundles = run.bundles();
        let snapshot = run.last_snapshot();
        let (end, _, log) = run.finish();
        assert_eq!(log.iter().filter(|l| l.starts_with("test")).count(), 2);
        let cause = "repair budget spent after 2 test passes: row `pytest tests/test_x.py`";
        let report = end.report.render();
        assert!(
            report.contains(&format!(
                "calc   blocked    {cause} · leads U-001 · .vitrify/runs/run-test/handoff/calc.md"
            )),
            "{report}"
        );
        assert!(report.contains("1 repair cycle"));
        assert_eq!(end.report.figures.failures.repairs, 1);
        assert_eq!(end.report.figures.failures.repairs_fixed, 0);
        assert_eq!(end.report.figures.failures.total, 2, "every failure counts");
        // one bundle, of the last failing pass, with every session of its scope
        assert_eq!(bundles.len(), 1);
        let b = &bundles[0];
        assert_eq!(
            (b.sdd.as_str(), b.job.as_str(), b.cause.as_str()),
            ("calc", "run-test", cause)
        );
        assert_eq!(b.pass, 2);
        assert_eq!(b.steps.len(), 1);
        assert_eq!(b.steps[0].command, ROW);
        assert_eq!(b.leads[0].units, ["calc:U-001"]);
        let sessions: Vec<&str> = b.sessions.iter().map(|a| a.subject.as_str()).collect();
        assert_eq!(sessions, ["calc:U-001", "calc:U-002", "calc"]);
        assert_eq!(b.next, handoff::next_steps("calc"));
        assert_eq!(
            snapshot.handoff["calc"],
            ".vitrify/runs/run-test/handoff/calc.md"
        );
    }

    #[test]
    fn a_handoff_run_blocks_a_failing_sdd_with_its_bundle_and_no_session() {
        let mut run = Fx::new(&[A, B_ON_A, ("c", &["U-001"], &[])])
            .handoff()
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain();
        let bundles = run.bundles();
        let (end, _, log) = run.finish();
        assert!(!log.iter().any(|l| l.contains(" repair ")), "{log:?}");
        let report = end.report.render();
        assert!(report.contains(
            "a      blocked    handed off: row `pytest tests/test_x.py` · leads U-001 · .vitrify/runs/run-test/handoff/a.md"
        ), "{report}");
        assert!(
            report.contains("b      blocked    upstream a is blocked"),
            "{report}"
        );
        assert!(report.contains("c      published"), "{report}");
        assert_eq!((end.state, end.exit), (RunState::Blocked, 2));
        assert_eq!(end.report.mode, "handoff");
        assert_eq!(end.report.figures.failures.total, 1);
        assert_eq!(bundles.len(), 1);
        let scope: Vec<&str> = bundles[0].scope.iter().map(|s| s.unit.as_str()).collect();
        assert_eq!(scope, ["a:U-001"]);
    }

    #[test]
    fn a_handoff_bundle_names_the_upstream_scope() {
        let mut run = Fx::new(&[A, B_ON_A])
            .handoff()
            .pass("b", 1, vec![suite()])
            .start();
        run.drain();
        let bundles = run.bundles();
        assert_eq!(bundles.len(), 1);
        let scope: Vec<&str> = bundles[0].scope.iter().map(|s| s.unit.as_str()).collect();
        assert_eq!(scope, ["a:U-001", "b:U-001"]);
        let sessions: Vec<&str> = bundles[0]
            .sessions
            .iter()
            .map(|a| a.subject.as_str())
            .collect();
        assert_eq!(sessions, ["a:U-001", "b:U-001"]);
        let (end, ..) = run.finish();
        let report = end.report.render();
        // an unplaced failure has no leads
        assert!(
            report.contains("b      blocked    handed off: test `pytest -q` · .vitrify/runs/run-test/handoff/b.md\n"),
            "{report}"
        );
    }

    #[test]
    fn repairs_that_change_nothing_block_the_sdd() {
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::noop())
            .start()
            .end();
        let report = end.report.render();
        assert!(
            report.contains("blocked    repairs changed nothing: row `pytest tests/test_x.py`"),
            "{report}"
        );
        assert_eq!(end.exit, 2);
    }

    #[test]
    fn a_landing_that_still_needs_code_blocks_the_unit_instead_of_looping() {
        let stays = Sess {
            stays: true,
            ..Sess::done()
        };
        let (end, events, log) = Fx::new(&[CALC])
            .session("calc:U-001", 1, stays)
            .start()
            .end();
        let sessions = log
            .iter()
            .filter(|l| l.starts_with("session calc:U-001"))
            .count();
        assert_eq!(sessions, 1);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Blocked { unit: Some(u), cause, .. }
            if u == "U-001" && cause.starts_with("still needs code after its session landed")))
        );
        assert_eq!(end.state, RunState::Blocked);
    }

    #[test]
    fn a_repair_without_a_report_is_retried_once_then_blocks_the_sdd() {
        let mut run = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::silent(1000))
            .session("calc", 2, Sess::silent(1000))
            .start();
        run.drain();
        // the retry hears why the first ended
        let retry = run.made("session calc repair 2");
        assert_eq!(
            session_input(&retry[0]).previous.as_deref(),
            Some("no report line")
        );
        let (end, events, _) = run.finish();
        let failed: Vec<(String, u32, bool)> = events
            .iter()
            .filter_map(|e| match e {
                Event::SessionFailed {
                    unit,
                    attempt,
                    retry,
                    ..
                } => Some((unit.clone(), *attempt, *retry)),
                _ => None,
            })
            .collect();
        assert_eq!(
            failed,
            [(String::new(), 1, true), (String::new(), 2, false)]
        );
        let report = end.report.render();
        assert!(
            report.contains(
                "blocked    repair session failed twice: no report line · log sessions/calc-repair-2.out"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_repair_that_names_its_environment_or_a_fix_elsewhere_blocks_the_sdd() {
        let cause = SessionEnd::Environment {
            cause: "port 5432 is taken".into(),
        };
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::ends(cause))
            .start()
            .end();
        assert!(
            end.report
                .render()
                .contains("blocked    port 5432 is taken · leads U-001")
        );
        let elsewhere = SessionEnd::Elsewhere {
            cause: "the fixture in tests/conftest.py is wrong".into(),
        };
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::ends(elsewhere))
            .start()
            .end();
        assert!(end.report.render().contains(
            "blocked    the fix lies outside what a repair may change: the fixture in tests/conftest.py is wrong"
        ));
    }

    #[test]
    fn a_rate_limited_repair_backs_off_and_runs_again() {
        let mut run = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::rate_limited())
            .start();
        run.drain();
        assert!(!run.s().done());
        assert!(run.waiting().is_empty());
        assert!(run.events().iter().any(|e| matches!(e,
            Event::SessionFailed { sdd, unit, retry: true, retry_after: Some(30), .. }
            if sdd == "calc" && unit.is_empty())));
        run.world.tick(30_000);
        run.handle(Msg::Tick);
        assert_eq!(run.waiting(), ["session calc repair 2"]);
        let (end, ..) = run.end();
        assert_eq!(end.state, RunState::Complete);
    }

    // ---- questions --------------------------------------------------------

    #[test]
    fn a_generate_question_parks_the_unit_and_rides_the_code_publish() {
        let mut run = Fx::new(&[CALC])
            .session("calc:U-002", 1, Sess::ask("Which base?"))
            .start();
        run.drain();
        let publish = run.made("publish calc");
        let test = run.made("test calc 1");
        let Call::Test(_, test, _) = &test[0] else {
            unreachable!()
        };
        assert_eq!(
            test.dirty,
            BTreeSet::from(["U-001".to_string()]),
            "not the parked unit"
        );
        let (end, events, log) = run.finish();
        assert_eq!(&log[2..], ["test calc 1", "publish calc"]);
        let publish = publish_input(&publish[0]);
        assert_eq!(
            publish.questions,
            [("U-002".to_string(), "Which base?".to_string())]
        );
        assert_eq!(publish.generated, ["U-001"]);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Blocked { unit: Some(unit), .. } if unit == "U-002"))
        );
        assert_eq!((end.state, end.exit), (RunState::Blocked, 2));
        let report = end.report.render();
        assert!(
            report.contains("calc   published  calc-1  generated 1 · 1 test pass\n"),
            "{report}"
        );
        assert!(
            report.contains("note   calc U-002 asks Q-001: \"Which base?\"\n"),
            "{report}"
        );
    }

    #[test]
    fn a_blocked_sdds_questions_get_a_questions_only_publish() {
        let (end, _, log) = Fx::new(&[CALC])
            .session("calc:U-002", 1, Sess::ask("Which base?"))
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc", 1, Sess::noop())
            .start()
            .end();
        assert_eq!(log.last().unwrap(), "publish calc questions");
        assert!(!log.contains(&"publish calc".to_string()));
        let report = end.report.render();
        assert!(
            report.contains("calc   blocked    repairs changed nothing"),
            "{report}"
        );
        assert!(
            report.contains("note   calc U-002 asks Q-001: \"Which base?\""),
            "{report}"
        );
    }

    #[test]
    fn a_repair_question_parks_the_unit_it_names_and_blocks_the_failing_sdd() {
        let (end, events, log) = Fx::new(&[A, B_ON_A])
            .pass("b", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .session("b", 1, Sess::asks(&[("a:U-001", "Is zero a valid id?")]))
            .start()
            .end();
        assert!(events.iter().any(|e| matches!(e,
            Event::Blocked { sdd, unit: Some(unit), .. } if sdd == "a" && unit == "U-001")));
        // a was published before; its question gets a questions-only publish
        assert_eq!(log.last().unwrap(), "publish a questions");
        let report = end.report.render();
        assert!(
            report.contains(
                "b      blocked    a:U-001 asks Q-001: \"Is zero a valid id?\" · leads a:U-001 · .vitrify/runs/run-test/handoff/b.md"
            ),
            "{report}"
        );
        assert!(report.contains("a      published"), "{report}");
    }

    // ---- sessions that fail -----------------------------------------------

    #[test]
    fn a_unit_without_code_holds_its_sdd_back_from_testing() {
        let (end, events, log) = Fx::new(&[("calc", &["U-001", "U-002", "U-003"], &[])])
            .workers(1)
            .session("calc:U-001", 1, Sess::silent(1000))
            .session("calc:U-001", 2, Sess::silent(1000))
            .start()
            .end();
        assert_eq!(
            log,
            [
                "session calc:U-001 generate 1",
                "session calc:U-001 generate 2",
                "session calc:U-002 generate 1",
                "session calc:U-003 generate 1",
            ],
            "the SDD is not tested without U-001's code"
        );
        let failed: Vec<(u32, bool)> = events
            .iter()
            .filter_map(|e| match e {
                Event::SessionFailed { attempt, retry, .. } => Some((*attempt, *retry)),
                _ => None,
            })
            .collect();
        assert_eq!(failed, [(1, true), (2, false)]);
        let report = end.report.render();
        assert!(report.contains(
            "calc   blocked    U-001 has no code: session failed twice: no report line · log sessions/calc-U-001-2.out\n"
        ), "{report}");
        assert_eq!(
            (end.state, end.exit, end.error),
            (RunState::Blocked, 2, None)
        );
    }

    #[test]
    fn a_unit_whose_session_names_its_environment_holds_its_sdd_back() {
        let cause = SessionEnd::Environment {
            cause: "no python3 on PATH".into(),
        };
        let (end, _, log) = Fx::new(&[CALC])
            .session("calc:U-002", 1, Sess::ends(cause))
            .start()
            .end();
        assert!(!log.iter().any(|l| l.starts_with("test")), "{log:?}");
        assert!(
            end.report
                .render()
                .contains("calc   blocked    U-002 has no code: no python3 on PATH")
        );
    }

    #[test]
    fn three_quick_sessions_without_a_report_stop_the_run() {
        let units: &[&str] = &["U-001", "U-002", "U-003", "U-004"];
        let mut fx = Fx::new(&[("calc", units, &[])]);
        for unit in units {
            for n in 1..=2 {
                fx = fx.session(&format!("calc:{unit}"), n, Sess::silent(100));
            }
        }
        let (end, events, _) = fx.start().end();
        assert_eq!((end.state, end.exit), (RunState::Failed, 1));
        assert_eq!(
            end.error.as_deref(),
            Some("error: the harness fails: Please run /login → vitrify probe")
        );
        assert!(end.report.render().starts_with("Failed.\n"));
        let third_failure = events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Event::SessionFailed { .. }))
            .nth(2)
            .unwrap()
            .0;
        let last_dispatch = events
            .iter()
            .rposition(|e| matches!(e, Event::Dispatched { .. }))
            .unwrap();
        assert!(
            last_dispatch < third_failure,
            "nothing is dispatched after the stop"
        );
    }

    #[test]
    fn rate_limited_sessions_back_off_and_do_not_stop_the_run() {
        let units: &[&str] = &["U-001", "U-002", "U-003"];
        let mut fx = Fx::new(&[("calc", units, &[])]);
        for unit in units {
            fx = fx.session(&format!("calc:{unit}"), 1, Sess::rate_limited());
        }
        // U-001 is limited twice: its back-off doubles
        fx = fx.session("calc:U-001", 2, Sess::rate_limited());
        let mut run = fx.start();
        run.drain();
        // all three wait out a back-off: the run neither stops nor ends
        assert!(!run.s().done());
        assert!(run.waiting().is_empty());
        let backoff = |run: &Run| -> Vec<(String, Option<u64>, bool)> {
            run.events()
                .iter()
                .filter_map(|e| match e {
                    Event::SessionFailed {
                        unit,
                        retry_after,
                        retry,
                        ..
                    } => Some((unit.clone(), *retry_after, *retry)),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            backoff(&run),
            [
                ("U-001".to_string(), Some(30), true),
                ("U-002".to_string(), Some(30), true),
                ("U-003".to_string(), Some(30), true),
            ]
        );
        // not before its back-off has passed
        run.world.tick(20_000);
        run.handle(Msg::Tick);
        assert!(run.waiting().is_empty());
        run.world.tick(10_000);
        run.handle(Msg::Tick);
        assert_eq!(
            run.waiting(),
            [
                "session calc:U-001 generate 2",
                "session calc:U-002 generate 2",
                "session calc:U-003 generate 2"
            ]
        );
        run.drain();
        assert_eq!(backoff(&run)[3], ("U-001".to_string(), Some(60), true));
        run.world.tick(60_000);
        run.handle(Msg::Tick);
        let (end, events, _) = run.end();
        assert_eq!((end.state, end.error), (RunState::Complete, None));
        // a transient error is no attempt: U-001's third session still had
        // its retry, and nothing was blocked
        assert!(!events.iter().any(|e| matches!(e, Event::Blocked { .. })));
    }

    #[test]
    fn slow_sessions_without_a_report_do_not_stop_the_run() {
        let units: &[&str] = &["U-001", "U-002", "U-003"];
        let mut fx = Fx::new(&[("calc", units, &[])]);
        for unit in units {
            for n in 1..=2 {
                fx = fx.session(&format!("calc:{unit}"), n, Sess::silent(61_000));
            }
        }
        let (end, ..) = fx.start().end();
        assert_eq!((end.state, end.error), (RunState::Blocked, None));
    }

    #[test]
    fn a_session_error_fails_the_run_and_cancels_the_rest() {
        let mut run = Fx::new(&[CALC])
            .session(
                "calc:U-001",
                1,
                Sess::fails("cannot add the worktree", false),
            )
            .start();
        run.answer_line("session calc:U-001 generate 1");
        let other = run.take("session calc:U-002 generate 1");
        assert!(other.cancelled());
        run.answer(other);
        let (end, ..) = run.finish();
        assert_eq!((end.state, end.exit), (RunState::Failed, 1));
        assert_eq!(
            end.error.as_deref(),
            Some(
                "error: the generate session of calc:U-001 failed: cannot add the worktree → fix the cause, then vitrify run again"
            )
        );
    }

    #[test]
    fn an_error_while_a_signal_is_pending_is_the_interrupt() {
        let (end, ..) = Fx::new(&[CALC])
            .session("calc:U-001", 1, Sess::fails("killed", true))
            .start()
            .end();
        assert_eq!(
            (end.state, end.exit, end.error),
            (RunState::Interrupted, 130, None)
        );
    }

    // ---- signals ----------------------------------------------------------

    #[test]
    fn a_signal_cancels_every_job_and_ends_the_run_interrupted() {
        let mut run = Fx::new(&[A, ("b", &["U-001", "U-002"], &[])])
            .seconds("a", 10)
            .workers(2)
            .start();
        run.answer_line("session a:U-001 generate 1");
        assert_eq!(
            run.waiting(),
            [
                "session b:U-001 generate 1",
                "test a 1",
                "session b:U-002 generate 1"
            ]
        );
        let before = run.log().len();
        run.handle(Msg::Signal(crate::engine::signals::SIGINT));
        assert!(run.calls.borrow().iter().all(Call::cancelled));
        let (end, events, log) = run.end();
        assert_eq!(log.len(), before, "nothing is dispatched after the signal");
        assert_eq!((end.state, end.exit), (RunState::Interrupted, 130));
        assert!(events.iter().any(|e| matches!(
            e,
            Event::TestFinished {
                cancelled: true,
                ..
            }
        )));
        let report = end.report.render();
        assert!(report.starts_with("Interrupted.\n"), "{report}");
        assert!(report.contains("a      blocked    interrupted"), "{report}");
    }

    #[test]
    fn a_publish_in_flight_runs_to_its_end_after_a_signal() {
        let mut run = Fx::new(&[("calc", &["U-001"], &[])]).start();
        run.answer_line("session calc:U-001 generate 1");
        run.answer_line("test calc 1");
        assert_eq!(run.waiting(), ["publish calc"]);
        run.handle(Msg::Signal(crate::engine::signals::SIGTERM));
        assert!(!run.s().done());
        let (end, events, _) = run.end();
        assert!(events.iter().any(|e| is_published(e, "calc")));
        assert_eq!(end.state, RunState::Interrupted);
        assert!(end.report.render().contains("calc   published  calc-1"));
    }

    #[test]
    fn a_stopping_run_waits_thirty_seconds_for_its_jobs() {
        let mut run = Fx::new(&[("calc", &["U-001"], &[])]).start();
        run.handle(Msg::Group {
            job: 1,
            pgid: 4242,
            label: "generate calc:U-001".into(),
            alive: true,
        });
        run.handle(Msg::Signal(crate::engine::signals::SIGINT));
        run.world.tick(29_000);
        run.handle(Msg::Tick);
        assert!(!run.s().done());
        run.world.tick(2_000);
        run.handle(Msg::Tick);
        let (end, ..) = run.finish();
        assert_eq!(end.state, RunState::Interrupted);
        assert_eq!(
            end.groups,
            [ProcessGroup {
                pgid: 4242,
                label: "generate calc:U-001".into()
            }]
        );
    }

    // ---- mainline moved -----------------------------------------------------

    #[test]
    fn a_publish_that_must_retest_tests_again_then_publishes() {
        let (end, events, log) = Fx::new(&[("calc", &["U-001"], &[])])
            .publish("calc", 1, Pub::Retest(Vec::new()))
            .start()
            .end();
        assert_eq!(
            log,
            [
                "session calc:U-001 generate 1",
                "test calc 1",
                "publish calc",
                "test calc 2",
                "publish calc"
            ]
        );
        assert_eq!(events.iter().filter(|e| is_published(e, "calc")).count(), 1);
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_merge_that_changes_a_spec_regenerates_its_unit() {
        let (end, _, log) = Fx::new(&[("calc", &["U-001"], &[])])
            .publish("calc", 1, Pub::Retest(vec![u("calc:U-001")]))
            .start()
            .end();
        assert_eq!(
            &log[2..],
            [
                "publish calc",
                "session calc:U-001 generate 2",
                "test calc 2",
                "publish calc"
            ]
        );
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_blocked_publish_blocks_the_sdd() {
        let cause = "mainline changed generated files: src/U-001.py";
        let (end, ..) = Fx::new(&[("calc", &["U-001"], &[])])
            .publish("calc", 1, Pub::Blocked(cause.into()))
            .start()
            .end();
        assert!(end.report.render().contains(cause));
        assert_eq!(end.exit, 2);
    }

    // ---- the end ----------------------------------------------------------

    #[test]
    fn a_run_with_nothing_to_do_dispatches_nothing_and_is_complete() {
        let mut run = Fx::new(&[CALC]).clean("calc").start();
        assert!(run.log().is_empty());
        assert!(run.s().done());
        let (end, ..) = run.finish();
        assert_eq!((end.state, end.exit), (RunState::Complete, 0));
        assert!(end.report.render().contains("calc   clean\n"));
    }

    #[test]
    fn a_lint_blocked_sdd_builds_nothing_and_the_run_is_blocked() {
        let mut run = Fx::new(&[A, B_ON_A, ("c", &["U-001"], &[])])
            .blocked("a", "lint: U-001 owns nothing")
            .blocked("b", "upstream a is blocked")
            .start();
        run.drain();
        assert!(run.bundles().is_empty(), "no failing pass, no bundle");
        let (end, _, log) = run.finish();
        assert_eq!(log, ["session c:U-001 generate 1", "test c 1", "publish c"]);
        let report = end.report.render();
        assert!(
            report.contains("a      blocked    lint: U-001 owns nothing\n"),
            "{report}"
        );
        assert!(
            report.contains("b      blocked    upstream a is blocked"),
            "{report}"
        );
        assert!(report.contains("c      published"), "{report}");
        assert_eq!((end.state, end.exit), (RunState::Blocked, 2));
    }

    #[test]
    fn downstream_of_an_sdd_blocked_in_the_run_lands_but_is_not_tested() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .session("a", 1, Sess::noop())
            .start();
        let b = run.take("session b:U-001 generate 1");
        run.drain();
        assert_eq!(run.last_snapshot().sdds["a"].phase, Phase::Blocked);
        run.answer(b);
        let (end, events, log) = run.finish();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Landed { sdd, .. } if sdd == "b"))
        );
        assert!(!log.iter().any(|l| l.starts_with("test b")));
        let report = end.report.render();
        assert!(
            report.contains("b      blocked    upstream a is blocked"),
            "{report}"
        );
    }

    #[test]
    fn the_snapshot_follows_the_run_and_is_written_only_when_it_changes() {
        let mut run = Fx::new(&[("calc", &["U-001"], &[])])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .start();
        let first = run.last_snapshot();
        assert_eq!(first.sdds["calc"].phase, Phase::Generating);
        assert_eq!(first.sessions.len(), 1);
        assert_eq!(
            (first.sessions[0].unit.as_str(), first.sessions[0].attempt),
            ("U-001", 1)
        );
        assert_eq!(first.mode, "repair");
        let writes = run.rec.snapshots.borrow().len();
        run.handle(Msg::Tick);
        assert_eq!(run.rec.snapshots.borrow().len(), writes);
        run.answer_line("session calc:U-001 generate 1");
        let testing = run.last_snapshot();
        assert_eq!(testing.sdds["calc"].phase, Phase::Testing);
        assert!(testing.sessions.is_empty());
        run.answer_line("test calc 1");
        let repairing = run.last_snapshot();
        assert_eq!(repairing.sdds["calc"].phase, Phase::Repairing);
        assert_eq!(repairing.sdds["calc"].passes, 1);
        assert_eq!(repairing.failing.len(), 1);
        assert_eq!(repairing.failing[0].command, ROW);
        // the SDD's repair session names no unit
        assert_eq!(repairing.sessions.len(), 1);
        assert_eq!(
            (
                repairing.sessions[0].sdd.as_str(),
                repairing.sessions[0].unit.as_str(),
                repairing.sessions[0].role
            ),
            ("calc", "", Role::Repair)
        );
        run.drain();
        let last = run.last_snapshot();
        assert_eq!(last.sdds["calc"].phase, Phase::Published);
        assert!(last.failing.is_empty());
    }

    #[test]
    fn the_report_carries_every_figure() {
        let flaky = StepRecord {
            flaky: true,
            ..step(StepKind::Row, "row-1", "pytest tests/test_b.py", true)
        };
        let warning = "the primary checkout was left as it is: src/b.py is in the way";
        let (end, events, _) = Fx::new(&[("a", &["U-001", "U-002"], &[]), ("b", &["U-001"], &[])])
            .workers(3)
            .session(
                "a:U-001",
                1,
                Sess {
                    commands: strings(&["ls"]),
                    report: Some(Said {
                        decisions: strings(&["tokens in a list", "no cache"]),
                        problems: strings(&["tests/test_a.py imports a.cli, which no unit owns"]),
                        ..Said::default()
                    }),
                    ..Sess::done()
                },
            )
            .pass(
                "a",
                1,
                vec![row("pytest tests/test_a.py", &["U-001"]), suite()],
            )
            .place("a", "row-1", &["a:U-001", "a:U-002"])
            .session("a", 1, Sess::changes(&["a:U-001", "a:U-002"]))
            .pass("b", 1, vec![flaky])
            .publish("b", 1, Pub::Behind(warning.into()))
            .start()
            .end();
        // said when it happens, on the event, and again in the report
        let behind: Vec<Option<&str>> = events
            .iter()
            .filter_map(|e| match e {
                Event::Published { behind, .. } => Some(behind.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(behind, [Some(warning), None]);
        let f = &end.report.figures;
        assert_eq!(
            f.first_pass,
            FirstPass {
                tested: 2,
                passed_first: 1,
                generated_units: 3,
                needed_no_repair: 1
            }
        );
        assert_eq!(
            f.failures,
            Failures {
                total: 2,
                by_path: 1,
                unplaced: 1,
                across_units: 1,
                repairs_fixed: 1,
                repairs: 1
            }
        );
        assert_eq!(
            f.sessions,
            Sessions {
                total: 4,
                generate: 3,
                repair: 1,
                checks: 0,
                checks_refused: 0,
                checks_capped: 0,
                outside: 1
            }
        );
        assert_eq!(
            (f.wall_seconds, f.generate_seconds, f.test_seconds),
            (10, 3, 7)
        );
        assert_eq!(f.repair_cycles, 1);
        assert_eq!(
            end.report.render(),
            "Complete.
  a      published  a-1  generated 2 · repaired 2 · 2 test passes
  b      published  b-1  generated 1 · 1 test pass
  flaky  b row `pytest tests/test_b.py` failed beside others and passed alone
  note   the primary checkout was left as it is: src/b.py is in the way
  note   a U-001 problem: tests/test_a.py imports a.cli, which no unit owns
first pass  1 of 2 tested SDDs passed their first test pass · 1 of 3 generated units needed no repair
failures    2: 1 placed by path, 1 unplaced · 1 across units · repairs that fixed their failure: 1 of 1
sessions    4: 3 generate, 1 repair · checks 0 (0 refused, 0 capped) · commands outside vitrify check 1
reported    problems 1 · decisions 2 · questions 0
10s · generate 3s · test 7s · 1 repair cycle · $1.00
"
        );
    }

    // ---- the loop ---------------------------------------------------------

    /// Answers every call at once on the scheduler's channel.
    struct InstantExec {
        world: RefCell<World>,
        places: Places,
    }

    impl InstantExec {
        fn send(&self, call: Call, tx: Sender<Msg>) {
            for msg in self.world.borrow_mut().answer(call) {
                tx.send(msg).unwrap();
            }
        }
    }

    impl Exec for InstantExec {
        fn spawn_session(&self, job: JobId, i: SessionInput, c: Cancel, tx: Sender<Msg>) {
            self.send(Call::Session(job, i, c), tx);
        }
        fn spawn_test(&self, job: JobId, i: TestInput, c: Cancel, tx: Sender<Msg>) {
            self.send(Call::Test(job, i, c), tx);
        }
        fn spawn_publish(&self, job: JobId, i: PublishInput, tx: Sender<Msg>) {
            self.send(Call::Publish(job, i), tx);
        }
        fn attribute(
            &self,
            sdd: &str,
            _: &[Slug],
            r: &TestResult,
            _: &BTreeSet<UnitRef>,
        ) -> Attribution {
            place(&self.places, sdd, r)
        }
        fn scope_units(&self, scope: &[Slug]) -> Vec<ScopeUnit> {
            scope_units(scope)
        }
        fn now_ms(&self) -> u64 {
            self.world.borrow().clock.get()
        }
    }

    #[test]
    fn the_loop_drives_a_run_to_its_end() {
        let fx = Fx::new(&[CALC]).pass("calc", 1, vec![row(ROW, &["U-001"])]);
        let plan = fx.plan();
        let exec = InstantExec {
            world: RefCell::new(fx.world),
            places: fx.places,
        };
        let rec = VecRecords::default();
        let (tx, rx) = mpsc::channel();
        let end = run_loop(Sched::new(plan, fx.cfg, exec, rec.clone(), tx), rx);
        assert_eq!(end.state, RunState::Complete);
        assert_eq!(end.report.figures.failures.repairs_fixed, 1);
        assert!(rec.events.borrow().iter().any(|e| is_published(e, "calc")));
    }

    #[test]
    fn copy_progress_takes_only_the_schedulers_part() {
        let mut run = Fx::new(&[("calc", &["U-001"], &[])]).start();
        let ours = run.last_snapshot();
        let mut theirs = Snapshot {
            mainline: "main".into(),
            harness: "claude".into(),
            ..ours.clone()
        };
        theirs.sdds.clear();
        theirs.sessions.clear();
        copy_progress(&ours, &mut theirs);
        assert_eq!(theirs.sdds, ours.sdds);
        assert_eq!(theirs.sessions, ours.sessions);
        assert_eq!(
            (theirs.mainline.as_str(), theirs.harness.as_str()),
            ("main", "claude")
        );
        run.drain();
    }

    #[test]
    fn the_back_off_doubles_up_to_fifteen_minutes() {
        assert_eq!(backoff(0), 30_000);
        assert_eq!(backoff(1), 60_000);
        assert_eq!(backoff(4), 480_000);
        assert_eq!(backoff(5), 900_000);
        assert_eq!(backoff(40), 900_000);
    }
}
