//! The report a run ends with: its figures, and the one renderer that turns
//! them into the text `vitrify run` prints, `report.txt` keeps and
//! `vitrify status` shows again.

use serde::{Deserialize, Serialize};

use super::snapshot::RunState;

/// How the run ended, as the report's first line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Complete,
    Blocked,
    /// Stopped by a signal; the next run resumes from the work branch.
    Interrupted,
    /// Stopped by an error, named on the last line of stderr.
    Failed,
}

impl Verdict {
    /// The verdict of a run that ended in `state`.
    pub fn of(state: RunState) -> Verdict {
        match state {
            RunState::Complete => Verdict::Complete,
            RunState::Interrupted => Verdict::Interrupted,
            RunState::Failed => Verdict::Failed,
            RunState::Blocked | RunState::Running => Verdict::Blocked,
        }
    }
}

/// What became of one SDD.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case")]
pub enum Outcome {
    /// Its code reached mainline in this run.
    Published {
        commit: String,
        /// Units that got a generate session.
        generated: u32,
        /// Units that got a repair session.
        repaired: u32,
        test_passes: u32,
    },
    /// It stopped; `detail` is the cause, e.g. `U-004 asks Q-012: "…"`.
    Blocked {
        detail: String,
        /// The units its failing pass points to, as leads.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        leads: Vec<String>,
        /// Its handoff bundle, relative to the repository root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bundle: Option<String>,
    },
    /// Nothing to do: its records held.
    Clean,
}

/// One SDD's line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SddLine {
    pub slug: String,
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// A row that failed beside other commands and passed alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flaky {
    pub sdd: String,
    pub command: String,
}

/// The `first pass` line's numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstPass {
    /// SDDs that had a test pass in this run.
    pub tested: u32,
    /// Of those, SDDs whose first pass passed.
    pub passed_first: u32,
    /// Units that got a generate session.
    pub generated_units: u32,
    /// Of those, units that needed no repair.
    pub needed_no_repair: u32,
}

/// The `failures` line's numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failures {
    /// Failing steps acted on in this run, handed off or not.
    pub total: u32,
    /// Of those, placed on units by the paths and rows they name: leads.
    pub by_path: u32,
    /// Of those, placed on no unit.
    pub unplaced: u32,
    /// Attributed to more than one unit, or to a unit other than the one whose row failed.
    pub across_units: u32,
    /// Repair sessions whose every given check passed in the SDD's next test pass.
    pub repairs_fixed: u32,
    /// Repair sessions that were followed by a test pass.
    pub repairs: u32,
}

/// The `sessions` line's numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sessions {
    pub total: u32,
    pub generate: u32,
    pub repair: u32,
    /// Checks sessions ran through `vitrify check`, refused ones included.
    pub checks: u32,
    /// Of those, refused: their last run took longer than the cap.
    pub checks_refused: u32,
    /// Of those, cut off at the cap.
    pub checks_capped: u32,
    /// Commands sessions ran outside `vitrify check` and `vitrify note`:
    /// none can run under Claude Code; where a role's shell is not
    /// confined, this measures the bypass.
    pub outside: u32,
}

/// The `reported` line's numbers: what sessions' reports said, with any
/// outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    pub problems: u32,
    pub decisions: u32,
    pub questions: u32,
}

/// Every number of the report; `run.json` and the `run-ended` event carry
/// them as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    pub first_pass: FirstPass,
    pub failures: Failures,
    pub sessions: Sessions,
    #[serde(default)]
    pub reported: Reported,
    pub wall_seconds: u64,
    pub generate_seconds: u64,
    pub test_seconds: u64,
    pub repair_cycles: u32,
    /// The sum of what the harness reported, when it reported any.
    pub cost_usd: Option<f64>,
}

/// One role's model, effort, brief and tools, as a run used them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleLine {
    pub role: String,
    pub model: String,
    pub effort: String,
    pub brief: String,
    pub tools: Vec<String>,
}

impl RoleLine {
    /// `generate opus/medium lean`.
    pub fn short(&self) -> String {
        let model = if self.model.is_empty() {
            "default"
        } else {
            &self.model
        };
        let effort = if self.effort.is_empty() {
            String::new()
        } else {
            format!("/{}", self.effort)
        };
        format!("{} {model}{effort} {}", self.role, self.brief)
    }

    /// The short form with its tools, as the run's header shows it:
    /// `generate opus/medium lean files,check,agents`.
    pub fn full(&self) -> String {
        let tools = if self.tools.is_empty() {
            "no tools".to_string()
        } else {
            self.tools.join(",")
        };
        format!("{} {tools}", self.short())
    }
}

/// The work branch a run left: its head and the mainline commit it was
/// built on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkRef {
    pub head: String,
    pub base: String,
}

/// The report: a verdict, a line per SDD, the flaky rows, notes, and the figures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub verdict: Verdict,
    /// `repair`, or `handoff` for `vitrify run --handoff`.
    #[serde(default)]
    pub mode: String,
    pub sdds: Vec<SddLine>,
    #[serde(default)]
    pub flaky: Vec<Flaky>,
    /// Lines for anything else a person should know, such as a primary
    /// checkout left as it was.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The work branch the run left, kept after a run that did not
    /// complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkRef>,
    /// Each role's model, effort, brief and tools.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<RoleLine>,
    pub figures: Figures,
}

/// `1 file`, `2 files`.
pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `45s`, `12m05s`, `1h02m05s`.
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{h}h{m:02}m{s:02}s")
    } else if m > 0 {
        format!("{m}m{s:02}s")
    } else {
        format!("{s}s")
    }
}

impl Report {
    /// The text of the report, ending in a newline.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(match self.verdict {
            Verdict::Complete => "Complete.\n",
            Verdict::Blocked => "Blocked.\n",
            Verdict::Interrupted => "Interrupted.\n",
            Verdict::Failed => "Failed.\n",
        });
        // labels and slugs share one column; the outcome word has its own
        let label = self
            .sdds
            .iter()
            .map(|s| s.slug.chars().count())
            .chain([5])
            .max()
            .unwrap_or(5);
        for sdd in &self.sdds {
            let line = match &sdd.outcome {
                Outcome::Published {
                    commit,
                    generated,
                    repaired,
                    test_passes,
                } => {
                    let mut parts = Vec::new();
                    if *generated > 0 {
                        parts.push(format!("generated {generated}"));
                    }
                    if *repaired > 0 {
                        parts.push(format!("repaired {repaired}"));
                    }
                    if *test_passes > 0 {
                        parts.push(count(*test_passes as usize, "test pass", "test passes"));
                    }
                    let short = commit.get(..7).unwrap_or(commit);
                    let mut line = format!("{:<label$}  {:<9}  {short}", sdd.slug, "published");
                    if !parts.is_empty() {
                        line.push_str("  ");
                        line.push_str(&parts.join(" · "));
                    }
                    line
                }
                Outcome::Blocked {
                    detail,
                    leads,
                    bundle,
                } => {
                    let mut line = format!("{:<label$}  {:<9}  {detail}", sdd.slug, "blocked");
                    if !leads.is_empty() {
                        line.push_str(&format!(" · leads {}", leads.join(", ")));
                    }
                    if let Some(bundle) = bundle {
                        line.push_str(&format!(" · {bundle}"));
                    }
                    line
                }
                Outcome::Clean => format!("{:<label$}  clean", sdd.slug),
            };
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
        for f in &self.flaky {
            out.push_str(&format!(
                "  {:<label$}  {} row `{}` failed beside others and passed alone\n",
                "flaky", f.sdd, f.command
            ));
        }
        for note in &self.notes {
            out.push_str(&format!("  {:<label$}  {note}\n", "note"));
        }
        if let Some(work) = &self.work {
            let short = work.head.get(..7).unwrap_or(&work.head);
            out.push_str(&format!(
                "  {:<label$}  refs/vitrify/work at {short} (kept)\n",
                "work"
            ));
        }
        let f = &self.figures;
        out.push_str(&format!(
            "first pass  {} of {} tested SDDs passed their first test pass · {} of {} generated units needed no repair\n",
            f.first_pass.passed_first,
            f.first_pass.tested,
            f.first_pass.needed_no_repair,
            f.first_pass.generated_units,
        ));
        out.push_str(&format!(
            "failures    {}: {} placed by path, {} unplaced · {} across units · repairs that fixed their failure: {} of {}\n",
            f.failures.total,
            f.failures.by_path,
            f.failures.unplaced,
            f.failures.across_units,
            f.failures.repairs_fixed,
            f.failures.repairs,
        ));
        out.push_str(&format!(
            "sessions    {}: {} generate, {} repair · checks {} ({} refused, {} capped) · commands outside vitrify check {}\n",
            f.sessions.total,
            f.sessions.generate,
            f.sessions.repair,
            f.sessions.checks,
            f.sessions.checks_refused,
            f.sessions.checks_capped,
            f.sessions.outside,
        ));
        out.push_str(&format!(
            "reported    problems {} · decisions {} · questions {}\n",
            f.reported.problems, f.reported.decisions, f.reported.questions,
        ));
        if !self.roles.is_empty() {
            let roles: Vec<String> = self.roles.iter().map(RoleLine::short).collect();
            out.push_str(&format!("roles       {}\n", roles.join(" · ")));
        }
        out.push_str(&format!(
            "{} · generate {} · test {} · {}",
            duration(f.wall_seconds),
            duration(f.generate_seconds),
            duration(f.test_seconds),
            count(f.repair_cycles as usize, "repair cycle", "repair cycles"),
        ));
        if let Some(cost) = f.cost_usd {
            out.push_str(&format!(" · ${cost:.2}"));
        }
        out.push('\n');
        out
    }
}
