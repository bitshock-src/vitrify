//! `sdd.md`: front matter keys and body regions.

use super::text::{FrontMatter, Section, Value, parse_front_matter, sections, split_front_matter};
use super::{Contract, Decisions, Diagnostic, FileRef, SCHEMA_VERSION, Unit, globs, resolve};
use crate::glob::Glob;
use crate::state::State;

/// An SDD's `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum SddStatus {
    /// Never built or tested.
    Draft,
    /// Built and tested by runs.
    Active,
}

/// The commands of `commands:`, each as written: a shell command or `none`.
/// `None` is a missing key.
///
/// The four test-pass steps are required; `check` is optional (absent is
/// `none`). `check` is the fast per-unit check a session runs through
/// `vitrify check`: no test pass runs it and the test key leaves it out,
/// since it is advisory.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Commands {
    /// Brings the environment up to date.
    pub bootstrap: Option<String>,
    /// Builds, trusting no stale output.
    pub build: Option<String>,
    /// Lints.
    pub lint: Option<String>,
    /// Runs the whole suite.
    pub test: Option<String>,
    /// The fast per-unit check sessions run, with a unit's owned files as
    /// its arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

impl Commands {
    /// The step names, in the order a test pass runs them and the test key
    /// serializes them. `check` is not one: no test pass runs it.
    pub const STEPS: [&'static str; 4] = ["bootstrap", "build", "lint", "test"];

    /// The command of a step, or of `check`, as written (`none` included);
    /// `None` when the key is missing or the name is unknown.
    pub fn get(&self, step: &str) -> Option<&str> {
        match step {
            "bootstrap" => self.bootstrap.as_deref(),
            "build" => self.build.as_deref(),
            "lint" => self.lint.as_deref(),
            "test" => self.test.as_deref(),
            "check" => self.check.as_deref(),
            _ => None,
        }
    }

    /// The command to run for a step: `None` when it is `none` or missing.
    pub fn runs(&self, step: &str) -> Option<&str> {
        self.get(step).filter(|c| *c != "none")
    }
}

/// One SDD: `sdd.md` and its bundle.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Sdd {
    /// `sdd`: the slug.
    pub slug: String,
    /// The bundle directory, repository-relative (`""` at the root).
    pub dir: String,
    /// `sdd.md`.
    pub file: FileRef,
    /// `title`.
    pub title: Option<String>,
    /// `schema_version` as written; only `4.0` is read further.
    pub schema_version: String,
    /// `status`; `None` when missing or not `Draft` or `Active`.
    pub status: Option<SddStatus>,
    /// `tdd` as written.
    pub tdd: Option<String>,
    /// The TDD's repository path, resolved from this file's directory.
    pub tdd_path: Option<String>,
    /// `scope_roots`.
    pub scope_roots: Vec<Glob>,
    /// `depends_on`, each slug once, in file order.
    pub depends_on: Vec<String>,
    /// `inputs`; `None` when the key is absent, so the default applies.
    pub inputs: Option<Vec<Glob>>,
    /// `tests`.
    pub tests: Vec<Glob>,
    /// `unmanaged`.
    pub unmanaged: Vec<Glob>,
    /// `commands`.
    pub commands: Commands,
    /// The front matter as parsed, with each key's line.
    #[serde(skip)]
    pub front_matter: FrontMatter,
    /// The body's `##` regions, in file order.
    pub sections: Vec<Section>,
    /// The global region: Ground Rules, then Technology Decisions (see
    /// [`global_region`]).
    #[serde(skip)]
    pub global_region: String,
    /// The units, sorted by id.
    pub units: Vec<Unit>,
    /// The contracts, sorted by id.
    pub contracts: Vec<Contract>,
    /// `decisions.md`, when tracked.
    pub decisions: Option<Decisions>,
    /// `state.json`, when tracked.
    pub state_file: Option<FileRef>,
    /// `state.json` parsed; `None` when absent or when it does not parse
    /// (then a diagnostic says why).
    #[serde(skip)]
    pub state: Option<State>,
    /// The pre-written tests: tracked files `tests:` matches that no unit of
    /// this SDD owns, sorted.
    pub prewritten_tests: Vec<String>,
    /// Problems in this SDD's files.
    pub diagnostics: Vec<Diagnostic>,
}

impl Sdd {
    /// Whether the SDD is at schema 4.0, the only version read further.
    pub fn is_supported(&self) -> bool {
        self.schema_version == SCHEMA_VERSION
    }

    /// The unit with this id.
    pub fn unit(&self, id: &str) -> Option<&Unit> {
        self.units.iter().find(|u| u.id == id)
    }

    /// The contract with this id.
    pub fn contract(&self, id: &str) -> Option<&Contract> {
        self.contracts.iter().find(|c| c.id == id)
    }

    /// Whether the question `Q-###` is an open entry of `decisions.md`.
    pub fn is_open(&self, question: &str) -> bool {
        self.decisions.as_ref().is_some_and(|d| d.is_open(question))
    }

    /// The `##` region with this heading.
    pub fn section(&self, heading: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.heading == heading)
    }
}

/// The keys `sdd.md` front matter may have.
const KEYS: [&str; 11] = [
    "sdd",
    "title",
    "schema_version",
    "status",
    "tdd",
    "scope_roots",
    "depends_on",
    "inputs",
    "tests",
    "unmanaged",
    "commands",
];

/// The global region of an `sdd.md` text: its `## Ground Rules` region,
/// then its `## Technology Decisions` region, each from its heading line to
/// the line before the next `## ` heading, trailing blank lines dropped,
/// every line ending in `\n`, the two joined by one blank line. A missing
/// region is left out. Lines end in `\n` whatever the file used.
pub fn global_region(text: &str) -> String {
    let body = match split_front_matter(text) {
        Some(s) => (s.body, s.body_line),
        None => (text, 1),
    };
    region_of(&sections(body.0, body.1))
}

fn region_of(secs: &[Section]) -> String {
    let find = |h: &str| {
        secs.iter()
            .find(|s| s.heading == h)
            .map(|s| s.text.as_str())
    };
    let parts: Vec<&str> = ["Ground Rules", "Technology Decisions"]
        .into_iter()
        .filter_map(find)
        .collect();
    parts.join("\n")
}

/// Parses `sdd.md`. `None` when its front matter lacks `sdd:` or
/// `schema_version:`, which makes it no SDD.
pub(super) fn parse(file: FileRef, text: &str) -> Option<Sdd> {
    let split = split_front_matter(text)?;
    let path = file.path.clone();
    let (fm, problems) = parse_front_matter(split.block, split.block_line);
    fm.get("sdd")?;
    fm.get("schema_version")?;
    let mut d: Vec<Diagnostic> = problems
        .into_iter()
        .map(|(l, m)| Diagnostic::new(&path, Some(l), m))
        .collect();
    let line = |k: &str| fm.get(k).map(|f| f.line);
    let dir = path
        .strip_suffix("sdd.md")
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    let slug = fm.str("sdd").unwrap_or("").to_string();
    let schema_version = fm.str("schema_version").unwrap_or("").to_string();
    let mut s = Sdd {
        slug,
        dir,
        file,
        title: None,
        schema_version,
        status: None,
        tdd: None,
        tdd_path: None,
        scope_roots: Vec::new(),
        depends_on: Vec::new(),
        inputs: None,
        tests: Vec::new(),
        unmanaged: Vec::new(),
        commands: Commands::default(),
        front_matter: FrontMatter::default(),
        sections: Vec::new(),
        global_region: String::new(),
        units: Vec::new(),
        contracts: Vec::new(),
        decisions: None,
        state_file: None,
        state: None,
        prewritten_tests: Vec::new(),
        diagnostics: Vec::new(),
    };
    if !s
        .slug
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || s.slug.is_empty()
    {
        d.push(Diagnostic::new(
            &path,
            line("sdd"),
            format!("slug `{}` is not `[a-z0-9-]+`", s.slug),
        ));
    }
    if !s.is_supported() {
        d.push(Diagnostic::new(
            &path,
            line("schema_version"),
            format!(
                "schema_version `{}` is not {SCHEMA_VERSION}",
                s.schema_version
            ),
        ));
        s.front_matter = fm;
        s.diagnostics = d;
        return Some(s);
    }
    for f in &fm.fields {
        if !KEYS.contains(&f.key.as_str()) {
            d.push(Diagnostic::new(
                &path,
                Some(f.line),
                format!("unknown key `{}`", f.key),
            ));
        }
    }
    for k in ["title", "status", "tdd", "scope_roots", "commands"] {
        if fm.get(k).is_none() {
            d.push(Diagnostic::new(&path, None, format!("missing key `{k}`")));
        }
    }
    s.title = fm.str("title").map(str::to_string);
    s.status = match fm.str("status") {
        Some("Draft") => Some(SddStatus::Draft),
        Some("Active") => Some(SddStatus::Active),
        Some(other) => {
            d.push(Diagnostic::new(
                &path,
                line("status"),
                format!("status `{other}` is not Draft or Active"),
            ));
            None
        }
        None => None,
    };
    s.tdd = fm.str("tdd").map(str::to_string);
    if let Some(t) = &s.tdd {
        s.tdd_path = resolve(&s.dir, t);
        if s.tdd_path.is_none() {
            d.push(Diagnostic::new(
                &path,
                line("tdd"),
                format!("tdd `{t}` leaves the repository"),
            ));
        }
    }
    let list = |k: &str, d: &mut Vec<Diagnostic>| -> Vec<String> {
        match fm.get(k).map(|f| &f.value) {
            Some(Value::Map(_)) => {
                d.push(Diagnostic::new(
                    &path,
                    line(k),
                    format!("`{k}` must be a list"),
                ));
                Vec::new()
            }
            _ => fm.list(k).unwrap_or_default(),
        }
    };
    let roots = list("scope_roots", &mut d);
    if fm.get("scope_roots").is_some() && roots.is_empty() {
        d.push(Diagnostic::new(
            &path,
            line("scope_roots"),
            "`scope_roots` is empty",
        ));
    }
    s.scope_roots = globs(&roots, "scope_roots", &path, line("scope_roots"), &mut d);
    for dep in list("depends_on", &mut d) {
        if !s.depends_on.contains(&dep) {
            s.depends_on.push(dep);
        }
    }
    if fm.get("inputs").is_some() {
        let items = list("inputs", &mut d);
        s.inputs = Some(globs(&items, "inputs", &path, line("inputs"), &mut d));
    }
    s.tests = globs(
        &list("tests", &mut d),
        "tests",
        &path,
        line("tests"),
        &mut d,
    );
    s.unmanaged = globs(
        &list("unmanaged", &mut d),
        "unmanaged",
        &path,
        line("unmanaged"),
        &mut d,
    );
    match fm.get("commands").map(|f| &f.value) {
        Some(Value::Map(m)) => {
            for (k, v) in m {
                let slot = match k.as_str() {
                    "bootstrap" => &mut s.commands.bootstrap,
                    "build" => &mut s.commands.build,
                    "lint" => &mut s.commands.lint,
                    "test" => &mut s.commands.test,
                    "check" => &mut s.commands.check,
                    _ => {
                        d.push(Diagnostic::new(
                            &path,
                            line("commands"),
                            format!("unknown command `{k}`"),
                        ));
                        continue;
                    }
                };
                if v.is_empty() {
                    d.push(Diagnostic::new(
                        &path,
                        line("commands"),
                        format!("command `{k}` is empty: write a command or `none`"),
                    ));
                } else {
                    *slot = Some(v.clone());
                }
            }
        }
        Some(_) => d.push(Diagnostic::new(
            &path,
            line("commands"),
            "`commands` must be a map of bootstrap, build, lint, test and an optional check",
        )),
        None => {}
    }
    s.sections = sections(split.body, split.body_line);
    for h in ["Overview", "Ground Rules", "Technology Decisions"] {
        let n = s.sections.iter().filter(|x| x.heading == h).count();
        if n == 0 {
            d.push(Diagnostic::new(
                &path,
                None,
                format!("missing region `## {h}`"),
            ));
        } else if n > 1 {
            d.push(Diagnostic::new(
                &path,
                None,
                format!("region `## {h}` appears {n} times"),
            ));
        }
    }
    s.global_region = region_of(&s.sections);
    s.front_matter = fm;
    s.diagnostics = d;
    Some(s)
}
