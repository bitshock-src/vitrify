//! Filling the generate, repair and judge briefs into session prompts, and
//! parsing what the sessions answer.
//!
//! A prompt is the brief followed by the evidence, built from plain typed
//! inputs. Its first line is a marker, `vitrify generate <slug>:<U-###>`,
//! `vitrify repair <slug>:<U-###>` or `vitrify judge <slug>`, from which a
//! stand-in session finds its role and subject ([`parse_marker`]).
//!
//! A session ends its reply with one JSON line: a [`SessionReport`] for
//! generate and repair, a [`Verdict`] for the judge. Both parsers look for the
//! last JSON object that carries the reply's key field, so a code fence or
//! prose around the line does no harm, and are strict about the fields.

use serde_json::{Map, Value};

use crate::content::{BRIEFS, Brief};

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
    /// The globs the unit owns.
    pub owns: Vec<String>,
    /// The whole reading set, in order.
    pub reading_set: Vec<ReadingPart>,
    /// Paths of the pre-written tests the unit's rows name.
    pub tests: Vec<String>,
    /// The diff of each changed file of the unit's trace; empty for a first
    /// generation.
    pub changes: Vec<FileChange>,
}

/// One failing step of a test pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// `bootstrap`, `build`, `lint`, `test`, or a Verification row's label.
    pub step: String,
    pub command: String,
    /// The exit status; `None` when the command was killed or timed out.
    pub status: Option<i32>,
    /// The end of the step's output.
    pub output_tail: String,
}

/// A command a repair session may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnableCommand {
    pub label: String,
    pub command: String,
}

/// What a repair session is given: its unit, and the evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairPrompt {
    pub unit: UnitPrompt,
    /// This unit's failures.
    pub failures: Vec<Failure>,
    /// Paths dropped at landing from the unit's earlier sessions.
    pub dropped: Vec<String>,
    /// The judge's hint, when the judge chose this repair.
    pub hint: Option<String>,
    /// The commands the session may run.
    pub commands: Vec<RunnableCommand>,
}

/// A unit changed in this run, as the judge sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeUnit {
    pub slug: String,
    pub unit: String,
    pub title: String,
    pub owns: Vec<String>,
    /// Repair sessions it has had so far.
    pub attempts: u32,
}

/// What the judge is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgePrompt {
    pub slug: String,
    pub sdd_title: String,
    pub failures: Vec<Failure>,
    /// The units changed in this run in the SDD and its upstream SDDs.
    pub units: Vec<JudgeUnit>,
}

/// The role a prompt's first line names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Generate,
    Repair,
    Judge,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Generate => "generate",
            Role::Repair => "repair",
            Role::Judge => "judge",
        }
    }
}

/// What a prompt's first line says: the role, the SDD, and for generate and
/// repair the unit.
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
        "generate" | "repair" => {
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
        "judge" if is_slug(subject) => Some(Marker {
            role: Role::Judge,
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

fn brief_body(task: &str) -> &'static str {
    let brief: Option<&Brief> = BRIEFS.iter().find(|b| b.task == task);
    brief.map_or("", |b| b.asset.body.trim_end_matches('\n'))
}

/// The prompt of a generate session.
pub fn generate_prompt(input: &UnitPrompt) -> String {
    let mut out = format!(
        "vitrify generate {}:{}\n\n{}\n\n",
        input.slug,
        input.unit,
        brief_body("generate")
    );
    unit_section(&mut out, input);
    tail_sections(&mut out, input);
    out
}

/// The prompt of a repair session.
pub fn repair_prompt(input: &RepairPrompt) -> String {
    let unit = &input.unit;
    let mut out = format!(
        "vitrify repair {}:{}\n\n{}\n\n",
        unit.slug,
        unit.unit,
        brief_body("repair")
    );
    unit_section(&mut out, unit);
    out.push_str("## Failures\n\n");
    failures_section(
        &mut out,
        &input.failures,
        "No failure is attributed to this unit.",
    );
    out.push_str("## Paths dropped from your earlier sessions\n\n");
    if input.dropped.is_empty() {
        out.push_str("None.\n\n");
    } else {
        out.push_str("Written outside the owned paths and discarded:\n");
        for path in &input.dropped {
            out.push_str(&format!("- `{path}`\n"));
        }
        out.push('\n');
    }
    if let Some(hint) = &input.hint {
        out.push_str(&format!("## The judge's hint\n\n{}\n\n", hint.trim()));
    }
    out.push_str("## Commands you may run\n\n");
    if input.commands.is_empty() {
        out.push_str("None. Run no command.\n\n");
    } else {
        for c in &input.commands {
            out.push_str(&format!("- {}: `{}`\n", c.label, c.command));
        }
        out.push_str("\nNarrow each failing command to the failing tests; never run the whole Test command.\n\n");
    }
    tail_sections(&mut out, unit);
    out
}

/// The prompt of the judge.
pub fn judge_prompt(input: &JudgePrompt) -> String {
    let mut out = format!(
        "vitrify judge {}\n\n{}\n\n## The SDD\n\n- SDD: {} — {}\n\n## Failing steps\n\n",
        input.slug,
        brief_body("judge"),
        input.slug,
        input.sdd_title
    );
    failures_section(&mut out, &input.failures, "No step is recorded as failing.");
    out.push_str("## Units changed in this run\n\n");
    if input.units.is_empty() {
        out.push_str("None.\n");
    }
    for u in &input.units {
        out.push_str(&format!(
            "- `{}:{}` — {} — owns {} — repair attempts so far: {}\n",
            u.slug,
            u.unit,
            u.title,
            code_list(&u.owns),
            u.attempts
        ));
    }
    out.push_str("\nReply with the verdict as the last line of your reply.\n");
    out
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

fn failures_section(out: &mut String, failures: &[Failure], none: &str) {
    if failures.is_empty() {
        out.push_str(none);
        out.push_str("\n\n");
    }
    for f in failures {
        let status = match f.status {
            Some(code) => format!("exit status {code}"),
            None => "no exit status (killed or timed out)".to_string(),
        };
        out.push_str(&format!(
            "### {} — {}\n\nCommand: `{}`\n\n{}\n\n",
            f.step,
            status,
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

/// The report a generate or repair session ends with:
/// `{"unit":"U-004","outcome":"done|blocked","question":null,"notes":"…"}`.
///
/// A repair session may add `"environment":"<cause>"`, a string, to a
/// `blocked` report instead of a question. A `done` report has neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionReport {
    pub unit: String,
    pub outcome: Outcome,
    pub question: Option<String>,
    pub environment: Option<String>,
    pub notes: String,
}

/// The last report in `reply`.
pub fn parse_report(reply: &str) -> Result<SessionReport, ParseError> {
    let object = find_object(reply, "outcome")?;
    check_fields(
        &object,
        &["unit", "outcome", "question", "notes", "environment"],
    )?;
    let unit = string_field(&object, "unit")?;
    if !is_unit_id(&unit) {
        return Err(ParseError::InvalidValue {
            field: "unit".into(),
            reason: format!("`{unit}` is not a unit id like U-004"),
        });
    }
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
    let question = required_nullable(&object, "question")?;
    let environment = optional_nullable(&object, "environment")?;
    let notes = string_field(&object, "notes")?;
    match outcome {
        Outcome::Done if question.is_some() || environment.is_some() => {
            return Err(ParseError::Inconsistent(
                "a `done` report has a null `question` and no `environment`".into(),
            ));
        }
        Outcome::Blocked if question.is_some() == environment.is_some() => {
            return Err(ParseError::Inconsistent(
                "a `blocked` report carries a `question` or an `environment`, one of them".into(),
            ));
        }
        _ => {}
    }
    Ok(SessionReport {
        unit,
        outcome,
        question,
        environment,
        notes,
    })
}

/// What the judge decides for one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Todo {
    Repair { hint: String },
    Block { question: String },
}

/// One action of a verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// `calc:U-004`.
    pub unit: String,
    pub todo: Todo,
}

impl Action {
    /// The unit's SDD slug and id.
    pub fn parts(&self) -> (&str, &str) {
        split_unit_ref(&self.unit).unwrap_or(("", ""))
    }
}

/// The judge's reply:
/// `{"actions":[{"unit":"calc:U-004","do":"repair","hint":"…"},{"unit":"api:U-002","do":"block","question":"…"}],"environment":null}`.
///
/// `environment`, when set, blocks the SDD with that reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub actions: Vec<Action>,
    pub environment: Option<String>,
}

/// The last verdict in `reply`.
pub fn parse_verdict(reply: &str) -> Result<Verdict, ParseError> {
    let object = find_object(reply, "actions")?;
    check_fields(&object, &["actions", "environment"])?;
    let Some(Value::Array(items)) = object.get("actions") else {
        return Err(match object.get("actions") {
            None => ParseError::MissingField("actions".into()),
            Some(_) => ParseError::WrongType {
                field: "actions".into(),
                expected: "a list",
            },
        });
    };
    let environment = required_nullable(&object, "environment")?;
    let mut actions: Vec<Action> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = |field: &str| format!("actions[{i}].{field}");
        let Value::Object(item) = item else {
            return Err(ParseError::WrongType {
                field: format!("actions[{i}]"),
                expected: "an object",
            });
        };
        let unit = field_in(item, "unit", &at("unit"), "a string")?;
        if split_unit_ref(&unit).is_none() {
            return Err(ParseError::InvalidValue {
                field: at("unit"),
                reason: format!("`{unit}` is not of the form <slug>:U-###"),
            });
        }
        let todo = match field_in(item, "do", &at("do"), "a string")?.as_str() {
            "repair" => {
                check_keys(item, &["unit", "do", "hint"], &format!("actions[{i}]"))?;
                Todo::Repair {
                    hint: non_empty(
                        field_in(item, "hint", &at("hint"), "a string")?,
                        &at("hint"),
                    )?,
                }
            }
            "block" => {
                check_keys(item, &["unit", "do", "question"], &format!("actions[{i}]"))?;
                Todo::Block {
                    question: non_empty(
                        field_in(item, "question", &at("question"), "a string")?,
                        &at("question"),
                    )?,
                }
            }
            other => {
                return Err(ParseError::InvalidValue {
                    field: at("do"),
                    reason: format!("`{other}` is neither `repair` nor `block`"),
                });
            }
        };
        if actions.iter().any(|a| a.unit == unit) {
            return Err(ParseError::Inconsistent(format!(
                "`{unit}` has more than one action"
            )));
        }
        actions.push(Action { unit, todo });
    }
    if actions.is_empty() && environment.is_none() {
        return Err(ParseError::Inconsistent(
            "the verdict has no action and no `environment`".into(),
        ));
    }
    Ok(Verdict {
        actions,
        environment,
    })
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

/// A field that must be present, as a non-empty string or `null`.
fn required_nullable(object: &Map<String, Value>, key: &str) -> Result<Option<String>, ParseError> {
    if !object.contains_key(key) {
        return Err(ParseError::MissingField(key.to_string()));
    }
    optional_nullable(object, key)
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
