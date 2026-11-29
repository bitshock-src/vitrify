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
    /// It stopped; `detail` is the whole text after `blocked`, e.g.
    /// `U-004 asks Q-012: "…" (specs/web/decisions.md)`.
    Blocked { detail: String },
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
    /// Failures attributed in this run.
    pub total: u32,
    pub by_path: u32,
    pub by_judge: u32,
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
    /// Generate sessions that ran at least one shell command.
    pub generate_ran_commands: u32,
}

/// Every number of the report; `run.json` and the `run-ended` event carry
/// them as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    pub first_pass: FirstPass,
    pub failures: Failures,
    pub sessions: Sessions,
    pub wall_seconds: u64,
    pub generate_seconds: u64,
    pub test_seconds: u64,
    pub repair_cycles: u32,
    /// The sum of what the harness reported, when it reported any.
    pub cost_usd: Option<f64>,
}

/// The report: a verdict, a line per SDD, the flaky rows, notes, and the figures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub verdict: Verdict,
    pub sdds: Vec<SddLine>,
    #[serde(default)]
    pub flaky: Vec<Flaky>,
    /// Lines for anything else a person should know, such as a primary
    /// checkout left as it was.
    #[serde(default)]
    pub notes: Vec<String>,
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
                Outcome::Blocked { detail } => {
                    format!("{:<label$}  {:<9}  {detail}", sdd.slug, "blocked")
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
        let f = &self.figures;
        out.push_str(&format!(
            "first pass  {} of {} tested SDDs passed their first test pass · {} of {} generated units needed no repair\n",
            f.first_pass.passed_first,
            f.first_pass.tested,
            f.first_pass.needed_no_repair,
            f.first_pass.generated_units,
        ));
        out.push_str(&format!(
            "failures    {}: {} attributed by path, {} by the judge · {} across units · repairs that fixed their failure: {} of {}\n",
            f.failures.total,
            f.failures.by_path,
            f.failures.by_judge,
            f.failures.across_units,
            f.failures.repairs_fixed,
            f.failures.repairs,
        ));
        out.push_str(&format!(
            "sessions    {}: {} generate, {} repair · generate sessions that ran commands: {}\n",
            f.sessions.total,
            f.sessions.generate,
            f.sessions.repair,
            f.sessions.generate_ran_commands,
        ));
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
