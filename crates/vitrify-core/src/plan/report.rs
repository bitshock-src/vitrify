//! The plan as `vitrify plan` and `vitrify run` print it: a typed [`Report`]
//! built from a [`Plan`] and what only the binary knows (the harness, the
//! settings, the work branch, the uncommitted files), and its rendering.
//!
//! ```text
//! 3 SDDs · generate 3 units · test 2 SDDs · 1 blocked · harness claude
//!   calc   generate U-004 (C-002 changed), U-005 (unit changed), U-007 (new)
//!          test: code changes
//!   api    test: depends on calc
//!   docs   clean
//!   blocked  calc U-006: Q-003 is open
//!   note     calc U-007: reading set 61.2 of 64.0 KiB
//!   graph    api → calc
//!   supplied calc U-002 from the work branch
//!   uncommitted: specs/calc/contracts/C-002-token-stream.md → commit before vitrify run
//! ```
//!
//! **Headline.** The SDD count, the units that get a session, the SDDs to
//! test, the `blocked` lines, and the harness, or `harness none → vitrify
//! probe` when the probe recorded none that works.
//!
//! **One line per SDD**, in graph order: `generate` with each unit that gets
//! a session and why, then `test: <reason>`, on a line of its own when
//! `generate` came first. A test line names, after `· dirty`, the units whose
//! own files changed without their spec changing, since their rows run too.
//! An SDD with nothing to do is `clean`; a `Draft` SDD, which no run builds,
//! is `draft`; an SDD blocked as a whole is `blocked`.
//!
//! **Blocked.** A unit blocked on a question; an SDD that lint blocks (a cycle
//! among SDDs blocks every SDD on it, printed as the path that closes it);
//! and every SDD downstream of a blocked SDD.
//!
//! **Notes.** A reading set over 90% of its budget; an SDD that leaves out
//! `inputs`; more units needing code than `run.workers` runs at once; no
//! Active SDD.
//!
//! **Graph.** One line, each SDD that depends on others followed by them
//! (`api → calc` reads: api's commands read calc's code), as cycle paths are
//! printed.
//!
//! **Supplied.** The units the work branch carries over, which need no
//! session.
//!
//! **Uncommitted.** Each file under an SDD directory that differs from
//! `HEAD`: a run builds commits, so it does not see them.
//!
//! The JSON form ([`Report`]'s `Serialize`) carries the same content, with
//! fixed field order.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use super::{Plan, SddPlan};
use crate::graph::Graph;
use crate::hash;
use crate::spec::{Diagnostic, Repo, Sdd, SddStatus};

/// An SDD lint blocks, with the cause.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SddBlock {
    /// The slug.
    pub sdd: String,
    /// Why, as a phrase: `cycle a → b → a`.
    pub cause: String,
}

/// The SDDs lint blocks, sorted by slug, one entry each: every SDD on a
/// cycle among SDDs, with the path that closes it.
pub fn lint_blocked(_repo: &Repo, graph: &Graph) -> Vec<SddBlock> {
    let mut out: Vec<SddBlock> = graph
        .cycles()
        .iter()
        .flat_map(|c| {
            c.members.iter().map(move |m| SddBlock {
                sdd: m.clone(),
                cause: format!("cycle {c}"),
            })
        })
        .collect();
    out.sort_by(|a, b| a.sdd.cmp(&b.sdd));
    out.dedup_by(|a, b| a.sdd == b.sdd);
    out
}

/// A spec file the plan cannot be made without, and its fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unreadable {
    /// The file, line and problem.
    pub file: Diagnostic,
    /// The edit or command that fixes it.
    pub fix: String,
}

/// The files that keep a plan from being made: an `sdd.md` at another
/// schema version, a `state.json` that does not parse, and a unit, contract
/// or `decisions.md` file of a bundle that could not be read into the
/// model. Empty when the plan can be made.
pub fn unreadable(repo: &Repo) -> Vec<Unreadable> {
    let fix_file = || "fix the file; `vitrify lint` lists every problem".to_string();
    let mut out = Vec::new();
    for s in &repo.sdds {
        if !s.is_supported() {
            out.push(Unreadable {
                file: Diagnostic {
                    path: s.file.path.clone(),
                    line: None,
                    message: format!("schema_version `{}` is not 4.0", s.schema_version),
                },
                fix: "rewrite the SDD in schema 4.0 and set `schema_version: 4.0` (`vitrify schema sdd`)".into(),
            });
            continue;
        }
        let mut dropped: Vec<&str> = Vec::new();
        if let Some(f) = s.state_file.as_ref().filter(|_| s.state.is_none()) {
            dropped.push(&f.path);
        }
        let decisions = crate::spec::join(&s.dir, "decisions.md");
        if s.decisions.is_none() && repo.tree.get(&decisions).is_some() {
            dropped.push(&decisions);
        }
        for dir in ["units", "contracts"] {
            for e in repo.tree.under(&crate::spec::join(&s.dir, dir)) {
                let modelled = s.units.iter().any(|u| u.file.path == e.path)
                    || s.contracts.iter().any(|c| c.file.path == e.path);
                if !modelled {
                    dropped.push(&e.path);
                }
            }
        }
        for path in dropped {
            let mut file = s
                .diagnostics
                .iter()
                .find(|d| d.path == path)
                .cloned()
                .unwrap_or_else(|| Diagnostic {
                    path: path.to_string(),
                    line: None,
                    message: "the file cannot be read".into(),
                });
            if let Some(m) = file.message.strip_prefix("state.json: ") {
                file.message = m.to_string();
            }
            // an older state.json has its own fix: the upgrade note's
            let fix = if file.message.contains("this vitrify reads format") {
                format!(
                    "delete it, after answering any open question a session raised, then run `vitrify stamp --sdd {}` if its code meets its spec (the 0.11.0 upgrade note)",
                    s.slug
                )
            } else {
                fix_file()
            };
            out.push(Unreadable { file, fix });
        }
    }
    out
}

/// What the report takes besides the plan: what only the binary knows.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// The harness a run would use, or `None` when none is recorded as
    /// working.
    pub harness: Option<String>,
    /// `run.workers`.
    pub workers: usize,
    /// `lint.readset_budget_bytes`.
    pub budget: usize,
    /// The SDDs lint blocks ([`lint_blocked`]).
    pub blocked: Vec<SddBlock>,
    /// The units the work branch supplies, as `(slug, unit id)`.
    pub supplied: Vec<(String, String)>,
    /// The files under SDD directories that differ from `HEAD`, sorted.
    pub uncommitted: Vec<String>,
}

/// The headline's figures.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    /// Every schema 4.0 SDD.
    pub sdds: usize,
    /// The units that get a session.
    pub generate: usize,
    /// The SDDs to test.
    pub test: usize,
    /// The `blocked` lines.
    pub blocked: usize,
}

/// An SDD's state in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SddState {
    /// Units to generate or a test pass to run.
    Work,
    /// Nothing to do.
    Clean,
    /// `status: Draft`: no run builds it.
    Draft,
    /// Blocked as a whole: see the `blocked` lines.
    Blocked,
}

/// A unit that gets a session, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Generate {
    /// `U-###`.
    pub unit: String,
    /// Why it needs code: `new`, `C-002 changed`, `Q-003 resolved`.
    pub reasons: Vec<String>,
}

/// One SDD's line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SddLine {
    /// The slug.
    pub sdd: String,
    pub state: SddState,
    /// The units that get a session.
    pub generate: Vec<Generate>,
    /// Why it needs testing, when it does.
    pub test: Option<String>,
    /// The units whose own files changed while their spec did not.
    pub dirty: Vec<String>,
}

/// A `blocked` line: a unit, or a whole SDD when `unit` is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockedLine {
    pub sdd: String,
    pub unit: Option<String>,
    /// Why: `Q-003 is open`, `cycle a → b → a`, `upstream a is blocked`.
    pub cause: String,
}

/// What a note is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoteKind {
    /// A reading set over 90% of its budget.
    ReadingSet,
    /// An SDD without `inputs`.
    Inputs,
    /// More units need code than `run.workers` runs at once.
    Workers,
    /// No Active SDD.
    NoActive,
}

/// A `note` line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    pub kind: NoteKind,
    pub sdd: Option<String>,
    pub unit: Option<String>,
    pub text: String,
}

/// An SDD and the SDDs its `depends_on` names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edge {
    pub sdd: String,
    /// Upstream first.
    pub depends_on: Vec<String>,
}

/// The units of one SDD the work branch supplies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuppliedLine {
    pub sdd: String,
    pub units: Vec<String>,
}

/// The plan as printed: see the module docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub counts: Counts,
    /// The harness a run would use; `None` prints `harness none → vitrify
    /// probe`.
    pub harness: Option<String>,
    /// One per SDD, in graph order.
    pub sdds: Vec<SddLine>,
    pub blocked: Vec<BlockedLine>,
    pub notes: Vec<Note>,
    /// The SDDs that depend on others, in graph order.
    pub graph: Vec<Edge>,
    pub supplied: Vec<SuppliedLine>,
    pub uncommitted: Vec<String>,
}

fn kib(bytes: usize) -> String {
    format!("{:.1}", bytes as f64 / 1024.0)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Report {
    /// The report of `plan`, made from `repo` and `graph` with `ctx`.
    pub fn build(repo: &Repo, graph: &Graph, plan: &Plan, ctx: Context) -> Report {
        let sdd_of = |s: &SddPlan| repo.sdd(&s.slug).filter(|d| d.is_supported());
        let is_draft = |s: &SddPlan| sdd_of(s).and_then(|d| d.status) == Some(SddStatus::Draft);

        // SDDs blocked by lint, then those downstream of one
        let mut sdd_blocks: BTreeMap<&str, String> = BTreeMap::new();
        for b in &ctx.blocked {
            if plan.sdd(&b.sdd).is_some() {
                sdd_blocks
                    .entry(b.sdd.as_str())
                    .or_insert_with(|| b.cause.clone());
            }
        }
        let direct: Vec<&str> = plan
            .sdds
            .iter()
            .map(|s| s.slug.as_str())
            .filter(|s| sdd_blocks.contains_key(s))
            .collect();
        for s in &plan.sdds {
            if sdd_blocks.contains_key(s.slug.as_str()) {
                continue;
            }
            let up = graph.upstream(&s.slug);
            if let Some(b) = direct.iter().find(|b| up.contains(b)) {
                sdd_blocks.insert(&s.slug, format!("upstream {b} is blocked"));
            }
        }

        let mut sdds = Vec::new();
        let mut blocked = Vec::new();
        let mut notes = Vec::new();
        for s in &plan.sdds {
            let state;
            let mut generate = Vec::new();
            let mut test = None;
            let mut dirty = Vec::new();
            if is_draft(s) {
                state = SddState::Draft;
            } else if let Some(cause) = sdd_blocks.get(s.slug.as_str()) {
                state = SddState::Blocked;
                blocked.push(BlockedLine {
                    sdd: s.slug.clone(),
                    unit: None,
                    cause: cause.clone(),
                });
            } else {
                let supplied = |id: &str| ctx.supplied.iter().any(|(d, u)| *d == s.slug && u == id);
                for u in &s.units {
                    if let Some(b) = &u.blocked {
                        blocked.push(BlockedLine {
                            sdd: s.slug.clone(),
                            unit: Some(u.id.clone()),
                            cause: b.to_string(),
                        });
                    } else if u.wants_session() && !supplied(&u.id) {
                        generate.push(Generate {
                            unit: u.id.clone(),
                            reasons: u.needs_code.iter().map(ToString::to_string).collect(),
                        });
                    } else if u.code_changed && u.needs_code.is_empty() {
                        dirty.push(u.id.clone());
                    }
                }
                test = s.test.as_ref().map(ToString::to_string);
                state = if generate.is_empty() && test.is_none() {
                    SddState::Clean
                } else {
                    SddState::Work
                };
            }
            if state != SddState::Draft
                && let Some(sdd) = sdd_of(s)
            {
                notes.extend(sdd_notes(repo, sdd, ctx.budget));
            }
            sdds.push(SddLine {
                sdd: s.slug.clone(),
                state,
                generate,
                test,
                dirty,
            });
        }

        let generating: usize = sdds.iter().map(|s| s.generate.len()).sum();
        if generating > ctx.workers && ctx.workers > 0 {
            notes.push(Note {
                kind: NoteKind::Workers,
                sdd: None,
                unit: None,
                text: format!(
                    "{generating} units need code and run.workers is {}: set run.workers to {generating} to start them all at once",
                    ctx.workers
                ),
            });
        }
        let active = plan
            .sdds
            .iter()
            .any(|s| sdd_of(s).and_then(|d| d.status) == Some(SddStatus::Active));
        if !active {
            notes.push(Note {
                kind: NoteKind::NoActive,
                sdd: None,
                unit: None,
                text: "no Active SDD, so a run has nothing to build → vitrify brief author, then vitrify new sdd <slug>".into(),
            });
        }

        let graph_edges = plan
            .sdds
            .iter()
            .map(|s| Edge {
                sdd: s.slug.clone(),
                depends_on: graph
                    .depends_on(&s.slug)
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
            })
            .filter(|e| !e.depends_on.is_empty())
            .collect();

        let mut supplied: Vec<SuppliedLine> = Vec::new();
        for s in &plan.sdds {
            let units: Vec<String> = s
                .units
                .iter()
                .filter(|u| {
                    ctx.supplied
                        .iter()
                        .any(|(d, id)| *d == s.slug && *id == u.id)
                })
                .map(|u| u.id.clone())
                .collect();
            if !units.is_empty() {
                supplied.push(SuppliedLine {
                    sdd: s.slug.clone(),
                    units,
                });
            }
        }

        let counts = Counts {
            sdds: plan.sdds.len(),
            generate: generating,
            test: sdds.iter().filter(|s| s.test.is_some()).count(),
            blocked: blocked.len(),
        };
        Report {
            counts,
            harness: ctx.harness,
            sdds,
            blocked,
            notes,
            graph: graph_edges,
            supplied,
            uncommitted: ctx.uncommitted,
        }
    }

    /// Whether a run would do nothing: no unit to generate, no SDD to test.
    pub fn is_complete(&self) -> bool {
        self.counts.generate == 0 && self.counts.test == 0
    }

    /// The headline: `3 SDDs · generate 3 units · test 2 SDDs · 1 blocked ·
    /// harness claude`.
    pub fn headline(&self) -> String {
        let c = &self.counts;
        format!(
            "{} · generate {} · test {} · {} blocked · harness {}",
            plural(c.sdds, "SDD", "SDDs"),
            plural(c.generate, "unit", "units"),
            plural(c.test, "SDD", "SDDs"),
            c.blocked,
            self.harness.as_deref().unwrap_or("none → vitrify probe"),
        )
    }

    /// The report as text, one line per SDD, finding and note, ending in a
    /// newline.
    pub fn render(&self) -> String {
        let mut out = self.headline();
        out.push('\n');
        let width = self.sdds.iter().map(|s| s.sdd.len()).max().unwrap_or(0);
        for s in &self.sdds {
            let mut lines: Vec<String> = Vec::new();
            match s.state {
                SddState::Clean => lines.push("clean".into()),
                SddState::Draft => lines.push("draft".into()),
                SddState::Blocked => lines.push("blocked".into()),
                SddState::Work => {
                    if !s.generate.is_empty() {
                        let units: Vec<String> = s
                            .generate
                            .iter()
                            .map(|g| format!("{} ({})", g.unit, g.reasons.join(", ")))
                            .collect();
                        lines.push(format!("generate {}", units.join(", ")));
                    }
                    if let Some(t) = &s.test {
                        let mut line = format!("test: {t}");
                        if !s.dirty.is_empty() {
                            let _ = write!(line, " · dirty {}", s.dirty.join(", "));
                        }
                        lines.push(line);
                    }
                }
            }
            for (i, l) in lines.iter().enumerate() {
                let slug = if i == 0 { s.sdd.as_str() } else { "" };
                let _ = writeln!(out, "  {slug:<width$}   {l}");
            }
        }
        let subject = |sdd: Option<&str>, unit: Option<&str>| match (sdd, unit) {
            (Some(s), Some(u)) => format!("{s} {u}: "),
            (Some(s), None) => format!("{s}: "),
            _ => String::new(),
        };
        for b in &self.blocked {
            let who = subject(Some(&b.sdd), b.unit.as_deref());
            let _ = writeln!(out, "  blocked  {who}{}", b.cause);
        }
        for n in &self.notes {
            let who = subject(n.sdd.as_deref(), n.unit.as_deref());
            let _ = writeln!(out, "  note     {who}{}", n.text);
        }
        if !self.graph.is_empty() {
            let edges: Vec<String> = self
                .graph
                .iter()
                .map(|e| format!("{} → {}", e.sdd, e.depends_on.join(", ")))
                .collect();
            let _ = writeln!(out, "  graph    {}", edges.join(" · "));
        }
        for s in &self.supplied {
            let _ = writeln!(
                out,
                "  supplied {} {} from the work branch",
                s.sdd,
                s.units.join(", ")
            );
        }
        for p in &self.uncommitted {
            let _ = writeln!(out, "  uncommitted: {p} → commit before vitrify run");
        }
        out
    }

    /// The report as JSON: fixed field order, two-space indents, a final
    /// newline.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).unwrap_or_default();
        s.push('\n');
        s
    }
}

/// The notes of one SDD: each unit whose reading set is over 90% of
/// `budget`, then a missing `inputs`.
fn sdd_notes(repo: &Repo, sdd: &Sdd, budget: usize) -> Vec<Note> {
    let mut out = Vec::new();
    for u in &sdd.units {
        let rs = hash::reading_set(repo, sdd, u, budget);
        if rs.bytes * 10 > budget * 9 {
            let mut text = format!("reading set {} of {} KiB", kib(rs.bytes), kib(budget));
            if rs.over_budget() {
                text.push_str(", over budget");
            }
            out.push(Note {
                kind: NoteKind::ReadingSet,
                sdd: Some(sdd.slug.clone()),
                unit: Some(u.id.clone()),
                text,
            });
        }
    }
    if sdd.inputs.is_none() {
        out.push(Note {
            kind: NoteKind::Inputs,
            sdd: Some(sdd.slug.clone()),
            unit: None,
            text: "`inputs` left out: any change outside the scope roots re-tests this SDD".into(),
        });
    }
    out
}
