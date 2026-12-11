//! Filling the generate and repair briefs into session prompts, and parsing
//! what the sessions answer.
//!
//! A prompt is the brief followed by the evidence, built from plain typed
//! inputs. Its first line is a marker, `vitrify generate <slug>:<U-###>`,
//! `vitrify repair <slug>:<U-###>` or `vitrify repair <slug>` (a repair of a
//! whole SDD's failure), from which a stand-in session finds its role and
//! subject ([`parse_marker`]).
//!
//! A session ends its reply with one JSON line, a [`SessionReport`]. The
//! parser looks for the last JSON object that carries `outcome`, so a code
//! fence or prose around the line does no harm, and is strict about the
//! fields.

use serde_json::{Map, Value};

use crate::content::{self, BRIEFS, Brief, BriefFlags, Settings};

/// A part of a unit's reading set, headed in the prompt by its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingPart {
    pub path: String,
    pub text: String,
}

/// What changed in one file of a unit's trace since the text its code was
/// generated from, as a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub diff: String,
}

/// What a generate or repair session is given about its unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitPrompt {
    /// The SDD's slug.
    pub slug: String,
    /// The unit's id, `U-004`.
    pub unit: String,
    pub title: String,
    pub sdd_title: String,
    /// The TDD's path, which holds the reasons the spec cites.
    pub tdd: Option<String>,
    /// The globs the unit owns.
    pub owns: Vec<String>,
    /// The whole reading set, in order.
    pub reading_set: Vec<ReadingPart>,
    /// Paths of the pre-written tests the unit's rows name.
    pub tests: Vec<String>,
    /// The diff of each changed file of the unit's trace; empty for a first
    /// generation.
    pub changes: Vec<FileChange>,
    /// Why the last session of this unit ended, when one did without
    /// landing.
    pub previous: Option<PreviousAttempt>,
    /// What the session may check through `vitrify check`; `None` when its
    /// role has no check tool in this run.
    pub checks: Option<Checks>,
    /// The notes of the SDD and its upstream SDDs, newest last.
    pub notes: Vec<String>,
    /// How the brief is filled.
    pub brief: BriefFill,
}

/// How a session's brief is filled: its variant, whether the session may
/// hand work to subagents, and the settings the brief names. Whether it
/// has `vitrify check` follows the prompt's `checks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefFill {
    /// The strict variant; the lean one otherwise.
    pub strict: bool,
    pub agents: bool,
    pub stall_seconds: u64,
    pub check_seconds: u64,
    pub repair_cycles: u32,
}

impl Default for BriefFill {
    /// The lean variant, no subagents, and the shipped settings.
    fn default() -> BriefFill {
        BriefFill {
            strict: false,
            agents: false,
            stall_seconds: 300,
            check_seconds: 90,
            repair_cycles: 5,
        }
    }
}

/// One command a session may run through `vitrify check <label>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckLabel {
    pub label: String,
    pub command: String,
    /// Its last duration on this machine (`1m05s`); `None` when it has not
    /// run yet.
    pub last: Option<String>,
}

/// A contract the unit consumes, and whether its producer has landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProducerState {
    /// `C-001` or `payments:C-004`.
    pub contract: String,
    /// `calc:U-001`, or `external`.
    pub producer: String,
    /// Whether its code is on the work branch; `None` for an external one.
    pub landed: Option<bool>,
}

/// The `## Checks` section: what `vitrify check` runs for the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checks {
    /// The SDD's `check` command, run by a bare `vitrify check`.
    pub check: Option<String>,
    pub labels: Vec<CheckLabel>,
    /// `run.check_seconds`, as a duration (`1m30s`).
    pub cap: String,
    /// For a generate session: the producers of the contracts it consumes.
    pub producers: Vec<ProducerState>,
}

/// Why the last session of a subject ended without landing, and the work it
/// left: a retry hears it, so it neither repeats the mistake nor redoes the
/// work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviousAttempt {
    /// The cause, as one or more lines: a report line's parse error with
    /// what to correct, an exit status with the stderr tail, or a stop for
    /// silence with the last lines of output.
    pub cause: String,
    /// The paths the kept work changed, which the worktree now holds as
    /// uncommitted changes; empty when nothing was kept.
    pub kept: Vec<String>,
    /// For kept work: the files of the unit's reading set that changed
    /// since that work was written; `None` when that is not known.
    pub spec_changed: Option<Vec<String>>,
}

/// One failing step of a test pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Failure {
    /// `bootstrap`, `build`, `lint`, `test`, or a Verification row's label.
    pub step: String,
    pub command: String,
    /// The exit status; `None` when the command was killed or timed out.
    pub status: Option<i32>,
    /// How long it took in the failing pass (`1m05s`).
    pub duration: Option<String>,
    /// The end of the step's output.
    pub output_tail: String,
}

/// What a repair of one unit is given (`vitrify repair <slug>:<U-###>`):
/// its unit with its reading set inline, the failure, and the agent's hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairPrompt {
    pub unit: UnitPrompt,
    /// The failing steps it is to fix.
    pub failures: Vec<Failure>,
    /// The agent's hint.
    pub hint: Option<String>,
}

/// A unit in a repair's scope: what it owns and the paths of its reading
/// set, which the session reads in its worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeUnit {
    /// `calc:U-004`.
    pub unit: String,
    pub title: String,
    pub owns: Vec<String>,
    pub reading: Vec<String>,
}

/// The units one failing step points to: a lead, never a verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lead {
    pub step: String,
    pub units: Vec<String>,
}

/// An earlier session of the run, as a repair hears of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Earlier {
    /// `calc:U-004 generate 1`.
    pub session: String,
    pub outcome: String,
    pub notes: String,
    pub decisions: Vec<String>,
    pub problems: Vec<String>,
    pub landed: Vec<String>,
    /// The diff of its landing, bounded, ending with the commit that holds
    /// the rest when it was cut.
    pub diff: String,
}

/// What a repair of a whole SDD's failure is given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SddRepairPrompt {
    pub slug: String,
    pub sdd_title: String,
    /// The TDD's path, which holds the reasons the spec cites.
    pub tdd: Option<String>,
    pub failures: Vec<Failure>,
    /// Build failed: Lint ran, Test and the rows did not.
    pub build_failed: bool,
    pub leads: Vec<Lead>,
    /// The units of the SDD and its upstream SDDs, whose paths it may change.
    pub scope: Vec<ScopeUnit>,
    /// Repair session `cycle` of `cycles`; `cycles` 0 outside a run.
    pub cycle: u32,
    pub cycles: u32,
    pub earlier: Vec<Earlier>,
    pub previous: Option<PreviousAttempt>,
    pub checks: Option<Checks>,
    pub notes: Vec<String>,
    /// The agent's hint (`vitrify repair --hint`).
    pub hint: Option<String>,
    /// How the brief is filled.
    pub brief: BriefFill,
}

/// The role a prompt's first line names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Generate,
    Repair,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Generate => "generate",
            Role::Repair => "repair",
        }
    }
}

/// What a prompt's first line says: the role, the SDD, and the unit, except
/// for a repair of a whole SDD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub role: Role,
    pub slug: String,
    pub unit: Option<String>,
}

/// Reads the marker off the first line of `prompt`.
pub fn parse_marker(prompt: &str) -> Option<Marker> {
    let first = prompt.lines().next()?;
    let rest = first.strip_prefix("vitrify ")?;
    let (role, subject) = rest.split_once(' ')?;
    match role {
        "generate" | "repair" if subject.contains(':') => {
            let (slug, unit) = split_unit_ref(subject)?;
            Some(Marker {
                role: if role == "generate" {
                    Role::Generate
                } else {
                    Role::Repair
                },
                slug: slug.to_string(),
                unit: Some(unit.to_string()),
            })
        }
        "repair" if is_slug(subject) => Some(Marker {
            role: Role::Repair,
            slug: subject.to_string(),
            unit: None,
        }),
        _ => None,
    }
}

/// Splits `calc:U-004` into `("calc", "U-004")`; `None` when it is not one.
pub fn split_unit_ref(text: &str) -> Option<(&str, &str)> {
    let (slug, unit) = text.split_once(':')?;
    (is_slug(slug) && is_unit_id(unit)).then_some((slug, unit))
}

fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_unit_id(text: &str) -> bool {
    text.strip_prefix("U-")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Brief `task` filled for a session: its variant and tool blocks, and the
/// settings it names.
fn brief_body(task: &str, fill: &BriefFill, check: bool) -> String {
    let brief: Option<&Brief> = BRIEFS.iter().find(|b| b.task == task);
    let body = brief.map_or("", |b| b.asset.body);
    let flags = BriefFlags {
        strict: fill.strict,
        check,
        agents: fill.agents,
    };
    let settings: Settings = [
        ("run.stall_seconds", fill.stall_seconds.to_string()),
        ("run.check_seconds", fill.check_seconds.to_string()),
        ("run.repair_cycles", fill.repair_cycles.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let body = content::fill_settings(&content::fill_blocks(body, &flags), &settings);
    body.trim_end_matches('\n').to_string()
}

/// The prompt of a generate session.
pub fn generate_prompt(input: &UnitPrompt) -> String {
    let mut out = format!(
        "vitrify generate {}:{}\n\n{}\n\n",
        input.slug,
        input.unit,
        brief_body("generate", &input.brief, input.checks.is_some())
    );
    unit_section(&mut out, input);
    previous_section(&mut out, input.previous.as_ref());
    checks_section(&mut out, input.checks.as_ref());
    notes_section(&mut out, &input.notes);
    tail_sections(&mut out, input);
    out
}

/// The `## Checks` section.
pub fn checks_section(out: &mut String, checks: Option<&Checks>) {
    out.push_str("## Checks\n\n");
    let Some(c) = checks else {
        out.push_str(
            "This session has no check tool: the test phase checks the code once it has landed.\n\n",
        );
        return;
    };
    out.push_str(
        "Run these through your shell tool. Each holds one of the run's command slots while it runs.\n\n",
    );
    match &c.check {
        Some(check) => out.push_str(&format!(
            "- `vitrify check`: shows what will land and what will be dropped, then runs `{check}` on your owned files.\n"
        )),
        None => out.push_str(
            "- `vitrify check`: shows what will land and what will be dropped; the SDD has no check command.\n",
        ),
    }
    out.push_str("- `vitrify check <label>`: runs one of these commands:\n");
    for l in &c.labels {
        let last = match &l.last {
            Some(d) => format!("last took {d}"),
            None => "not run yet".to_string(),
        };
        out.push_str(&format!("  - `{}`: `{}` ({last})\n", l.label, l.command));
    }
    out.push_str(
        "- `vitrify check -- <command>`: runs a narrowed command, such as one test file or one test.\n",
    );
    out.push_str("- `vitrify note \"<text>\"`: leaves a note for the sessions after you; `vitrify note` reads them.\n\n");
    out.push_str(&format!(
        "A command is cut off at {}, and refused when its last run took longer: the test phase runs every row \
         again once all units have landed, so run one here only when it is fast and the units it needs have \
         landed. A narrowed command that runs git is refused: landing owns the work branch.\n\n",
        c.cap
    ));
    if !c.producers.is_empty() {
        out.push_str("The producers of the contracts you consume:\n");
        for p in &c.producers {
            let state = match p.landed {
                Some(true) => "landed: its code is in your worktree",
                Some(false) => "not landed yet: write against the contract",
                None => "external",
            };
            out.push_str(&format!("- {} ({}): {state}\n", p.contract, p.producer));
        }
        out.push('\n');
    }
}

/// The `## Notes from other sessions` section, when there are notes.
pub fn notes_section(out: &mut String, notes: &[String]) {
    if notes.is_empty() {
        return;
    }
    out.push_str("## Notes from other sessions\n\nWhat earlier sessions of this SDD and its upstream SDDs noted, newest last:\n\n");
    for n in notes {
        out.push_str(n);
        out.push('\n');
    }
    out.push('\n');
}

/// The `## Your previous attempt` section, when there was one.
pub fn previous_section(out: &mut String, previous: Option<&PreviousAttempt>) {
    let Some(p) = previous else {
        return;
    };
    out.push_str(
        "## Your previous attempt

The last session of this subject ended without landing:

",
    );
    out.push_str(&fenced(p.cause.trim_end_matches('\n'), "text"));
    out.push_str(
        "

",
    );
    if p.kept.is_empty() {
        out.push_str(
            "Nothing it wrote was kept: start from the worktree as it is.

",
        );
    } else {
        out.push_str(
            "Its work was kept: the worktree holds it as uncommitted changes, so continue from it \
             rather than starting over. The paths it changed:\n",
        );
        for path in &p.kept {
            out.push_str(&format!("- `{path}`\n"));
        }
        out.push('\n');
        match &p.spec_changed {
            Some(changed) if changed.is_empty() => {
                out.push_str("The spec has not changed since that work was written.\n\n");
            }
            Some(changed) => {
                out.push_str(&format!(
                    "The spec changed since that work was written, in {}: check the kept work against it.\n\n",
                    code_list(changed)
                ));
            }
            None => {}
        }
    }
}

/// The prompt of a repair of one unit (`vitrify repair <slug>:<U-###>`).
pub fn repair_prompt(input: &RepairPrompt) -> String {
    let unit = &input.unit;
    let mut out = format!(
        "vitrify repair {}:{}\n\n{}\n\n",
        unit.slug,
        unit.unit,
        brief_body("repair", &unit.brief, unit.checks.is_some())
    );
    unit_section(&mut out, unit);
    hint_section(&mut out, input.hint.as_deref());
    previous_section(&mut out, unit.previous.as_ref());
    out.push_str("## Failures\n\n");
    failures_section(&mut out, &input.failures, "No failure is recorded.", false);
    checks_section(&mut out, unit.checks.as_ref());
    notes_section(&mut out, &unit.notes);
    tail_sections(&mut out, unit);
    out
}

/// The prompt of a repair of a whole SDD's failure: the failure, the leads,
/// the scope it may change, its budget, the earlier sessions of its scope,
/// and the checks it may run.
pub fn sdd_repair_prompt(input: &SddRepairPrompt) -> String {
    let mut out = format!(
        "vitrify repair {}\n\n{}\n\n",
        input.slug,
        brief_body("repair", &input.brief, input.checks.is_some())
    );
    out.push_str(&format!(
        "## The failing SDD\n\n- SDD: {} — {}\n",
        input.slug, input.sdd_title
    ));
    if let Some(tdd) = &input.tdd {
        out.push_str(&format!(
            "- TDD: `{tdd}`, which holds the reasons the spec cites; read it when a reason matters to a choice\n"
        ));
    }
    out.push('\n');
    hint_section(&mut out, input.hint.as_deref());
    out.push_str("## Failures\n\n");
    failures_section(
        &mut out,
        &input.failures,
        "No step is recorded as failing.",
        input.build_failed,
    );
    out.push_str("## Leads\n\nThe units each failure's output or row points to. They are leads, not verdicts: read the whole failure.\n\n");
    if input.leads.is_empty() {
        out.push_str("None.\n");
    }
    for l in &input.leads {
        let units = if l.units.is_empty() {
            "placed on no unit".to_string()
        } else {
            l.units.join(", ")
        };
        out.push_str(&format!("- {}: {units}\n", l.step));
    }
    out.push_str("\n## Scope\n\nYou may change any path a unit below owns, its generated tests included. Read anything in your worktree, which is the work branch's head.\n\n");
    for u in &input.scope {
        out.push_str(&format!(
            "- `{}` — {}: owns {}; reading set {}\n",
            u.unit,
            u.title,
            code_list(&u.owns),
            code_list(&u.reading)
        ));
    }
    out.push('\n');
    if input.cycles > 0 {
        out.push_str(&format!(
            "## Budget\n\nThis is repair session {} of {} for this SDD in this run; after the last, the SDD is handed to a person or an agent with your report.\n\n",
            input.cycle, input.cycles
        ));
    }
    if !input.earlier.is_empty() {
        out.push_str("## Earlier attempts\n\nThe sessions of this run before you, of the units in scope and of this SDD's repairs, oldest first:\n\n");
        for e in &input.earlier {
            out.push_str(&format!("### {}: {}\n\n", e.session, e.outcome));
            if !e.notes.is_empty() {
                out.push_str(&format!("- Notes: {}\n", e.notes));
            }
            for d in &e.decisions {
                out.push_str(&format!("- Decision: {d}\n"));
            }
            for p in &e.problems {
                out.push_str(&format!("- Problem: {p}\n"));
            }
            if !e.landed.is_empty() {
                out.push_str(&format!("- Landed: {}\n", code_list(&e.landed)));
            }
            if !e.diff.is_empty() {
                out.push_str(&format!("\n{}\n", fenced(&e.diff, "diff")));
            }
            out.push('\n');
        }
    }
    previous_section(&mut out, input.previous.as_ref());
    checks_section(&mut out, input.checks.as_ref());
    notes_section(&mut out, &input.notes);
    out.push_str(&format!(
        "The last line of your reply is the report, with \"sdd\":\"{}\"; each question names the unit it parks, as {{\"unit\":\"<slug>:U-###\",\"question\":\"…\"}}.\n",
        input.slug
    ));
    out
}

/// The `## The agent's hint` section, when there is a hint.
fn hint_section(out: &mut String, hint: Option<&str>) {
    if let Some(hint) = hint.map(str::trim).filter(|h| !h.is_empty()) {
        out.push_str(&format!(
            "## The agent's hint\n\nThe agent that delegated this repair says:\n\n{hint}\n\n"
        ));
    }
}

fn unit_section(out: &mut String, input: &UnitPrompt) {
    out.push_str(&format!(
        "## Your unit\n\n- Unit: {}:{} — {}\n- SDD: {} — {}\n- Owned paths: {}\n",
        input.slug,
        input.unit,
        input.title,
        input.slug,
        input.sdd_title,
        code_list(&input.owns)
    ));
    if let Some(tdd) = &input.tdd {
        out.push_str(&format!(
            "- TDD: `{tdd}`, which holds the reasons the spec cites; read it when a reason matters to a choice\n"
        ));
    }
    if input.tests.is_empty() {
        out.push_str("- Pre-written tests: none\n\n");
    } else {
        out.push_str("- Pre-written tests (read them in the worktree; never change them):\n");
        for t in &input.tests {
            out.push_str(&format!("  - `{t}`\n"));
        }
        out.push('\n');
    }
}

/// The changes since the code was generated, the whole reading set and a last
/// reminder of the report, which a long reading set leaves far behind.
fn tail_sections(out: &mut String, input: &UnitPrompt) {
    if !input.changes.is_empty() {
        out.push_str(
            "## Changes\n\nThe unit's code was generated from earlier text. These files of its \
             reading set changed since:\n\n",
        );
        for c in &input.changes {
            out.push_str(&format!(
                "### `{}`\n\n{}\n\n",
                c.path,
                fenced(&c.diff, "diff")
            ));
        }
    }
    out.push_str(
        "## Reading set\n\nThe whole reading set follows, each part headed by its path between `===` marks.\n\n",
    );
    for part in &input.reading_set {
        out.push_str(&format!(
            "=== {} ===\n{}\n\n",
            part.path,
            part.text.trim_end_matches('\n')
        ));
    }
    out.push_str(&format!(
        "=== end of the reading set ===\n\nThe last line of your reply is the report, with \"unit\":\"{}\".\n",
        input.unit
    ));
}

fn failures_section(out: &mut String, failures: &[Failure], none: &str, build_failed: bool) {
    if failures.is_empty() {
        out.push_str(none);
        out.push_str("\n\n");
    }
    if build_failed {
        out.push_str("Build failed, so Lint ran and Test and the rows did not.\n\n");
    }
    for f in failures {
        let status = match f.status {
            Some(code) => format!("exit status {code}"),
            None => "no exit status (killed or stopped)".to_string(),
        };
        let took = f
            .duration
            .as_ref()
            .map(|d| format!(", took {d}"))
            .unwrap_or_default();
        out.push_str(&format!(
            "### {} — {status}{took}\n\nCommand: `{}`\n\n{}\n\n",
            f.step,
            f.command,
            fenced(f.output_tail.trim_end_matches('\n'), "text")
        ));
    }
}

fn code_list(items: &[String]) -> String {
    if items.is_empty() {
        return "none".to_string();
    }
    items
        .iter()
        .map(|i| format!("`{i}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `text` in a code fence longer than any run of backticks inside it.
fn fenced(text: &str, lang: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{lang}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// Why a reply's JSON line could not be read. Each variant names what to
/// correct, so the message can go back to the session in a second ask.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("the reply holds no JSON object")]
    NoObject,
    #[error("missing field `{0}`")]
    MissingField(String),
    #[error("unknown field `{0}`")]
    UnknownField(String),
    #[error("field `{field}` must be {expected}")]
    WrongType {
        field: String,
        expected: &'static str,
    },
    #[error("field `{field}` is invalid: {reason}")]
    InvalidValue { field: String, reason: String },
    #[error("{0}")]
    Inconsistent(String),
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Blocked,
}

/// What a report is about: one unit (`"unit":"U-004"`), or one SDD's whole
/// failure (`"sdd":"calc"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Unit(String),
    Sdd(String),
}

/// A question a `blocked` report asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// In an SDD repair's report, the unit the question parks,
    /// `<slug>:U-###`; `None` in a unit's report, whose unit it parks.
    pub unit: Option<String>,
    pub question: String,
}

/// The report a generate or repair session ends with, one JSON line:
///
/// ```json
/// {"unit":"U-004","outcome":"done","questions":[],"environment":null,"elsewhere":null,"decisions":["…"],"problems":["…"],"notes":"…"}
/// ```
///
/// - `unit`, or `sdd` for a repair of a whole SDD;
/// - `outcome`: `done` or `blocked`;
/// - `questions`: for a gap in the spec, every question; in an SDD repair
///   each is `{"unit":"<slug>:U-###","question":"…"}`;
/// - `environment`: a cause in the machine, in one line;
/// - `elsewhere`: the fix lies in a path the session may not change;
/// - `decisions`: the choices made where the spec left them open;
/// - `problems`: problems with the task or the environment, with any
///   outcome;
/// - `notes`: what the session did, for whoever comes next.
///
/// A `done` report has no question, environment or elsewhere; a `blocked`
/// one has exactly one kind. `questions`, `environment`, `elsewhere`,
/// `decisions` and `problems` may be left out when empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionReport {
    pub subject: Subject,
    pub outcome: Outcome,
    pub questions: Vec<Question>,
    pub environment: Option<String>,
    pub elsewhere: Option<String>,
    pub decisions: Vec<String>,
    pub problems: Vec<String>,
    pub notes: String,
}

impl SessionReport {
    /// The unit id of a unit's report.
    pub fn unit(&self) -> Option<&str> {
        match &self.subject {
            Subject::Unit(u) => Some(u),
            Subject::Sdd(_) => None,
        }
    }
}

/// The last report in `reply`.
pub fn parse_report(reply: &str) -> Result<SessionReport, ParseError> {
    let object = find_object(reply, "outcome")?;
    check_fields(
        &object,
        &[
            "unit",
            "sdd",
            "outcome",
            "questions",
            "environment",
            "elsewhere",
            "decisions",
            "problems",
            "notes",
        ],
    )?;
    let subject = match (object.contains_key("unit"), object.contains_key("sdd")) {
        (true, false) => {
            let unit = string_field(&object, "unit")?;
            if !is_unit_id(&unit) {
                return Err(ParseError::InvalidValue {
                    field: "unit".into(),
                    reason: format!("`{unit}` is not a unit id like U-004"),
                });
            }
            Subject::Unit(unit)
        }
        (false, true) => {
            let sdd = string_field(&object, "sdd")?;
            if !is_slug(&sdd) {
                return Err(ParseError::InvalidValue {
                    field: "sdd".into(),
                    reason: format!("`{sdd}` is not an SDD slug like calc"),
                });
            }
            Subject::Sdd(sdd)
        }
        (true, true) => {
            return Err(ParseError::Inconsistent(
                "a report names its `unit` or its `sdd`, not both".into(),
            ));
        }
        (false, false) => return Err(ParseError::MissingField("unit".into())),
    };
    let outcome = match string_field(&object, "outcome")?.as_str() {
        "done" => Outcome::Done,
        "blocked" => Outcome::Blocked,
        other => {
            return Err(ParseError::InvalidValue {
                field: "outcome".into(),
                reason: format!("`{other}` is neither `done` nor `blocked`"),
            });
        }
    };
    let questions = questions_field(&object, &subject)?;
    let environment = optional_nullable(&object, "environment")?;
    let elsewhere = optional_nullable(&object, "elsewhere")?;
    let decisions = strings_field(&object, "decisions")?;
    let problems = strings_field(&object, "problems")?;
    let notes = string_field(&object, "notes")?;
    let kinds = usize::from(!questions.is_empty())
        + usize::from(environment.is_some())
        + usize::from(elsewhere.is_some());
    match outcome {
        Outcome::Done if kinds > 0 => {
            return Err(ParseError::Inconsistent(
                "a `done` report has no `questions`, `environment` or `elsewhere`".into(),
            ));
        }
        Outcome::Blocked if kinds != 1 => {
            return Err(ParseError::Inconsistent(
                "a `blocked` report carries exactly one of `questions`, `environment` and `elsewhere`"
                    .into(),
            ));
        }
        _ => {}
    }
    Ok(SessionReport {
        subject,
        outcome,
        questions,
        environment,
        elsewhere,
        decisions,
        problems,
        notes,
    })
}

/// `questions`: absent or a list. In a unit's report each is a non-empty
/// string; in an SDD's, an object naming the unit it parks.
fn questions_field(
    object: &Map<String, Value>,
    subject: &Subject,
) -> Result<Vec<Question>, ParseError> {
    let items = match object.get("questions") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => {
            return Err(ParseError::WrongType {
                field: "questions".into(),
                expected: "a list",
            });
        }
    };
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = format!("questions[{i}]");
        match (subject, item) {
            (Subject::Unit(_), Value::String(q)) => out.push(Question {
                unit: None,
                question: non_empty(q.clone(), &at)?,
            }),
            (Subject::Unit(_), _) => {
                return Err(ParseError::WrongType {
                    field: at,
                    expected: "a string",
                });
            }
            (Subject::Sdd(_), Value::Object(q)) => {
                check_keys(q, &["unit", "question"], &at)?;
                let unit = field_in(q, "unit", &format!("{at}.unit"), "a string")?;
                if split_unit_ref(&unit).is_none() {
                    return Err(ParseError::InvalidValue {
                        field: format!("{at}.unit"),
                        reason: format!("`{unit}` is not of the form <slug>:U-###"),
                    });
                }
                let question = non_empty(
                    field_in(q, "question", &format!("{at}.question"), "a string")?,
                    &format!("{at}.question"),
                )?;
                out.push(Question {
                    unit: Some(unit),
                    question,
                });
            }
            (Subject::Sdd(_), _) => {
                return Err(ParseError::WrongType {
                    field: at,
                    expected: "an object with `unit` and `question`",
                });
            }
        }
    }
    Ok(out)
}

/// A field that may be absent, `null`, or a list of strings; empty strings
/// are dropped.
fn strings_field(object: &Map<String, Value>, key: &str) -> Result<Vec<String>, ParseError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .filter_map(|(i, v)| match v {
                Value::String(s) if s.trim().is_empty() => None,
                Value::String(s) => Some(Ok(s.clone())),
                _ => Some(Err(ParseError::WrongType {
                    field: format!("{key}[{i}]"),
                    expected: "a string",
                })),
            })
            .collect(),
        Some(_) => Err(ParseError::WrongType {
            field: key.to_string(),
            expected: "a list of strings",
        }),
    }
}

/// The most of a reply's closing text kept.
pub const CLOSING_BYTES: usize = 2048;

/// The reply's last text before its report line: what the session said
/// last, at most [`CLOSING_BYTES`], cut at the front.
pub fn closing_text(reply: &str) -> String {
    let before = match reply
        .rfind("\n{")
        .filter(|&i| reply[i + 1..].contains("\"outcome\""))
    {
        Some(i) => &reply[..i],
        None if reply.trim_start().starts_with('{') => "",
        None => reply,
    };
    let text = before.trim();
    let mut from = text.len().saturating_sub(CLOSING_BYTES);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    text[from..].to_string()
}

/// The most of a reply looked at, from its end.
const SCAN_BYTES: usize = 64 * 1024;

/// The last top-level JSON object of `text` that has `key`; failing that, the
/// last object of any kind, so its missing fields are named.
fn find_object(text: &str, key: &str) -> Result<Map<String, Value>, ParseError> {
    let mut from = text.len().saturating_sub(SCAN_BYTES);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let text = &text[from..];
    let mut objects: Vec<Map<String, Value>> = Vec::new();
    let mut at = 0;
    while let Some(offset) = text[at..].find('{') {
        let start = at + offset;
        let mut stream = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
        match stream.next() {
            Some(Ok(Value::Object(map))) => {
                at = start + stream.byte_offset();
                objects.push(map);
            }
            _ => at = start + 1,
        }
    }
    let pick = objects.iter().rposition(|o| o.contains_key(key));
    match pick {
        Some(i) => Ok(objects.swap_remove(i)),
        None => objects.pop().ok_or(ParseError::NoObject),
    }
}

fn check_fields(object: &Map<String, Value>, known: &[&str]) -> Result<(), ParseError> {
    check_keys(object, known, "")
}

fn check_keys(object: &Map<String, Value>, known: &[&str], prefix: &str) -> Result<(), ParseError> {
    match object.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) if prefix.is_empty() => Err(ParseError::UnknownField(k.clone())),
        Some(k) => Err(ParseError::UnknownField(format!("{prefix}.{k}"))),
        None => Ok(()),
    }
}

fn string_field(object: &Map<String, Value>, key: &str) -> Result<String, ParseError> {
    field_in(object, key, key, "a string")
}

fn field_in(
    object: &Map<String, Value>,
    key: &str,
    name: &str,
    expected: &'static str,
) -> Result<String, ParseError> {
    match object.get(key) {
        None => Err(ParseError::MissingField(name.to_string())),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(ParseError::WrongType {
            field: name.to_string(),
            expected,
        }),
    }
}

fn non_empty(value: String, name: &str) -> Result<String, ParseError> {
    if value.trim().is_empty() {
        return Err(ParseError::InvalidValue {
            field: name.to_string(),
            reason: "it is empty".into(),
        });
    }
    Ok(value)
}

/// A field that may be absent, `null`, or a non-empty string.
fn optional_nullable(object: &Map<String, Value>, key: &str) -> Result<Option<String>, ParseError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => non_empty(s.clone(), key).map(Some),
        Some(_) => Err(ParseError::WrongType {
            field: key.to_string(),
            expected: "a string or null",
        }),
    }
}
