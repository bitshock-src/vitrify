//! The scheduler: the one thread that makes every decision of a run. It reads
//! one channel of [`Msg`]s, keeps the state of every unit and every SDD,
//! dispatches sessions, test passes, judge calls and publishes through an
//! [`Exec`], and records what happens through [`Records`]: an event at each
//! transition, and the run's progress in the snapshot after each batch of
//! messages. It never calls git and never waits on anything but its channel.
//!
//! A unit is `Clean`, `Queued` for a session, `Running` one, `Landed`, or
//! `Blocked`. An SDD is `Idle` until it is due, `Testing`, then `Idle` again
//! with a pass, or with a failure that is `SetAside` until its upstream SDDs
//! pass and then `Repairing`; with a pass at its current key it is
//! `Publishing`, then `Published`; it may end `Clean` (nothing to do) or
//! `Blocked`. Each transition has one function below, and the predicates that
//! decide them are named (`due`, `passed_now`, `publishable`, …).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use super::events::{Event, Placed, now_utc};
use super::job::{
    Cancel, Evidence, Exec, ExecError, Follow, JobId, JudgeAction, JudgeInput, JudgeResult, Msg,
    Oid, Prio, PublishInput, PublishOut, Records, Role, RunPlan, SchedCfg, SessionEnd,
    SessionInput, SessionResult, Slug, StepKind, StepRecord, TestInput, TestResult, TreeFacts,
    UnitRef, Verdict,
};
use super::report::{
    Failures, Figures, FirstPass, Flaky, Outcome, Report, SddLine, Sessions,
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
/// flight and the failing steps. The rest is the recorder's.
pub fn copy_progress(from: &Snapshot, to: &mut Snapshot) {
    to.process_groups = from.process_groups.clone();
    to.sdds = from.sdds.clone();
    to.sessions = from.sessions.clone();
    to.failing = from.failing.clone();
}

#[derive(Debug, Clone, Default)]
enum UnitSt {
    /// Nothing to do: its code matches its spec, or it waits for its SDD.
    #[default]
    Clean,
    Queued {
        role: Role,
        evidence: Option<Evidence>,
    },
    Running,
    Landed,
    Blocked(String),
}

#[derive(Debug, Default)]
struct Unit {
    st: UnitSt,
    /// Sessions of the unit in this run, retries included; names its logs.
    n: u32,
    /// The session now queued or running retries one that ended without a report.
    retried: bool,
    /// Repairs given in this run, against `run.repair_attempts`.
    repairs: u32,
    /// A generate session of it landed in this run.
    generated: bool,
    /// A repair session of it landed in this run.
    repaired: bool,
    /// Its code changed in this run, or the previous work branch supplied it.
    changed: bool,
    /// Paths its sessions wrote outside its `owns`; its repairs are told.
    dropped: Vec<String>,
    /// The question a session or the judge raised …
    question: Option<String>,
    /// … and its `Q-###` once a publish appended it to decisions.md.
    asked: Option<String>,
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
    SetAside(TestResult),
    Repairing(Cycle),
    Publishing,
    Published {
        key: String,
    },
    Clean,
    Blocked(String),
}

/// One repair cycle: the repairs a failing pass was given, and the judge
/// call for what no path placed.
#[derive(Debug)]
struct Cycle {
    units: BTreeSet<UnitRef>,
    /// Some repair of the cycle changed a file.
    changed: bool,
    judging: Option<Judging>,
    last: TestResult,
}

#[derive(Debug)]
struct Judging {
    job: JobId,
    ask: u32,
    /// The failing pass's steps the judge is shown, by index.
    steps: Vec<usize>,
    /// Of those, the steps no path placed; the judge's reply attributes them.
    unplaced: Vec<usize>,
}

#[derive(Debug, Clone)]
struct Pass {
    key: String,
    commit: Oid,
    seconds: u64,
}

/// A unit landed since its SDD's last publish, and by which roles.
#[derive(Debug, Clone, Copy, Default)]
struct Fresh {
    generated: bool,
    repaired: bool,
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
    cycles: u32,
    fresh: BTreeMap<String, Fresh>,
    given: Vec<Given>,
    /// The unit whose question blocked it.
    asks: Option<UnitRef>,
    /// A questions-only publish of it failed; it is not tried again.
    questions_failed: bool,
    /// Its last publish commit in this run.
    published: Option<Oid>,
}

#[derive(Debug)]
enum Work {
    Session {
        unit: UnitRef,
        role: Role,
        n: u32,
        slot: usize,
        evidence: Option<Evidence>,
    },
    Test {
        sdd: Slug,
        pass: u32,
    },
    Judge {
        sdd: Slug,
    },
    Publish {
        sdd: Slug,
        key: String,
        code: bool,
        generated: Vec<String>,
        repaired: Vec<String>,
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
    cost: Option<f64>,
    generate: Busy,
    test: Busy,
    /// The run's first sessions, and whether each ended without a report
    /// within [`HARNESS_MS`] (None while it runs).
    first: Vec<(JobId, Option<bool>)>,
    flaky: Vec<Flaky>,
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
            job: plan.job.clone(),
            pid: std::process::id(),
            process_groups: Vec::new(),
            started: now_utc(),
            ended: None,
            state: RunState::Running,
            exit: None,
            mainline: String::new(),
            remote: None,
            harness: String::new(),
            workers: workers as u32,
            jobs: 0,
            sdds: BTreeMap::new(),
            sessions: Vec::new(),
            failing: Vec::new(),
            report: None,
        };
        Sched {
            cfg,
            exec,
            rec,
            tx,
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
        for p in &plan.sdds {
            if let Some(cause) = &p.blocked {
                self.block_sdd(&p.slug, cause.clone());
            }
            for u in &p.units {
                let r = UnitRef::new(&p.slug, &u.id);
                if let Some(cause) = &u.blocked {
                    self.block_unit(&r, cause.clone());
                } else if carried.contains(&r) {
                    self.carry(&r);
                } else if p.blocked.is_none() && u.needs_code.is_some() {
                    self.queue(&r, Role::Generate, None);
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
            Msg::Judged { job, out, .. } => self.on_judged(job, out),
            Msg::Published { job, out, .. } => self.on_published(job, out),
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
            if self.jobs.is_empty() {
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

    fn unit_pending(&self, u: &UnitRef) -> bool {
        self.units
            .get(u)
            .is_some_and(|u| matches!(u.st, UnitSt::Queued { .. } | UnitSt::Running))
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

    fn pending_question(&self, u: &UnitRef) -> bool {
        self.units
            .get(u)
            .is_some_and(|u| u.question.is_some() && u.asked.is_none())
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

    /// Within its repair budget and able to take a session.
    fn repairable(&self, u: &UnitRef) -> bool {
        self.units.get(u).is_some_and(|u| {
            u.repairs < self.cfg.repair_attempts && !matches!(u.st, UnitSt::Blocked(_))
        })
    }

    fn over_budget(&self, u: &UnitRef) -> bool {
        self.units.get(u).is_some_and(|u| {
            u.repairs >= self.cfg.repair_attempts && !matches!(u.st, UnitSt::Blocked(_))
        })
    }

    /// The SDDs whose repair cycle waits for this unit.
    fn cycles_waiting_on(&self, u: &UnitRef) -> Vec<Slug> {
        self.order
            .iter()
            .filter(|s| matches!(&self.sdd(s).st, SddSt::Repairing(c) if c.units.contains(u)))
            .cloned()
            .collect()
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
    /// (or whose key moved) is taken up, a due SDD is tested, and an idle one
    /// with nothing left settles; then the first publishable SDD is published,
    /// one publish at a time.
    fn pump_sdds(&mut self) {
        for slug in self.order.clone() {
            self.revisit_set_aside(&slug);
            if self.due(&slug) {
                self.dispatch_test(&slug);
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

    /// While a slot is free, the queued unit with the highest priority gets a
    /// session, repairs before first sessions.
    fn pump_sessions(&mut self) {
        while let Some(&slot) = self.free.first() {
            let next = self
                .units
                .iter()
                .filter_map(|(r, u)| match &u.st {
                    UnitSt::Queued { role, .. } => Some(((*role == Role::Repair, &u.prio), r)),
                    _ => None,
                })
                .max_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, r)| r.clone());
            let Some(unit) = next else {
                break;
            };
            self.dispatch_session(&unit, slot);
        }
    }

    fn dispatch_session(&mut self, r: &UnitRef, slot: usize) {
        let Some(unit) = self.units.get_mut(r) else {
            return;
        };
        let UnitSt::Queued { role, evidence } = std::mem::replace(&mut unit.st, UnitSt::Running)
        else {
            return;
        };
        unit.n += 1;
        let n = unit.n;
        self.free.remove(&slot);
        let cancel = Cancel::new();
        let input = SessionInput {
            unit: r.clone(),
            role,
            n,
            slot,
            base: self.facts.head.clone(),
            evidence: evidence.clone(),
        };
        let job = self.add_job(
            Work::Session {
                unit: r.clone(),
                role,
                n,
                slot,
                evidence,
            },
            Some(cancel.clone()),
        );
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
                sdd: r.sdd.clone(),
                unit: r.unit.clone(),
                role,
                attempt: n,
                since: now_utc(),
            },
        );
        self.emit(Event::Dispatched {
            sdd: r.sdd.clone(),
            unit: r.unit.clone(),
            role,
            attempt: n,
        });
        if role == Role::Repair {
            self.reopen_for_repair(&r.sdd);
        }
        self.exec.spawn_session(job, input, cancel, self.tx.clone());
    }

    /// A repair of a unit of `slug` changes the code that SDD and every SDD
    /// downstream of it test: their running passes are cancelled, since their
    /// results could not be acted on, and a published or clean one goes back
    /// to idle, to be tested and published again.
    fn reopen_for_repair(&mut self, slug: &str) {
        let affected: Vec<Slug> = std::iter::once(slug.to_string())
            .chain(self.sdd(slug).downstream.iter().cloned())
            .collect();
        for s in affected {
            let Some(sdd) = self.sdds.get_mut(&s) else {
                continue;
            };
            match &sdd.st {
                SddSt::Testing { job } => {
                    if let Some(cancel) = self.jobs.get(job).and_then(|j| j.cancel.as_ref()) {
                        cancel.cancel();
                    }
                }
                SddSt::Published { .. } | SddSt::Clean => sdd.st = SddSt::Idle,
                _ => {}
            }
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
            questions: questions
                .iter()
                .map(|u| {
                    let q = self.units[u].question.clone().unwrap_or_default();
                    (u.unit.clone(), q)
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
                UnitSt::Blocked(cause) => Some((u.clone(), cause.clone())),
                _ => None,
            })
            .collect();
        if blocked.is_empty() {
            return "it waits for work that cannot run".to_string();
        }
        if let Some((u, _)) = blocked
            .iter()
            .find(|(u, _)| self.units[u].question.is_some())
        {
            self.sdd_mut(slug).asks = Some(u.clone());
        }
        blocked
            .iter()
            .map(|(u, cause)| format!("{} {cause}", u.unit))
            .collect::<Vec<_>>()
            .join("; ")
    }

    // ---- transitions ------------------------------------------------------

    fn queue(&mut self, u: &UnitRef, role: Role, evidence: Option<Evidence>) {
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Queued { role, evidence };
        }
    }

    /// A unit the previous work branch supplied: landed, changed in this
    /// run's sense, and unpublished.
    fn carry(&mut self, u: &UnitRef) {
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Landed;
            unit.changed = true;
        }
        self.sdd_mut(&u.sdd)
            .fresh
            .entry(u.unit.clone())
            .or_default()
            .generated = true;
    }

    fn block_unit(&mut self, u: &UnitRef, cause: String) {
        let Some(unit) = self.units.get_mut(u) else {
            return;
        };
        unit.st = UnitSt::Blocked(cause.clone());
        self.emit(Event::Blocked {
            sdd: u.sdd.clone(),
            unit: Some(u.unit.clone()),
            cause,
        });
    }

    /// Blocks an SDD for the rest of the run; a pass or judge call of it in
    /// flight is cancelled, since nothing will act on it.
    fn block_sdd(&mut self, slug: &str, cause: String) {
        let job = match &self.sdd(slug).st {
            SddSt::Blocked(_) => return,
            SddSt::Testing { job } => Some(*job),
            SddSt::Repairing(c) => c.judging.as_ref().map(|j| j.job),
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
            cause,
        });
    }

    /// A unit's question: the unit is parked until the question is answered.
    fn raise(&mut self, u: &UnitRef, question: String) {
        if let Some(unit) = self.units.get_mut(u) {
            unit.question = Some(question.clone());
        }
        self.block_unit(u, format!("asks: {question}"));
    }

    /// Blocks the failing SDD `slug` on a question of `u`.
    fn block_on_question(&mut self, slug: &str, u: &UnitRef, question: &str) {
        self.sdd_mut(slug).asks = Some(u.clone());
        let cause = format!("{} asks: {question}", label(u, slug));
        self.block_sdd(slug, cause);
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
    /// a clean one whose key differs from the recorded one or that has a unit queued,
    /// goes back to idle.
    fn reconcile(&mut self) {
        let needs: Vec<UnitRef> = self
            .facts
            .sdds
            .iter()
            .filter(|(slug, _)| self.sdds.contains_key(*slug) && !self.is_blocked(slug))
            .flat_map(|(slug, f)| f.needs_code.iter().map(move |u| UnitRef::new(slug, u)))
            .filter(|u| {
                self.units.get(u).is_some_and(|u| {
                    !matches!(
                        u.st,
                        UnitSt::Queued { .. } | UnitSt::Running | UnitSt::Blocked(_)
                    )
                })
            })
            .collect();
        for u in needs {
            self.queue(&u, Role::Generate, None);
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

    fn revisit_set_aside(&mut self, slug: &str) {
        let ready = match &self.sdd(slug).st {
            SddSt::SetAside(r) => r.key != self.key(slug) || self.upstream_passed(slug),
            _ => false,
        };
        if ready
            && let SddSt::SetAside(r) = std::mem::replace(&mut self.sdd_mut(slug).st, SddSt::Idle)
        {
            self.consider_failure(slug, r);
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
            self.sdd_mut(slug).st = SddSt::SetAside(r);
        }
    }

    /// Acts on a failing pass: blocks the SDD when its repair cycles are
    /// spent; otherwise places the failing steps on units, queues a repair
    /// for each placed unit within its budget, and asks the judge about the
    /// steps no path placed and those of units over budget.
    fn act(&mut self, slug: &str, r: TestResult) {
        let passes = self.sdd(slug).passes;
        if passes > self.cfg.repair_cycles {
            let cause = format!(
                "repair budget spent after {passes} test passes: {}",
                failure(&r)
            );
            self.block_sdd(slug, cause);
            return;
        }
        let changed: BTreeSet<UnitRef> = self
            .units
            .iter()
            .filter(|(_, u)| u.changed)
            .map(|(r, _)| r.clone())
            .collect();
        let mut placed = self.exec.attribute(slug, &r, &changed);
        if placed.placed.is_empty() && placed.unplaced.is_empty() {
            placed.unplaced = failing_steps(&r);
        }
        let mut evidence: BTreeMap<UnitRef, Vec<StepRecord>> = BTreeMap::new();
        let mut judge: BTreeSet<usize> = placed.unplaced.iter().copied().collect();
        for p in &placed.placed {
            let Some(step) = r.steps.get(p.step) else {
                continue;
            };
            self.attributed(slug, step, &p.units, Placed::Path, p.across);
            let mut repaired = false;
            for u in &p.units {
                if self.repairable(u) {
                    evidence.entry(u.clone()).or_default().push(step.clone());
                    repaired = true;
                } else if self.over_budget(u) {
                    judge.insert(p.step);
                }
            }
            if !repaired {
                judge.insert(p.step);
            }
        }
        self.sdd_mut(slug).st = SddSt::Repairing(Cycle {
            units: BTreeSet::new(),
            changed: false,
            judging: None,
            last: r,
        });
        for (u, steps) in evidence {
            self.give_repair(slug, &u, steps, None);
        }
        if !judge.is_empty() {
            self.ask_judge(slug, judge.into_iter().collect(), placed.unplaced, 1);
        }
        self.check_cycle(slug);
    }

    /// Queues a repair of `u` in the failing SDD `slug`'s cycle with the
    /// steps it is to fix. A unit already queued for repair takes the steps
    /// too; a unit queued to be generated, or in a session, is waited for.
    fn give_repair(
        &mut self,
        slug: &str,
        u: &UnitRef,
        steps: Vec<StepRecord>,
        hint: Option<String>,
    ) {
        let Some(unit) = self.units.get_mut(u) else {
            return;
        };
        let mut given = None;
        match &mut unit.st {
            UnitSt::Blocked(_) => return,
            UnitSt::Queued {
                role: Role::Repair,
                evidence: Some(evidence),
            } => {
                evidence.steps.extend(steps);
                if hint.is_some() {
                    evidence.hint = hint;
                }
            }
            UnitSt::Queued { .. } | UnitSt::Running => {}
            UnitSt::Clean | UnitSt::Landed => {
                given = Some(Given {
                    checks: steps.iter().map(check).collect(),
                });
                unit.st = UnitSt::Queued {
                    role: Role::Repair,
                    evidence: Some(Evidence {
                        steps,
                        dropped: unit.dropped.clone(),
                        hint,
                    }),
                };
                unit.repairs += 1;
            }
        }
        let sdd = self.sdd_mut(slug);
        sdd.given.extend(given);
        if let SddSt::Repairing(c) = &mut sdd.st {
            c.units.insert(u.clone());
        }
    }

    /// The units the judge may act on: those changed in this run, or dirty,
    /// in the SDD and its upstream SDDs, with the repairs each has had.
    fn candidates(&self, slug: &str) -> Vec<(UnitRef, u32)> {
        let mut scope = self.upstream_in_order(slug);
        scope.push(slug.to_string());
        scope
            .iter()
            .flat_map(|s| self.sdd(s).units.iter())
            .filter_map(|r| {
                let u = &self.units[r];
                let dirty = self
                    .facts
                    .sdds
                    .get(&r.sdd)
                    .is_some_and(|f| f.dirty.contains(&r.unit));
                let open = !matches!(u.st, UnitSt::Blocked(_));
                (open && (u.changed || dirty)).then(|| (r.clone(), u.repairs))
            })
            .collect()
    }

    fn ask_judge(&mut self, slug: &str, steps: Vec<usize>, unplaced: Vec<usize>, ask: u32) {
        let SddSt::Repairing(c) = &self.sdd(slug).st else {
            return;
        };
        let input = JudgeInput {
            sdd: slug.to_string(),
            ask,
            steps: steps
                .iter()
                .filter_map(|&i| c.last.steps.get(i).cloned())
                .collect(),
            candidates: self.candidates(slug),
        };
        let cancel = Cancel::new();
        let job = self.add_job(
            Work::Judge {
                sdd: slug.to_string(),
            },
            Some(cancel.clone()),
        );
        if let SddSt::Repairing(c) = &mut self.sdd_mut(slug).st {
            c.judging = Some(Judging {
                job,
                ask,
                steps,
                unplaced,
            });
        }
        self.exec.spawn_judge(job, input, cancel, self.tx.clone());
    }

    /// Ends a repair cycle once the judge has answered and every unit of it
    /// has landed or is blocked: the SDD is tested again when a repair
    /// changed a file, and blocked when none did.
    fn check_cycle(&mut self, slug: &str) {
        let SddSt::Repairing(c) = &self.sdd(slug).st else {
            return;
        };
        let landed = c.units.iter().all(|u| {
            self.units
                .get(u)
                .is_none_or(|u| matches!(u.st, UnitSt::Landed | UnitSt::Blocked(_)))
        });
        if c.judging.is_some() || !landed {
            return;
        }
        if c.changed {
            let sdd = self.sdd_mut(slug);
            sdd.cycles += 1;
            sdd.st = SddSt::Idle;
            return;
        }
        // a repair that could not run names why; otherwise the failure stands
        let blocked = c.units.iter().find_map(|u| match &self.units.get(u)?.st {
            UnitSt::Blocked(cause) => Some(format!("{} {cause}", label(u, slug))),
            _ => None,
        });
        let cause =
            blocked.unwrap_or_else(|| format!("repairs changed nothing: {}", failure(&c.last)));
        self.block_sdd(slug, cause);
    }

    /// Starts stopping: every session, test and judge job is cancelled and
    /// nothing more is dispatched; a publish in flight runs to its end.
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
                    unit,
                    role,
                    n,
                    slot,
                    evidence,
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
                self.queue(&unit, role, evidence);
                if err.interrupted || self.stopping.is_some() {
                    self.stop(Stop::Interrupted);
                } else {
                    self.stop(Stop::Failed(format!(
                        "error: the {} session of {unit} failed: {err} → fix the cause, then vitrify run again",
                        role.as_str()
                    )));
                }
                return;
            }
        };
        self.tally.add_cost(res.cost_usd);
        let quick = matches!(res.end, SessionEnd::NoReport { .. })
            && now.saturating_sub(since) < HARNESS_MS;
        let tail = match &res.end {
            SessionEnd::NoReport { cause } => {
                last_line(&res.stderr_tail).unwrap_or(cause).to_string()
            }
            _ => String::new(),
        };
        let stopping = self.stopping.is_some();
        match res.end.clone() {
            SessionEnd::Done { .. } => self.landed(&unit, role, n, res),
            _ if stopping => self.queue(&unit, role, evidence),
            SessionEnd::Question { question } => self.session_asked(&unit, role, question),
            SessionEnd::Environment { cause } => self.session_environment(&unit, role, cause),
            SessionEnd::NoReport { cause } => self.no_report(
                &unit,
                role,
                n,
                evidence,
                &cause,
                &res.log.display().to_string(),
            ),
            SessionEnd::Cancelled => self.queue(&unit, role, evidence),
        }
        self.check_harness(job, quick, tail);
    }

    fn landed(&mut self, u: &UnitRef, role: Role, n: u32, res: SessionResult) {
        let changed = res.landed.as_ref().is_some_and(|l| l.changed);
        let (files, dropped) = res
            .landed
            .as_ref()
            .map(|l| (l.files.len() as u32, l.dropped.clone()))
            .unwrap_or_default();
        if role == Role::Generate && !res.commands.is_empty() {
            self.tally.sessions.generate_ran_commands += 1;
        }
        if let Some(unit) = self.units.get_mut(u) {
            unit.st = UnitSt::Landed;
            unit.retried = false;
            unit.changed |= changed;
            match role {
                Role::Generate => unit.generated = true,
                Role::Repair => unit.repaired = true,
            }
            for path in &dropped {
                if !unit.dropped.contains(path) {
                    unit.dropped.push(path.clone());
                }
            }
        }
        let fresh = self
            .sdd_mut(&u.sdd)
            .fresh
            .entry(u.unit.clone())
            .or_default();
        match role {
            Role::Generate => fresh.generated = true,
            Role::Repair => fresh.repaired = true,
        }
        self.emit(Event::Landed {
            sdd: u.sdd.clone(),
            unit: u.unit.clone(),
            role,
            attempt: n,
            files,
            dropped,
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
            self.block_unit(u, cause.to_string());
        }
        for slug in self.cycles_waiting_on(u) {
            if let SddSt::Repairing(c) = &mut self.sdd_mut(&slug).st {
                c.changed |= changed;
            }
            self.check_cycle(&slug);
        }
    }

    /// A session asked a question: the unit is parked; for a repair, the
    /// failing SDD is blocked on the question.
    fn session_asked(&mut self, u: &UnitRef, role: Role, question: String) {
        self.raise(u, question.clone());
        for slug in self.cycles_waiting_on(u) {
            if role == Role::Repair {
                self.block_on_question(&slug, u, &question);
            } else {
                self.check_cycle(&slug);
            }
        }
    }

    /// A session named a cause in the environment: a repair's failing SDD is
    /// blocked with it; a generate session's unit is.
    fn session_environment(&mut self, u: &UnitRef, role: Role, cause: String) {
        match role {
            Role::Repair => {
                if let Some(unit) = self.units.get_mut(u) {
                    unit.st = UnitSt::Landed;
                    unit.retried = false;
                }
                for slug in self.cycles_waiting_on(u) {
                    self.block_sdd(&slug, cause.clone());
                }
            }
            Role::Generate => self.block_unit(u, cause),
        }
    }

    /// A session without a report is dispatched once more, then the unit is
    /// blocked with its log.
    fn no_report(
        &mut self,
        u: &UnitRef,
        role: Role,
        n: u32,
        evidence: Option<Evidence>,
        cause: &str,
        log: &str,
    ) {
        let retry = self.units.get(u).is_some_and(|u| !u.retried);
        self.emit(Event::SessionFailed {
            sdd: u.sdd.clone(),
            unit: u.unit.clone(),
            role,
            attempt: n,
            cause: cause.to_string(),
            log: Some(log.to_string()),
            retry,
        });
        if retry {
            self.queue(u, role, evidence);
            if let Some(unit) = self.units.get_mut(u) {
                unit.retried = true;
            }
        } else {
            self.block_unit(u, format!("session failed twice: {cause} · log {log}"));
            for slug in self.cycles_waiting_on(u) {
                self.check_cycle(&slug);
            }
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

    fn on_judged(&mut self, job: JobId, out: Result<JudgeResult, ExecError>) {
        let Some(Job {
            work: Work::Judge { sdd: slug },
            ..
        }) = self.jobs.remove(&job)
        else {
            return;
        };
        match &out {
            Ok(j) => self.tally.add_cost(j.cost_usd),
            Err(err) if err.interrupted => self.stop(Stop::Interrupted),
            Err(_) => {}
        }
        if self.stopping.is_some() {
            return;
        }
        let judging = match &mut self.sdd_mut(&slug).st {
            SddSt::Repairing(c) if c.judging.as_ref().is_some_and(|j| j.job == job) => {
                c.judging.take()
            }
            _ => None,
        };
        let Some(judging) = judging else {
            return;
        };
        match out {
            Ok(JudgeResult {
                verdict:
                    Verdict::Actions {
                        actions,
                        environment,
                    },
                ..
            }) => self.judged(&slug, judging, actions, environment),
            _ if judging.ask == 1 => self.ask_judge(&slug, judging.steps, judging.unplaced, 2),
            _ => {
                self.judge_placed(&slug, &judging, &[]);
                self.block_sdd(&slug, "the judge's reply is unreadable".to_string());
            }
        }
    }

    /// The judge's actions: each repair is queued, even over budget; a block
    /// parks the unit on its question and blocks the SDD; an environment
    /// cause blocks the SDD; no action at all does too.
    fn judged(
        &mut self,
        slug: &str,
        judging: Judging,
        actions: Vec<JudgeAction>,
        environment: Option<String>,
    ) {
        let mut repair = Vec::new();
        let mut block = Vec::new();
        for action in &actions {
            match action {
                JudgeAction::Repair { unit, .. } => repair.push(unit.clone()),
                JudgeAction::Block { unit, .. } => block.push(unit.clone()),
            }
        }
        self.emit(Event::Judged {
            sdd: slug.to_string(),
            repair: repair.iter().map(UnitRef::to_string).collect(),
            block: block.iter().map(UnitRef::to_string).collect(),
            environment: environment.clone(),
        });
        let named: Vec<UnitRef> = repair.iter().chain(&block).cloned().collect();
        self.judge_placed(slug, &judging, &named);
        let steps: Vec<StepRecord> = match &self.sdd(slug).st {
            SddSt::Repairing(c) => judging
                .steps
                .iter()
                .filter_map(|&i| c.last.steps.get(i).cloned())
                .collect(),
            _ => Vec::new(),
        };
        let mut asks = None;
        for action in actions {
            match action {
                JudgeAction::Repair { unit, hint } => {
                    self.give_repair(slug, &unit, steps.clone(), Some(hint));
                }
                JudgeAction::Block { unit, question } => {
                    self.raise(&unit, question.clone());
                    asks.get_or_insert((unit, question));
                }
            }
        }
        if let Some(environment) = environment {
            self.block_sdd(slug, environment);
        } else if let Some((unit, question)) = asks {
            self.block_on_question(slug, &unit, &question);
        } else if repair.is_empty() {
            self.block_sdd(slug, "the judge found nothing to repair".to_string());
        } else {
            self.check_cycle(slug);
        }
    }

    /// One `attributed` event per step the judge was asked about that no
    /// path placed, naming the units its reply acts on.
    fn judge_placed(&mut self, slug: &str, judging: &Judging, units: &[UnitRef]) {
        let steps: Vec<StepRecord> = match &self.sdd(slug).st {
            SddSt::Repairing(c) => judging
                .unplaced
                .iter()
                .filter_map(|&i| c.last.steps.get(i).cloned())
                .collect(),
            _ => Vec::new(),
        };
        for step in steps {
            let across = across(slug, &step, units);
            self.attributed(slug, &step, units, Placed::Judge, across);
        }
    }

    fn attributed(
        &mut self,
        slug: &str,
        step: &StepRecord,
        units: &[UnitRef],
        placed: Placed,
        across: bool,
    ) {
        let failures = &mut self.tally.failures;
        failures.total += 1;
        match placed {
            Placed::Path => failures.by_path += 1,
            Placed::Judge => failures.by_judge += 1,
        }
        if across {
            failures.across_units += 1;
        }
        self.emit(Event::Attributed {
            sdd: slug.to_string(),
            step: step.name.clone(),
            units: units.iter().map(UnitRef::to_string).collect(),
            placed,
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
                for (u, id) in questions.iter().zip(asked) {
                    if let Some(unit) = self.units.get_mut(u) {
                        unit.asked = Some(id);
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
                    test_passes,
                    behind,
                });
                if code {
                    let sdd = self.sdd_mut(&slug);
                    for u in generated.iter().chain(&repaired) {
                        sdd.fresh.remove(u);
                    }
                    sdd.pass_unpublished = false;
                    sdd.published = Some(commit);
                    sdd.st = SddSt::Published { key };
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

    /// `U-004 asks Q-012: "…"` once the question is published, else `cause`.
    fn question_text(&self, u: &UnitRef, slug: &str, cause: &str) -> String {
        let unit = &self.units[u];
        match (&unit.question, &unit.asked) {
            (Some(q), Some(id)) => format!("{} asks {id}: \"{q}\"", label(u, slug)),
            _ => cause.to_string(),
        }
    }

    fn report(&self, state: RunState) -> Report {
        let now = self.exec.now_ms();
        let named: BTreeSet<&UnitRef> =
            self.sdds.values().filter_map(|s| s.asks.as_ref()).collect();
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
                    detail: match &sdd.asks {
                        Some(u) => self.question_text(u, slug, cause),
                        None => cause.clone(),
                    },
                },
                _ => Outcome::Blocked {
                    detail: match state {
                        RunState::Failed => "the run stopped".to_string(),
                        _ => "interrupted".to_string(),
                    },
                },
            };
            sdds.push(SddLine {
                slug: slug.clone(),
                outcome,
            });
            for u in &sdd.units {
                if let UnitSt::Blocked(cause) = &self.units[u].st
                    && !named.contains(u)
                {
                    let text = format!("{} {cause}", u.unit);
                    notes.push(format!("{slug} {}", self.question_text(u, slug, &text)));
                }
            }
        }
        notes.extend(self.notes.iter().cloned());
        let units = || self.units.values();
        let figures = Figures {
            first_pass: FirstPass {
                tested: self.sdds.values().filter(|s| s.first.is_some()).count() as u32,
                passed_first: self.sdds.values().filter(|s| s.first == Some(true)).count() as u32,
                generated_units: units().filter(|u| u.generated).count() as u32,
                needed_no_repair: units().filter(|u| u.generated && u.repairs == 0).count() as u32,
            },
            failures: self.tally.failures.clone(),
            sessions: self.tally.sessions.clone(),
            wall_seconds: now / 1000,
            generate_seconds: self.tally.generate.seconds(now),
            test_seconds: self.tally.test.seconds(now),
            repair_cycles: self.sdds.values().map(|s| s.cycles).sum(),
            cost_usd: self.tally.cost,
        };
        Report {
            verdict: ReportVerdict::of(state),
            sdds,
            flaky: self.tally.flaky.clone(),
            notes,
            figures,
        }
    }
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

/// The first failing step of a pass, e.g. ``row `pytest tests/test_io.py` ``.
fn failure(r: &TestResult) -> String {
    r.steps.iter().find(|s| !s.passed).map_or_else(
        || "the test pass failed".to_string(),
        |s| format!("{} `{}`", kind_word(s.kind), s.command),
    )
}

/// A failure is across units when it is placed on more than one unit, or on
/// a unit other than the ones whose row failed.
fn across(slug: &str, step: &StepRecord, units: &[UnitRef]) -> bool {
    units.len() > 1
        || (step.kind == StepKind::Row
            && units
                .iter()
                .any(|u| u.sdd != slug || !step.row_units.contains(&u.unit)))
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
    use crate::engine::job::{Attribution, LandOutput, Placement, SddFacts, SddPlan, UnitPlan};

    // ---- the fake executor ------------------------------------------------

    #[derive(Debug, Clone)]
    enum Call {
        Session(JobId, SessionInput, Cancel),
        Test(JobId, TestInput, Cancel),
        Judge(JobId, JudgeInput, Cancel),
        Publish(JobId, PublishInput),
    }

    impl Call {
        fn line(&self) -> String {
            match self {
                Call::Session(_, i, _) => format!("session {} {} {}", i.unit, i.role.as_str(), i.n),
                Call::Test(_, i, _) => format!("test {} {}", i.sdd, i.pass),
                Call::Judge(_, i, _) => format!("judge {} {}", i.sdd, i.ask),
                Call::Publish(_, i) if i.code => format!("publish {}", i.sdd),
                Call::Publish(_, i) => format!("publish {} questions", i.sdd),
            }
        }

        fn cancelled(&self) -> bool {
            match self {
                Call::Session(_, _, c) | Call::Test(_, _, c) | Call::Judge(_, _, c) => {
                    c.is_cancelled()
                }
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
            let units = match places.get(&(sdd.to_string(), s.name.clone())) {
                Some(units) => units.clone(),
                None if s.kind == StepKind::Row => {
                    s.row_units.iter().map(|u| UnitRef::new(sdd, u)).collect()
                }
                None => Vec::new(),
            };
            if units.is_empty() {
                out.unplaced.push(i);
            } else {
                let across = across(sdd, s, &units);
                out.placed.push(Placement {
                    step: i,
                    units,
                    across,
                });
            }
        }
        out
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
        fn spawn_judge(&self, job: JobId, i: JudgeInput, c: Cancel, _: Sender<Msg>) {
            self.push(Call::Judge(job, i, c));
        }
        fn spawn_publish(&self, job: JobId, i: PublishInput, _: Sender<Msg>) {
            self.push(Call::Publish(job, i));
        }
        fn attribute(&self, sdd: &str, r: &TestResult, _: &BTreeSet<UnitRef>) -> Attribution {
            place(&self.places, sdd, r)
        }
        fn now_ms(&self) -> u64 {
            self.clock.get()
        }
    }

    #[derive(Clone, Default)]
    struct VecRecords {
        events: Rc<RefCell<Vec<Event>>>,
        snapshots: Rc<RefCell<Vec<Snapshot>>>,
    }

    impl Records for VecRecords {
        fn event(&mut self, e: Event) {
            self.events.borrow_mut().push(e);
        }
        fn snapshot(&mut self, s: &Snapshot) {
            self.snapshots.borrow_mut().push(s.clone());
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
        tail: String,
        /// The unit still needs code after the landing.
        stays: bool,
    }

    impl Sess {
        fn done() -> Sess {
            Sess {
                end: Ok(SessionEnd::Done {
                    notes: String::new(),
                }),
                changed: true,
                ms: 1000,
                commands: Vec::new(),
                dropped: Vec::new(),
                tail: String::new(),
                stays: false,
            }
        }
        fn noop() -> Sess {
            Sess {
                changed: false,
                ..Sess::done()
            }
        }
        fn ends(end: SessionEnd) -> Sess {
            Sess {
                end: Ok(end),
                ..Sess::done()
            }
        }
        fn ask(question: &str) -> Sess {
            Sess::ends(SessionEnd::Question {
                question: question.into(),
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
        sessions: BTreeMap<(UnitRef, u32), Sess>,
        /// The steps of a pass after its passing build.
        steps: BTreeMap<(String, u32), Vec<StepRecord>>,
        test_ms: u64,
        verdicts: BTreeMap<(String, u32), Verdict>,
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

        fn land(&mut self, u: &UnitRef, s: &Sess) -> LandOutput {
            if s.changed {
                *self.version.get_mut(u).unwrap() += 1;
            }
            if !s.stays {
                self.needs.remove(u);
            }
            self.seq += 1;
            LandOutput {
                head: format!("h{}", self.seq),
                seq: self.seq,
                files: if s.changed {
                    vec![format!("src/{}.py", u.unit)]
                } else {
                    Vec::new()
                },
                dropped: s.dropped.clone(),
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
                        .get(&(i.unit.clone(), i.n))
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
                            matches!(end, SessionEnd::Done { .. }).then(|| self.land(&i.unit, &s));
                        SessionResult {
                            end,
                            landed,
                            commands: s.commands.clone(),
                            cost_usd: Some(0.25),
                            millis: s.ms,
                            log: PathBuf::from(format!(
                                "sessions/{}-{}-{}.out",
                                i.unit.sdd, i.unit.unit, i.n
                            )),
                            stderr_tail: s.tail.clone(),
                        }
                    });
                    vec![Msg::SessionDone {
                        job,
                        unit: i.unit,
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
                Call::Judge(job, i, _) => {
                    self.tick(1000);
                    let verdict = self
                        .verdicts
                        .get(&(i.sdd.clone(), i.ask))
                        .cloned()
                        .unwrap_or(Verdict::Unreadable {
                            tail: "I think it is fine".into(),
                        });
                    vec![Msg::Judged {
                        job,
                        sdd: i.sdd,
                        ask: i.ask,
                        out: Ok(JudgeResult {
                            verdict,
                            cost_usd: Some(0.1),
                            millis: 1000,
                        }),
                    }]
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
                    verdicts: BTreeMap::new(),
                    publishes: BTreeMap::new(),
                    published: BTreeMap::new(),
                    questions: 0,
                },
                recorded: BTreeMap::new(),
                seconds: BTreeMap::new(),
                sdd_blocked: BTreeMap::new(),
                carried: Vec::new(),
                cfg: SchedCfg {
                    workers: 4,
                    repair_attempts: 3,
                    repair_cycles: 5,
                },
                places: Rc::new(RefCell::new(BTreeMap::new())),
            }
        }

        fn workers(mut self, n: usize) -> Fx {
            self.cfg.workers = n;
            self
        }
        fn attempts(mut self, n: u32) -> Fx {
            self.cfg.repair_attempts = n;
            self
        }
        fn cycles(mut self, n: u32) -> Fx {
            self.cfg.repair_cycles = n;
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
        fn session(mut self, unit: &str, n: u32, s: Sess) -> Fx {
            self.world.sessions.insert((u(unit), n), s);
            self
        }
        /// The steps of pass `pass` after its passing build.
        fn pass(mut self, slug: &str, pass: u32, steps: Vec<StepRecord>) -> Fx {
            self.world.steps.insert((slug.into(), pass), steps);
            self
        }
        fn verdict(mut self, slug: &str, ask: u32, v: Verdict) -> Fx {
            self.world.verdicts.insert((slug.into(), ask), v);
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

    fn publish_input(call: &Call) -> &PublishInput {
        match call {
            Call::Publish(_, i) => i,
            other => panic!("not a publish: {}", other.line()),
        }
    }

    fn judge_input(call: &Call) -> &JudgeInput {
        match call {
            Call::Judge(_, i, _) => i,
            other => panic!("not a judge call: {}", other.line()),
        }
    }

    fn actions(actions: Vec<JudgeAction>) -> Verdict {
        Verdict::Actions {
            actions,
            environment: None,
        }
    }

    fn repair(unit: &str, hint: &str) -> JudgeAction {
        JudgeAction::Repair {
            unit: u(unit),
            hint: hint.into(),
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
        assert_eq!(run.waiting(), ["session a:U-001 repair 2"]);
        let (end, _, log) = run.end();
        assert_eq!(
            log,
            [
                "session a:U-001 generate 1",
                "test a 1",
                "session b:U-001 generate 1",
                "session a:U-001 repair 2",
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
    fn a_supplied_unit_is_published_as_generated() {
        let mut run = Fx::new(&[("calc", &["U-001"], &[])])
            .carried("calc:U-001")
            .start();
        assert_eq!(run.log(), ["test calc 1"]);
        run.drain();
        let publish = run.made("publish calc");
        assert_eq!(publish_input(&publish[0]).generated, ["U-001"]);
        let (end, ..) = run.finish();
        assert_eq!(end.state, RunState::Complete);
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
        assert_eq!(run.waiting(), ["publish a", "session b:U-001 repair 2"]);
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
    fn a_set_aside_pass_is_dropped_when_its_key_moves() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .pass("b", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain_sessions();
        run.answer_line("test b 1");
        run.answer_line("test a 1");
        assert_eq!(run.waiting(), ["session a:U-001 repair 2"]);
        run.answer_line("session a:U-001 repair 2");
        assert_eq!(run.waiting(), ["test a 2", "test b 2"]);
        let (end, events, _) = run.end();
        let b_attributed = events
            .iter()
            .any(|e| matches!(e, Event::Attributed { sdd, .. } if sdd == "b"));
        assert!(!b_attributed, "b's failure was never repaired");
        assert_eq!(end.state, RunState::Complete);
    }

    #[test]
    fn a_running_pass_is_cancelled_when_a_repair_is_dispatched_upstream() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("a", 1, vec![row(ROW, &["U-001"])])
            .start();
        run.drain_sessions();
        let b_pass = run.take("test b 1");
        run.answer_line("test a 1");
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
    fn a_failing_row_gets_one_repair_then_passes_and_is_published() {
        let run = Fx::new(&[CALC])
            .session(
                "calc:U-001",
                1,
                Sess {
                    dropped: strings(&["tests/test_cli.py"]),
                    ..Sess::done()
                },
            )
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .start();
        let mut run = run;
        run.drain();
        let repair = run.made("session calc:U-001 repair 2");
        let publish = run.made("publish calc");
        let (end, events, log) = run.finish();
        assert_eq!(
            log,
            [
                "session calc:U-001 generate 1",
                "session calc:U-002 generate 1",
                "test calc 1",
                "session calc:U-001 repair 2",
                "test calc 2",
                "publish calc"
            ]
        );
        let evidence = session_input(&repair[0]).evidence.clone().unwrap();
        assert_eq!(evidence.steps.len(), 1);
        assert_eq!(evidence.steps[0].command, ROW);
        assert_eq!(evidence.steps[0].tail, "AssertionError");
        assert_eq!(evidence.dropped, ["tests/test_cli.py"]);
        assert_eq!(evidence.hint, None);
        let publish = publish_input(&publish[0]);
        assert_eq!(publish.generated, ["U-001", "U-002"]);
        assert_eq!(publish.repaired, ["U-001"]);
        assert_eq!(publish.pass, Some(("calc@3".to_string(), 2)));
        assert_eq!(publish.commit, "h3", "the tree that passed");
        assert!(publish.code);
        let landed = events
            .iter()
            .find(|e| matches!(e, Event::Landed { .. }))
            .unwrap();
        assert!(
            matches!(landed, Event::Landed { dropped, .. } if dropped == &["tests/test_cli.py"])
        );
        let report = end.report.render();
        assert!(report.starts_with("Complete.\n"), "{report}");
        assert!(report.contains(
            "failures    1: 1 attributed by path, 0 by the judge · 0 across units · repairs that fixed their failure: 1 of 1"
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
    fn a_unit_over_its_repair_attempts_goes_to_the_judge() {
        let mut run = Fx::new(&[CALC])
            .attempts(1)
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .pass("calc", 2, vec![row(ROW, &["U-001"])])
            .verdict(
                "calc",
                1,
                actions(vec![repair("calc:U-001", "check the sign")]),
            )
            .start();
        run.drain();
        let judge = run.made("judge calc 1");
        let judge = judge_input(&judge[0]);
        assert_eq!(
            judge.candidates,
            [(u("calc:U-001"), 1), (u("calc:U-002"), 0)]
        );
        assert_eq!(judge.steps.len(), 1);
        assert_eq!(judge.steps[0].command, ROW);
        let third = run.made("session calc:U-001 repair 3");
        let hint = session_input(&third[0])
            .evidence
            .as_ref()
            .unwrap()
            .hint
            .clone();
        assert_eq!(hint.as_deref(), Some("check the sign"));
        let (end, events, _) = run.finish();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Judged { repair, .. } if repair == &["calc:U-001"]))
        );
        assert_eq!(end.state, RunState::Complete);
        let f = &end.report.figures.failures;
        assert_eq!((f.total, f.by_path, f.by_judge), (2, 2, 0));
        assert_eq!((f.repairs_fixed, f.repairs), (1, 2));
    }

    #[test]
    fn an_unreadable_judge_is_asked_again_once_then_blocks_the_sdd() {
        let (end, events, log) = Fx::new(&[CALC])
            .pass("calc", 1, vec![suite()])
            .start()
            .end();
        assert_eq!(&log[2..], ["test calc 1", "judge calc 1", "judge calc 2"]);
        assert_eq!((end.state, end.exit), (RunState::Blocked, 2));
        let report = end.report.render();
        assert!(report.starts_with("Blocked.\n"));
        assert!(
            report.contains("calc   blocked    the judge's reply is unreadable\n"),
            "{report}"
        );
        assert!(
            report.contains("failures    1: 0 attributed by path, 1 by the judge"),
            "{report}"
        );
        let attributed = events
            .iter()
            .find(|e| matches!(e, Event::Attributed { .. }))
            .unwrap();
        assert!(
            matches!(attributed, Event::Attributed { placed: Placed::Judge, units, .. } if units.is_empty())
        );
    }

    #[test]
    fn a_judge_block_action_blocks_the_sdd_and_its_question_is_published() {
        let block = JudgeAction::Block {
            unit: u("calc:U-002"),
            question: "Which rounding mode?".into(),
        };
        let mut run = Fx::new(&[CALC])
            .pass("calc", 1, vec![suite()])
            .verdict("calc", 1, actions(vec![block]))
            .start();
        run.drain();
        let publish = run.made("publish calc questions");
        let (end, events, log) = run.finish();
        assert_eq!(log.last().unwrap(), "publish calc questions");
        assert!(!log.contains(&"publish calc".to_string()));
        let publish = publish_input(&publish[0]);
        assert!(!publish.code);
        assert_eq!(
            publish.questions,
            [("U-002".to_string(), "Which rounding mode?".to_string())]
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Judged { block, .. } if block == &["calc:U-002"]))
        );
        let report = end.report.render();
        assert!(
            report.contains("calc   blocked    U-002 asks Q-001: \"Which rounding mode?\"\n"),
            "{report}"
        );
        assert_eq!(end.exit, 2);
    }

    #[test]
    fn an_environment_cause_from_the_judge_blocks_the_sdd() {
        let verdict = Verdict::Actions {
            actions: Vec::new(),
            environment: Some("the database is not running".into()),
        };
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![suite()])
            .verdict("calc", 1, verdict)
            .start()
            .end();
        assert!(
            end.report
                .render()
                .contains("blocked    the database is not running")
        );
    }

    #[test]
    fn a_judge_with_nothing_to_repair_blocks_the_sdd() {
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![suite()])
            .verdict("calc", 1, actions(Vec::new()))
            .start()
            .end();
        assert!(
            end.report
                .render()
                .contains("blocked    the judge found nothing to repair")
        );
    }

    #[test]
    fn repairs_that_change_nothing_block_the_sdd() {
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc:U-001", 2, Sess::noop())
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
    fn a_repair_that_cannot_run_blocks_the_sdd_naming_the_unit() {
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc:U-001", 2, Sess::silent(1000))
            .session("calc:U-001", 3, Sess::silent(1000))
            .start()
            .end();
        let report = end.report.render();
        assert!(
            report.contains("blocked    U-001 session failed twice: no report line"),
            "{report}"
        );
    }

    #[test]
    fn a_repair_that_names_its_environment_blocks_the_sdd() {
        let cause = SessionEnd::Environment {
            cause: "port 5432 is taken".into(),
        };
        let (end, ..) = Fx::new(&[CALC])
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .session("calc:U-001", 2, Sess::ends(cause))
            .start()
            .end();
        assert!(
            end.report
                .render()
                .contains("blocked    port 5432 is taken")
        );
    }

    #[test]
    fn the_repair_cycles_run_out() {
        let (end, _, log) = Fx::new(&[CALC])
            .cycles(1)
            .pass("calc", 1, vec![row(ROW, &["U-001"])])
            .pass("calc", 2, vec![row(ROW, &["U-001"])])
            .start()
            .end();
        assert_eq!(log.iter().filter(|l| l.starts_with("test")).count(), 2);
        let report = end.report.render();
        assert!(
            report.contains(
                "blocked    repair budget spent after 2 test passes: row `pytest tests/test_x.py`"
            ),
            "{report}"
        );
        assert!(report.contains("1 repair cycle"));
        assert_eq!(end.report.figures.failures.repairs, 1);
        assert_eq!(end.report.figures.failures.repairs_fixed, 0);
    }

    #[test]
    fn a_published_upstream_is_reopened_by_a_downstream_repair() {
        let mut run = Fx::new(&[A, B_ON_A])
            .pass("b", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .start();
        run.drain_sessions();
        run.answer_line("test a 1");
        run.answer_line("publish a");
        assert_eq!(run.last_snapshot().sdds["a"].phase, Phase::Published);
        run.answer_line("test b 1");
        assert_eq!(run.waiting(), ["session a:U-001 repair 2"]);
        assert_eq!(run.last_snapshot().sdds["a"].phase, Phase::Generating);
        let (end, events, log) = run.end();
        assert_eq!(
            &log[log.len() - 5..],
            [
                "session a:U-001 repair 2",
                "test a 2",
                "test b 2",
                "publish a",
                "publish b"
            ]
        );
        let attributed = events
            .iter()
            .find(|e| matches!(e, Event::Attributed { .. }))
            .unwrap();
        assert!(
            matches!(attributed, Event::Attributed { sdd, units, placed: Placed::Path, .. }
            if sdd == "b" && units == &["a:U-001"])
        );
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
            .start();
        assert_eq!(run.log(), ["session b:U-001 generate 1"]);
        run.drain();
        let (end, _, log) = run.finish();
        assert_eq!(
            log,
            [
                "session b:U-001 generate 1",
                "test b 1",
                "session a:U-001 repair 1",
                "test a 1",
                "test b 2",
                "publish a",
                "publish b"
            ]
        );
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
            .session("calc:U-001", 2, Sess::noop())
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
    fn a_repair_question_blocks_the_failing_sdd() {
        let (end, ..) = Fx::new(&[A, B_ON_A])
            .pass("b", 1, vec![suite()])
            .place("b", "test", &["a:U-001"])
            .session("a:U-001", 2, Sess::ask("Is zero a valid id?"))
            .start()
            .end();
        let report = end.report.render();
        // the unit's question is published with its own SDD's code
        assert!(
            report.contains("b      blocked    a:U-001 asks Q-001: \"Is zero a valid id?\""),
            "{report}"
        );
        assert!(report.contains("a      published"), "{report}");
    }

    // ---- sessions that fail -----------------------------------------------

    #[test]
    fn a_session_without_a_report_is_retried_once_then_blocked() {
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
                "test calc 1",
                "publish calc"
            ]
        );
        let failed: Vec<(u32, bool)> = events
            .iter()
            .filter_map(|e| match e {
                Event::SessionFailed { attempt, retry, .. } => Some((*attempt, *retry)),
                _ => None,
            })
            .collect();
        assert_eq!(failed, [(1, true), (2, false)]);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Blocked { unit: Some(_), cause, .. }
            if cause == "session failed twice: no report line · log sessions/calc-U-001-2.out"))
        );
        assert_eq!(
            (end.state, end.exit, end.error),
            (RunState::Blocked, 2, None)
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
        let (end, _, log) = Fx::new(&[A, B_ON_A, ("c", &["U-001"], &[])])
            .blocked("a", "lint: U-001 owns nothing")
            .blocked("b", "upstream a is blocked")
            .start()
            .end();
        assert_eq!(log, ["session c:U-001 generate 1", "test c 1", "publish c"]);
        let report = end.report.render();
        assert!(
            report.contains("a      blocked    lint: U-001 owns nothing"),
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
            .session("a:U-001", 2, Sess::noop())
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
                    ..Sess::done()
                },
            )
            .pass(
                "a",
                1,
                vec![row("pytest tests/test_a.py", &["U-001"]), suite()],
            )
            .place("a", "row-1", &["a:U-001", "a:U-002"])
            .verdict(
                "a",
                1,
                actions(vec![repair("a:U-002", "the total is off by one")]),
            )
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
                by_judge: 1,
                across_units: 1,
                repairs_fixed: 2,
                repairs: 2
            }
        );
        assert_eq!(
            f.sessions,
            Sessions {
                total: 5,
                generate: 3,
                repair: 2,
                generate_ran_commands: 1
            }
        );
        assert_eq!(
            (f.wall_seconds, f.generate_seconds, f.test_seconds),
            (12, 3, 7)
        );
        assert_eq!(f.repair_cycles, 1);
        assert_eq!(
            end.report.render(),
            "Complete.
  a      published  a-1  generated 2 · repaired 2 · 2 test passes
  b      published  b-1  generated 1 · 1 test pass
  flaky  b row `pytest tests/test_b.py` failed beside others and passed alone
  note   the primary checkout was left as it is: src/b.py is in the way
first pass  1 of 2 tested SDDs passed their first test pass · 1 of 3 generated units needed no repair
failures    2: 1 attributed by path, 1 by the judge · 1 across units · repairs that fixed their failure: 2 of 2
sessions    5: 3 generate, 2 repair · generate sessions that ran commands: 1
12s · generate 3s · test 7s · 1 repair cycle · $1.35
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
        fn spawn_judge(&self, job: JobId, i: JudgeInput, c: Cancel, tx: Sender<Msg>) {
            self.send(Call::Judge(job, i, c), tx);
        }
        fn spawn_publish(&self, job: JobId, i: PublishInput, tx: Sender<Msg>) {
            self.send(Call::Publish(job, i), tx);
        }
        fn attribute(&self, sdd: &str, r: &TestResult, _: &BTreeSet<UnitRef>) -> Attribution {
            place(&self.places, sdd, r)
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

    impl Run {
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
    }
}
