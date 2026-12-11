//! The state of every unit and SDD, computed from the tree and each SDD's
//! `state.json`, and the priority a run dispatches units by.
//!
//! **Units.** A unit *needs code* when it has no trace, when its trace does
//! not match (its spec, or a pre-written test its rows name, changed), or
//! when every question its recorded `blocked` names has been resolved. It is *dirty*
//! when it needs code or its code hash differs from the recorded `code`. It
//! is *blocked*, and gets no session, when its text has `OPEN(Q-###)` for
//! an open question, or when `blocked` names an open question and its trace
//! matches. A unit that is not dirty is *clean*.
//!
//! **SDDs.** An SDD *needs testing* when its test key differs from the
//! recorded `test.key`, or when a unit of it or of an upstream SDD needs
//! code and is not blocked, since that code moves the key once it lands.
//! The reason is the first that applies of: `never tested` (no test
//! record), `code changes` (a unit of its own is dirty), `depends on <slug>`
//! (the first upstream SDD, upstream first, with a dirty unit), `inputs
//! changed`.
//!
//! **Priority.** A unit's priority is the longest recorded `test.seconds`
//! among its own SDD and the SDDs downstream of it that need testing. Units
//! are dispatched by priority, highest first, then upstream first, then by
//! slug and unit id.
//!
//! **Report.** [`Report`] is the plan as `vitrify plan` and `vitrify run`
//! print it (see [`report`]).

pub mod report;

pub use report::{
    BlockedLine, Context, Counts, Edge, Generate, Note, NoteKind, Report, SddBlock, SddLine,
    SddState, SuppliedLine, Unreadable, lint_blocked, unreadable,
};

use std::fmt;

use crate::graph::Graph;
use crate::hash::{self, DefaultInputs, GlobalRegions, TraceChange};
use crate::spec::{Repo, Sdd, Unit};
use crate::state::Trace;

/// Why a unit needs code.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase", tag = "kind", content = "detail")]
pub enum Reason {
    /// No trace is recorded.
    New,
    /// A trace entry changed, was added or was removed.
    Trace(TraceChange),
    /// Every question recorded in `blocked` has been resolved: the ids,
    /// joined with `, `.
    Resolved(String),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::New => f.write_str("new"),
            Reason::Trace(c) => c.fmt(f),
            Reason::Resolved(q) => write!(f, "{q} resolved"),
        }
    }
}

/// Why a unit gets no session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase", tag = "by", content = "question")]
pub enum Blocked {
    /// Its text has `OPEN(Q-###)` for this open question.
    Open(String),
    /// A session raised this question, still open, and its trace matches.
    Raised(String),
}

impl Blocked {
    /// The question.
    pub fn question(&self) -> &str {
        match self {
            Blocked::Open(q) | Blocked::Raised(q) => q,
        }
    }
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is open", self.question())
    }
}

/// A unit's state in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitStatus {
    /// Blocked on a question.
    Blocked,
    /// Needs a session.
    NeedsCode,
    /// Its code changed since its SDD last passed; its rows run next pass.
    Dirty,
    /// Nothing to do.
    Clean,
}

/// One unit's state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnitPlan {
    /// `U-###`.
    pub id: String,
    /// Why it needs code; empty when it does not.
    pub needs_code: Vec<Reason>,
    /// Whether its code hash differs from the recorded `code`.
    pub code_changed: bool,
    /// Why it gets no session, when it is blocked.
    pub blocked: Option<Blocked>,
    /// Its current trace.
    pub trace: Trace,
    /// Its current code hash.
    pub code: String,
    /// Its priority: see the module docs.
    pub priority: u64,
}

impl UnitPlan {
    /// Whether it needs code and can get a session.
    pub fn wants_session(&self) -> bool {
        !self.needs_code.is_empty() && self.blocked.is_none()
    }

    /// Whether it is dirty: it needs code or its code changed.
    pub fn is_dirty(&self) -> bool {
        !self.needs_code.is_empty() || self.code_changed
    }

    /// Whether its rows run in its SDD's next test pass: dirty, not blocked.
    pub fn runs_rows(&self) -> bool {
        self.is_dirty() && self.blocked.is_none()
    }

    /// Its state in one word; blocked comes first, then needs code, dirty,
    /// clean.
    pub fn status(&self) -> UnitStatus {
        if self.blocked.is_some() {
            UnitStatus::Blocked
        } else if !self.needs_code.is_empty() {
            UnitStatus::NeedsCode
        } else if self.code_changed {
            UnitStatus::Dirty
        } else {
            UnitStatus::Clean
        }
    }
}

/// Why an SDD needs testing.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "sdd")]
pub enum TestReason {
    /// It has no test record.
    NeverTested,
    /// A unit of its own is dirty.
    CodeChanges,
    /// This upstream SDD has a dirty unit.
    DependsOn(String),
    /// Something else its key covers changed: an input, a command, a row.
    InputsChanged,
}

impl fmt::Display for TestReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TestReason::NeverTested => f.write_str("never tested"),
            TestReason::CodeChanges => f.write_str("code changes"),
            TestReason::DependsOn(s) => write!(f, "depends on {s}"),
            TestReason::InputsChanged => f.write_str("inputs changed"),
        }
    }
}

/// One SDD's state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SddPlan {
    /// The slug.
    pub slug: String,
    /// Its position in the graph order.
    pub rank: usize,
    /// Its current test key.
    pub test_key: String,
    /// The recorded `test.key`.
    pub recorded_key: Option<String>,
    /// The recorded `test.seconds`, 0 without a record.
    pub seconds: u64,
    /// Why it needs testing, when it does.
    pub test: Option<TestReason>,
    /// Its units, by id.
    pub units: Vec<UnitPlan>,
}

impl SddPlan {
    /// The unit with this id.
    pub fn unit(&self, id: &str) -> Option<&UnitPlan> {
        self.units.iter().find(|u| u.id == id)
    }
}

/// The state of every schema 4.0 SDD, upstream first.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Plan {
    /// The SDDs, in graph order.
    pub sdds: Vec<SddPlan>,
}

impl Plan {
    /// The SDD with this slug.
    pub fn sdd(&self, slug: &str) -> Option<&SddPlan> {
        self.sdds.iter().find(|s| s.slug == slug)
    }

    /// Every unit that wants a session, as `(slug, unit id)`, in dispatch
    /// order: priority, highest first; then upstream first; then slug and
    /// unit id.
    pub fn dispatch_order(&self) -> Vec<(&str, &str)> {
        let mut v: Vec<(&SddPlan, &UnitPlan)> = self
            .sdds
            .iter()
            .flat_map(|s| {
                s.units
                    .iter()
                    .filter(|u| u.wants_session())
                    .map(move |u| (s, u))
            })
            .collect();
        v.sort_by(|(sa, ua), (sb, ub)| {
            ub.priority
                .cmp(&ua.priority)
                .then(sa.rank.cmp(&sb.rank))
                .then(sa.slug.cmp(&sb.slug))
                .then(ua.id.cmp(&ub.id))
        });
        v.into_iter()
            .map(|(s, u)| (s.slug.as_str(), u.id.as_str()))
            .collect()
    }
}

/// The state of one unit, before priorities.
pub fn unit_plan(repo: &Repo, sdd: &Sdd, unit: &Unit, regions: &GlobalRegions) -> UnitPlan {
    let trace = hash::trace(repo, sdd, unit);
    let code = hash::code_hash(&repo.tree, unit);
    let rec = sdd.state.as_ref().and_then(|s| s.unit(&unit.id));
    let mut needs_code = match rec.and_then(|r| r.trace.as_ref()) {
        None => vec![Reason::New],
        Some(t) => hash::trace_changes(t, &trace, &sdd.global_region, regions)
            .into_iter()
            .map(Reason::Trace)
            .collect(),
    };
    let mut blocked = unit
        .open
        .iter()
        .find(|m| sdd.is_open(&m.question))
        .map(|m| Blocked::Open(m.question.clone()));
    let raised = rec.map(|r| r.blocked.as_slice()).unwrap_or_default();
    if !raised.is_empty() && needs_code.is_empty() {
        match raised.iter().find(|q| sdd.is_open(q)) {
            Some(q) => blocked = blocked.or(Some(Blocked::Raised(q.clone()))),
            None => needs_code.push(Reason::Resolved(raised.join(", "))),
        }
    }
    let code_changed = rec.and_then(|r| r.code.as_deref()) != Some(code.as_str());
    UnitPlan {
        id: unit.id.clone(),
        needs_code,
        code_changed,
        blocked,
        trace,
        code,
        priority: 0,
    }
}

/// The state of every schema 4.0 SDD of `repo` and of each of its units.
/// `regions` holds the recorded `sdd.md` blobs traces refer to (see
/// [`GlobalRegions::load`]).
pub fn plan(repo: &Repo, graph: &Graph, regions: &GlobalRegions) -> Plan {
    let defaults = DefaultInputs::new(repo);
    let mut sdds: Vec<SddPlan> = Vec::new();
    for slug in graph.order() {
        let Some(sdd) = repo.sdd(slug).filter(|s| s.is_supported()) else {
            continue;
        };
        let test = sdd.state.as_ref().and_then(|s| s.test.as_ref());
        sdds.push(SddPlan {
            slug: sdd.slug.clone(),
            rank: graph.rank(slug).unwrap_or(usize::MAX),
            test_key: hash::test_key(repo, graph, sdd, &defaults),
            recorded_key: test.map(|t| t.key.clone()),
            seconds: test.map_or(0, |t| t.seconds),
            test: None,
            units: sdd
                .units
                .iter()
                .map(|u| unit_plan(repo, sdd, u, regions))
                .collect(),
        });
    }

    let find = |sdds: &[SddPlan], slug: &str| sdds.iter().position(|s| s.slug == slug);
    let dirty = |s: &SddPlan| s.units.iter().any(|u| u.runs_rows());
    let pending = |s: &SddPlan| s.units.iter().any(UnitPlan::wants_session);
    let reasons: Vec<Option<TestReason>> = sdds
        .iter()
        .map(|s| {
            let upstream: Vec<&SddPlan> = graph
                .upstream(&s.slug)
                .into_iter()
                .filter_map(|u| find(&sdds, u).map(|i| &sdds[i]))
                .collect();
            let key_changed = s.recorded_key.as_deref() != Some(s.test_key.as_str());
            if !key_changed && !pending(s) && !upstream.iter().any(|u| pending(u)) {
                None
            } else if s.recorded_key.is_none() {
                Some(TestReason::NeverTested)
            } else if dirty(s) {
                Some(TestReason::CodeChanges)
            } else if let Some(u) = upstream.iter().find(|u| dirty(u)) {
                Some(TestReason::DependsOn(u.slug.clone()))
            } else {
                Some(TestReason::InputsChanged)
            }
        })
        .collect();
    for (s, r) in sdds.iter_mut().zip(reasons) {
        s.test = r;
    }

    let priorities: Vec<u64> = sdds
        .iter()
        .map(|s| {
            std::iter::once(s.slug.as_str())
                .chain(graph.downstream(&s.slug))
                .filter_map(|d| find(&sdds, d).map(|i| &sdds[i]))
                .filter(|d| d.test.is_some())
                .map(|d| d.seconds)
                .max()
                .unwrap_or(0)
        })
        .collect();
    for (s, p) in sdds.iter_mut().zip(priorities) {
        for u in &mut s.units {
            u.priority = p;
        }
    }
    Plan { sdds }
}
