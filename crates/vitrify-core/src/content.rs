//! The embedded briefs, schemas and templates, and the paged frame they print in.
//!
//! Every asset is compiled into the binary with `include_str!`; nothing is
//! read from disk. An asset holds its body only: the frame (its length, the
//! rule to read it whole, its end line) is generated when it prints.
//!
//! Agents cut long output (`| head`, `| tail`), and their harnesses cap what one
//! command may print, so every printed brief and schema starts with a line that
//! gives its length and its last line, and ends with that line. One that would
//! print longer than [`MAX_BYTES`] or [`MAX_LINES`] prints in parts, cut at its
//! `##` headings; each part says which part it is of how many and names the
//! command that prints the next.
//!
//! A setting's value appears in an asset as `{{<setting key>}}` and is filled
//! when the asset prints ([`fill_settings`]); the caller passes the values, so
//! this crate holds no configuration code.

use std::collections::BTreeMap;

/// One embedded asset: its path under `assets/`, and its body.
#[derive(Debug, Clone, Copy)]
pub struct Asset {
    pub path: &'static str,
    pub body: &'static str,
}

/// A procedure brief: who reads it, and when.
#[derive(Debug, Clone, Copy)]
pub struct Brief {
    pub task: &'static str,
    pub asset: Asset,
    pub reader: &'static str,
    pub when: &'static str,
}

/// The six briefs, in the order the index lists them.
pub const BRIEFS: [Brief; 6] = [
    Brief {
        task: "author",
        asset: Asset {
            path: "briefs/author.md",
            body: include_str!("../assets/briefs/author.md"),
        },
        reader: "an agent working with a human",
        when: "a PRD or an idea becomes a TDD and an SDD, or a new scope is added",
    },
    Brief {
        task: "change",
        asset: Asset {
            path: "briefs/change.md",
            body: include_str!("../assets/briefs/change.md"),
        },
        reader: "an agent",
        when: "spec text changes in place, a question is answered, or hand-written code is stamped",
    },
    Brief {
        task: "run",
        asset: Asset {
            path: "briefs/run.md",
            body: include_str!("../assets/briefs/run.md"),
        },
        reader: "an agent",
        when: "a run starts, is watched and ends, and each blocker is acted on",
    },
    Brief {
        task: "generate",
        asset: Asset {
            path: "briefs/generate.md",
            body: include_str!("../assets/briefs/generate.md"),
        },
        reader: "a generate session, filled in by the run",
        when: "a unit's first session; print it to see what a session is told",
    },
    Brief {
        task: "repair",
        asset: Asset {
            path: "briefs/repair.md",
            body: include_str!("../assets/briefs/repair.md"),
        },
        reader: "a repair session, filled in by the run",
        when: "a unit's code failed its SDD's checks; print it to see what a session is told",
    },
    Brief {
        task: "judge",
        asset: Asset {
            path: "briefs/judge.md",
            body: include_str!("../assets/briefs/judge.md"),
        },
        reader: "the judge, filled in by the run",
        when: "a failure no path explains, or a unit out of repair attempts",
    },
];

/// The two schemas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    Sdd,
    Tdd,
}

impl Schema {
    pub fn name(self) -> &'static str {
        match self {
            Schema::Sdd => "sdd",
            Schema::Tdd => "tdd",
        }
    }

    pub fn asset(self) -> Asset {
        match self {
            Schema::Sdd => Asset {
                path: "schemas/sdd.md",
                body: include_str!("../assets/schemas/sdd.md"),
            },
            Schema::Tdd => Asset {
                path: "schemas/tdd.md",
                body: include_str!("../assets/schemas/tdd.md"),
            },
        }
    }
}

/// The five template files `vitrify new` writes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Tdd,
    Sdd,
    Decisions,
    Unit,
    Contract,
}

impl Template {
    pub const ALL: [Template; 5] = [
        Template::Tdd,
        Template::Sdd,
        Template::Decisions,
        Template::Unit,
        Template::Contract,
    ];

    pub fn asset(self) -> Asset {
        match self {
            Template::Tdd => Asset {
                path: "templates/tdd.md",
                body: include_str!("../assets/templates/tdd.md"),
            },
            Template::Sdd => Asset {
                path: "templates/sdd/sdd.md",
                body: include_str!("../assets/templates/sdd/sdd.md"),
            },
            Template::Decisions => Asset {
                path: "templates/sdd/decisions.md",
                body: include_str!("../assets/templates/sdd/decisions.md"),
            },
            Template::Unit => Asset {
                path: "templates/unit.md",
                body: include_str!("../assets/templates/unit.md"),
            },
            Template::Contract => Asset {
                path: "templates/contract.md",
                body: include_str!("../assets/templates/contract.md"),
            },
        }
    }
}

/// Every embedded asset: the two schemas, the six briefs, the five templates.
pub fn assets() -> Vec<Asset> {
    let mut all = vec![Schema::Sdd.asset(), Schema::Tdd.asset()];
    all.extend(BRIEFS.iter().map(|b| b.asset));
    all.extend(Template::ALL.iter().map(|t| t.asset()));
    all
}

/// The brief for `task`.
pub fn brief(task: &str) -> Option<&'static Brief> {
    BRIEFS.iter().find(|b| b.task == task)
}

/// The settings whose values assets name as `{{<key>}}`.
pub const SETTING_KEYS: [&str; 10] = [
    "mainline",
    "run.workers",
    "run.jobs",
    "run.session_timeout_minutes",
    "run.repair_attempts",
    "run.repair_cycles",
    "run.worktree_dir",
    "lint.readset_budget_bytes",
    "harness.preferred",
    "authoring.approval",
];

/// Setting values by key, as the caller resolved them.
pub type Settings = BTreeMap<String, String>;

/// A sign-off sentence whose two fixed texts depend on `authoring.approval`.
/// The placeholder is `{{approval:<name>}}`, which no setting key can collide
/// with. The asset keeps the human text unchanged; the caller chooses the
/// agent text by passing `authoring.approval = "agent"`.
struct ApprovalSlot {
    placeholder: &'static str,
    human: &'static str,
    agent: &'static str,
}

/// The sign-off wording of the `author` and `change` briefs and the TDD schema.
const APPROVAL_SLOTS: [ApprovalSlot; 9] = [
    ApprovalSlot {
        placeholder: "{{approval:review}}",
        human: "Set `status: In Review` and hand the TDD to the human: its path, the decisions it makes, and its open questions. Revise it as they say.",
        agent: "Set `status: In Review` while the TDD is checked against the readiness checklist at the end of `vitrify schema tdd`; revise every line that fails.",
    },
    ApprovalSlot {
        placeholder: "{{approval:signoff}}",
        human: "Set `status: Approved` only when the human says it is approved. Never on your own judgment.",
        agent: "Set `status: Approved` yourself when the readiness checklist at the end of `vitrify schema tdd` passes line by line, every line but `status is Approved`. If any line fails, stop and sharpen that line rather than approve.",
    },
    ApprovalSlot {
        placeholder: "{{approval:author_handback}}",
        human: "approval of the TDD; ",
        agent: "",
    },
    ApprovalSlot {
        placeholder: "{{approval:author_never}}",
        human: "set `status: Approved` without the human's word",
        agent: "set `status: Approved` before every readiness-checklist line but `status is Approved` passes",
    },
    ApprovalSlot {
        placeholder: "{{approval:change_handback}}",
        human: "the TDD's approval; ",
        agent: "",
    },
    ApprovalSlot {
        placeholder: "{{approval:change_never}}",
        human: "set a TDD Approved without the human's word",
        agent: "set a TDD Approved before every readiness-checklist line but `status is Approved` passes",
    },
    ApprovalSlot {
        placeholder: "{{approval:changes}}",
        human: "revisions the human approves",
        agent: "revisions the agent approves after the readiness checklist passes",
    },
    ApprovalSlot {
        placeholder: "{{approval:owner}}",
        human: "Only the human who owns the design sets `Approved`.",
        agent: "With `authoring.approval = \"agent\"`, the agent sets `status: Approved` itself once every line of the readiness checklist below passes except `status is Approved`. If any line fails, it stops and sharpens that line rather than approve.",
    },
    ApprovalSlot {
        placeholder: "{{approval:revision}}",
        human: "The TDD goes to `In Review`, is revised, and is Approved again by the human. The SDD's text is then edited in place to match, the question resolved, and the units whose reading sets changed regenerate.",
        agent: "The TDD goes to `In Review`, is revised, and is Approved again by the agent once every line of the readiness checklist passes except `status is Approved`. The SDD's text is then edited in place to match, the question resolved, and the units whose reading sets changed regenerate.",
    },
];

/// `body` with each `{{approval:<name>}}` slot filled for the
/// `authoring.approval` value in `settings`. A missing or unrecognized value
/// uses the human text; `vitrify-cli` validates the setting before it gets
/// here.
pub fn fill_slots(body: &str, settings: &Settings) -> String {
    let agent = settings.get("authoring.approval").map(String::as_str) == Some("agent");
    let mut out = body.to_string();
    for slot in &APPROVAL_SLOTS {
        out = out.replace(
            slot.placeholder,
            if agent { slot.agent } else { slot.human },
        );
    }
    out
}

/// `body` with each `{{<key>}}` of `settings` replaced by its value. A
/// placeholder whose key is not in the map is left as it is.
pub fn fill_settings(body: &str, settings: &Settings) -> String {
    let mut out = body.to_string();
    for (key, value) in settings {
        out = out.replace(&format!("{{{{{key}}}}}"), value);
    }
    out
}

/// The values a template's placeholders stand for. A placeholder a caller has
/// no value for is filled with the empty string.
#[derive(Debug, Clone, Copy, Default)]
pub struct TemplateVars<'a> {
    pub slug: &'a str,
    pub title: &'a str,
    pub id: &'a str,
    pub tdd_path: &'a str,
    pub date: &'a str,
}

/// A template with `{{slug}}`, `{{title}}`, `{{id}}`, `{{tdd_path}}` and
/// `{{date}}` filled.
pub fn fill_template(body: &str, vars: &TemplateVars<'_>) -> String {
    body.replace("{{slug}}", vars.slug)
        .replace("{{title}}", vars.title)
        .replace("{{id}}", vars.id)
        .replace("{{tdd_path}}", vars.tdd_path)
        .replace("{{date}}", vars.date)
}

/// Why a brief or a schema could not be printed. [`ContentError::fix`] says
/// what to run instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentError {
    UnknownTask {
        task: String,
    },
    NoSuchPart {
        command: String,
        part: usize,
        total: usize,
    },
}

impl std::fmt::Display for ContentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContentError::UnknownTask { task } => write!(f, "no brief is named `{task}`"),
            ContentError::NoSuchPart {
                command,
                part,
                total: 1,
            } => write!(
                f,
                "`{command}` prints in one part, so there is no part {part}"
            ),
            ContentError::NoSuchPart {
                command,
                part,
                total,
            } => write!(
                f,
                "`{command}` prints in {total} parts, so there is no part {part}"
            ),
        }
    }
}

impl std::error::Error for ContentError {}

impl ContentError {
    /// The command that gets the reader on.
    pub fn fix(&self) -> String {
        match self {
            ContentError::UnknownTask { .. } => "vitrify brief".to_string(),
            ContentError::NoSuchPart { command, total, .. } if *total == 1 => command.clone(),
            ContentError::NoSuchPart { command, .. } => format!("{command} --part 1"),
        }
    }
}

/// The body of the brief index: each brief, who reads it, and when.
pub fn index_body() -> String {
    let mut out = String::from(
        "# vitrify briefs\n\n\
         Print a brief with `vitrify brief <task>`, then read all of it, to its end line:\n\
         every step is required.\n\n\
         | Task | Read by | When |\n\
         | --- | --- | --- |\n",
    );
    for b in &BRIEFS {
        out.push_str(&format!("| `{}` | {} | {} |\n", b.task, b.reader, b.when));
    }
    out.push_str(&format!("\n{}\n", in_parts_line()));
    out.push_str(
        "\n`author`, `change` and `run` are yours to follow. `generate`, `repair` and `judge`\n\
         are the prompts `vitrify run` gives its sessions: print one to see what a session is\n\
         told, not to follow it.\n\n\
         The schemas: `vitrify schema` prints the SDD schema and `vitrify schema tdd` the TDD\n\
         schema.\n",
    );
    out
}

/// The index's lines naming what prints in parts, so a reader knows every
/// command to run before it runs one: `Printed in parts: `vitrify brief
/// author` (2 parts), …`, then that the rest prints whole. Counted with the
/// placeholders unfilled; a setting's value is never long enough to move a
/// cut at a `##` heading.
fn in_parts_line() -> String {
    let mut docs: Vec<(String, &str)> = BRIEFS
        .iter()
        .map(|b| (format!("vitrify brief {}", b.task), b.asset.body))
        .collect();
    for s in [Schema::Sdd, Schema::Tdd] {
        docs.push((format!("vitrify schema {}", s.name()), s.asset().body));
    }
    let parted: Vec<String> = docs
        .iter()
        .filter_map(|(command, body)| {
            let n = part_count(command, body);
            (n > 1).then(|| format!("`{command}` ({n} parts)"))
        })
        .collect();
    if parted.is_empty() {
        "Every brief and schema prints whole.".to_string()
    } else {
        format!(
            "Printed in parts: {}, each part by `--part <n>`.\nEvery other brief and schema prints whole.",
            parted.join(", ")
        )
    }
}

/// The index of briefs, in its frame.
pub fn render_index(part: Option<usize>) -> Result<String, ContentError> {
    render("vitrify brief", &index_body(), part)
}

/// Brief `task` with its settings filled, in its frame.
pub fn render_brief(
    task: &str,
    part: Option<usize>,
    settings: &Settings,
) -> Result<String, ContentError> {
    let brief = brief(task).ok_or_else(|| ContentError::UnknownTask {
        task: task.to_string(),
    })?;
    let body = fill_slots(brief.asset.body, settings);
    let body = fill_settings(&body, settings);
    render(&format!("vitrify brief {task}"), &body, part)
}

/// A schema with its settings filled, in its frame.
pub fn render_schema(
    schema: Schema,
    part: Option<usize>,
    settings: &Settings,
) -> Result<String, ContentError> {
    let body = fill_slots(schema.asset().body, settings);
    let body = fill_settings(&body, settings);
    render(&format!("vitrify schema {}", schema.name()), &body, part)
}

/// The most one printed part may hold, frame included: the smallest output cap
/// among the supported harnesses.
pub const MAX_BYTES: usize = 10 * 1024;
pub const MAX_LINES: usize = 250;

/// Room kept free for a part's frame when its pieces are packed.
const FRAME_BYTES: usize = 2048;
const FRAME_LINES: usize = 24;

const READ_WHOLE: &str = "Never cut it, or a file you saved it to, with head, tail, grep or sed -n. If that end line is not in what you read, or your tool says it truncated the output";

/// `body` in its frame: whole when it fits in one part, else part `part` (the
/// first when `None`) of its parts. `command` is the command that prints it,
/// without `--part`. The result ends with a newline, and its length in bytes
/// is the one its first line states.
pub fn render(command: &str, body: &str, part: Option<usize>) -> Result<String, ContentError> {
    let body = body.trim_end_matches('\n');
    let whole = frame(|lines, bytes| single(command, body, lines, bytes));
    if fits(&whole) {
        return match part {
            None | Some(1) => Ok(whole),
            Some(p) => Err(ContentError::NoSuchPart {
                command: command.to_string(),
                part: p,
                total: 1,
            }),
        };
    }
    let parts = pack(body);
    let total = parts.len();
    let k = part.unwrap_or(1);
    if k == 0 || k > total {
        return Err(ContentError::NoSuchPart {
            command: command.to_string(),
            part: k,
            total,
        });
    }
    Ok(frame(|lines, bytes| {
        in_parts(command, &parts, k, lines, bytes)
    }))
}

/// How many parts `body` prints in.
pub fn part_count(command: &str, body: &str) -> usize {
    let body = body.trim_end_matches('\n');
    if fits(&frame(|lines, bytes| single(command, body, lines, bytes))) {
        1
    } else {
        pack(body).len()
    }
}

fn fits(text: &str) -> bool {
    text.len() <= MAX_BYTES && text.lines().count() <= MAX_LINES
}

/// Renders with the output's own line and byte counts filled in. The line
/// count does not depend on the digits, so one draft measures it; the byte
/// count is the one whose digits make the output exactly that long.
fn frame(render: impl Fn(usize, usize) -> String) -> String {
    let lines = render(0, 0).lines().count();
    let without_digits = render(lines, 0).len() - 1;
    let mut digits = 1;
    loop {
        let bytes = without_digits + digits;
        if bytes.to_string().len() == digits {
            return render(lines, bytes);
        }
        digits += 1;
    }
}

fn single(command: &str, body: &str, lines: usize, bytes: usize) -> String {
    let end = format!("— end of {command} ({lines} lines) —");
    format!(
        "{command} — {lines} lines, {bytes} bytes; ends with \"{end}\"\n\
         Read all of it before acting on any of it. {READ_WHOLE}, run `{command} > <file>` and read the file to its end.\n\
         \n\
         {body}\n\
         \n\
         {end}\n"
    )
}

fn in_parts(command: &str, parts: &[Part], k: usize, lines: usize, bytes: usize) -> String {
    let total = parts.len();
    let end = if k < total {
        format!(
            "— end of {command}, part {k} of {total} ({lines} lines); next: {command} --part {} —",
            k + 1
        )
    } else {
        format!("— end of {command}, part {k} of {total} ({lines} lines), the last part —")
    };
    let width = parts
        .iter()
        .map(|p| p.label.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = format!(
        "{command} — part {k} of {total}, {lines} lines, {bytes} bytes; ends with \"{end}\"\n\
         Read all {total} parts before acting on any of them:\n"
    );
    for (i, p) in parts.iter().enumerate() {
        let n = i + 1;
        out.push_str(&format!(
            "  part {n}  {:<width$}  `{command} --part {n}`\n",
            p.label
        ));
    }
    out.push_str(&format!(
        "Never cut a part, or a file you saved it to, with head, tail, grep or sed -n. If its end line is not in what you read, or your tool says it truncated the output, run the part's command with `> <file>` and read the file to its end.\n\
         \n\
         {}\n\
         \n\
         {end}\n",
        parts[k - 1].body
    ));
    out
}

struct Part {
    label: String,
    body: String,
}

/// A run of the body with its short label.
struct Piece<'a> {
    label: String,
    text: &'a str,
}

impl Piece<'_> {
    fn fits_room(&self) -> bool {
        self.text.len() <= MAX_BYTES - FRAME_BYTES
            && self.text.lines().count() <= MAX_LINES - FRAME_LINES
    }
}

/// Where a piece may be cut, finest last.
#[derive(Clone, Copy)]
enum Cut {
    H2,
    H3,
    Paragraph,
}

/// Cuts `text` at its break lines: a heading of the cut's level, or for
/// [`Cut::Paragraph`] the first line after a blank one. A line inside a fenced
/// block is never a break. The first piece keeps `first`; later pieces are
/// labelled by their heading, or `first (cont.)` for a paragraph.
fn split<'a>(text: &'a str, cut: Cut, first: &str) -> Vec<Piece<'a>> {
    let mut starts: Vec<(usize, String)> = vec![(0, first.to_string())];
    let (mut fenced, mut prev_blank, mut at) = (false, false, 0);
    for line in text.split_inclusive('\n') {
        let blank = line.trim().is_empty();
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && at > 0 {
            let label = match cut {
                Cut::H2 => line.strip_prefix("## ").map(|h| label(h.trim_end())),
                Cut::H3 => line.strip_prefix("### ").map(|h| label(h.trim_end())),
                Cut::Paragraph => (prev_blank && !blank).then(|| format!("{first} (cont.)")),
            };
            if let Some(label) = label {
                starts.push((at, label));
            }
        } else if !fenced
            && at == 0
            && let Cut::H2 = cut
            && let Some(h) = line.strip_prefix("## ")
        {
            starts[0].1 = label(h.trim_end());
        }
        prev_blank = blank;
        at += line.len();
    }
    starts.push((text.len(), String::new()));
    starts
        .windows(2)
        .filter(|w| w[0].0 < w[1].0)
        .map(|w| Piece {
            label: w[0].1.clone(),
            text: &text[w[0].0..w[1].0],
        })
        .collect()
}

/// `1. Shape & Layout` → `§1`; `6.2 Front matter` → `§6.2`; `The loop — why`
/// → `The loop`. At most 30 characters.
fn label(heading: &str) -> String {
    let number: String = heading
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let number = number.trim_end_matches('.');
    if !number.is_empty() {
        return format!("§{number}");
    }
    let name = heading.split(" — ").next().unwrap_or(heading).trim();
    name.chars().take(30).collect()
}

/// The pieces of `piece` that fit a part by themselves, cut at the finest
/// headings needed. A piece with no break left stays whole.
fn fit<'a>(piece: Piece<'a>, cuts: &[Cut]) -> Vec<Piece<'a>> {
    let Some((&cut, rest)) = cuts.split_first() else {
        return vec![piece];
    };
    if piece.fits_room() {
        return vec![piece];
    }
    let cut_up = split(piece.text, cut, &piece.label);
    if cut_up.len() < 2 {
        return fit(piece, rest);
    }
    cut_up.into_iter().flat_map(|p| fit(p, rest)).collect()
}

/// The body's pieces packed in order into parts, each leaving room for its
/// frame. The body is cut at its `##` headings; a section too long for a part
/// by itself is cut at its `###` headings, then at its paragraphs.
fn pack(body: &str) -> Vec<Part> {
    let byte_room = MAX_BYTES - FRAME_BYTES;
    let line_room = MAX_LINES - FRAME_LINES;
    let mut groups: Vec<Vec<Piece>> = Vec::new();
    let (mut bytes, mut lines) = (0, 0);
    let pieces = split(body, Cut::H2, "intro")
        .into_iter()
        .flat_map(|s| fit(s, &[Cut::H3, Cut::Paragraph]));
    for p in pieces {
        let (b, l) = (p.text.len(), p.text.lines().count());
        match groups.last_mut() {
            Some(g) if bytes + b <= byte_room && lines + l <= line_room => g.push(p),
            _ => {
                groups.push(vec![p]);
                (bytes, lines) = (0, 0);
            }
        }
        bytes += b;
        lines += l;
    }
    groups
        .into_iter()
        .map(|g| {
            let first = &g[0].label;
            let last = &g[g.len() - 1].label;
            let label = if g.len() == 1 || first == last {
                first.clone()
            } else {
                format!("{first}–{last}")
            };
            let body: String = g.iter().map(|p| p.text).collect();
            Part {
                label,
                body: body.trim_matches('\n').to_string(),
            }
        })
        .collect()
}
