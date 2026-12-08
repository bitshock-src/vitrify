//! The harness CLIs (Claude Code, Codex, OpenCode), their roles and the
//! probe record.
//!
//! - **Role profiles** are the `[harness.<name>]` tables of the settings
//!   files: the CLI's spellings of its model and effort flags, and per role
//!   (`generate`, `repair`, `judge`) a model, an effort, more argv and
//!   variables.
//! - **The probe record** is the home file's `[probe]` tables: what
//!   `vitrify init` and `vitrify probe` found. Only recorded spellings are
//!   ever run.
//! - **For the run**: [`select`] takes the harness, [`Selected::command`]
//!   describes a session's process (the run spawns it), and [`parse_stream`]
//!   reads a harness's streamed output back into the final assistant text,
//!   the cost and the shell commands the session ran.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Settings;
use crate::exit;

/// A harness CLI vitrify can drive, in the order a run prefers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Claude,
    Codex,
    Opencode,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Claude, Kind::Codex, Kind::Opencode];

    /// The CLI's program name, and its name in settings and the record.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Claude => "claude",
            Kind::Codex => "codex",
            Kind::Opencode => "opencode",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The headless spelling that streams the session as it happens, one
    /// JSON event per line, so a log holds everything up to the moment a
    /// session stops. The probe records it when the CLI accepts it.
    pub fn headless(self) -> &'static [&'static str] {
        match self {
            Kind::Claude => &[
                "claude",
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
            ],
            Kind::Codex => &["codex", "exec", "--json", "--skip-git-repo-check"],
            Kind::Opencode => &["opencode", "run", "--format", "json"],
        }
    }
}

/// What a session or call is for; each has its own profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// A unit's first session: reads and writes files, no shell.
    Generate,
    /// A repair session: reads and writes files, and a shell to check its fix.
    Repair,
    /// Failures no path explains: nothing but the prompt.
    Judge,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Generate, Role::Repair, Role::Judge];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Generate => "generate",
            Role::Repair => "repair",
            Role::Judge => "judge",
        }
    }
}

/// How a harness takes its prompt: on stdin, or as its last argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Prompt {
    Stdin,
    Argument,
}

impl Prompt {
    pub const ALL: [Prompt; 2] = [Prompt::Stdin, Prompt::Argument];

    pub fn describe(self) -> &'static str {
        match self {
            Prompt::Stdin => "prompt on stdin",
            Prompt::Argument => "prompt as the last argument",
        }
    }
}

// ---------------------------------------------------------------- profiles

/// One role's settings for one harness.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleProfile {
    /// Empty leaves out the model flag: the harness's default applies.
    pub model: String,
    /// Empty leaves out the effort flag.
    pub effort: String,
    /// More argv, after the model and effort flags, as written.
    pub args: Vec<String>,
    /// Variables set for the role's sessions.
    pub env: BTreeMap<String, String>,
}

/// One harness's flag spellings and role profiles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HarnessProfile {
    /// The model flag, with `{model}` where the model goes.
    pub model_flag: Vec<String>,
    /// The effort flag, with `{effort}` where the effort goes. It may also
    /// contain `{model}` for a CLI that takes the model and its variant in
    /// one argument (OpenCode's `--model provider/model#variant`); then it
    /// replaces `model_flag` for a role that sets an effort.
    pub effort_flag: Vec<String>,
    pub generate: RoleProfile,
    pub repair: RoleProfile,
    pub judge: RoleProfile,
}

impl HarnessProfile {
    pub fn role(&self, role: Role) -> &RoleProfile {
        match role {
            Role::Generate => &self.generate,
            Role::Repair => &self.repair,
            Role::Judge => &self.judge,
        }
    }

    fn role_mut(&mut self, role: Role) -> &mut RoleProfile {
        match role {
            Role::Generate => &mut self.generate,
            Role::Repair => &mut self.repair,
            Role::Judge => &mut self.judge,
        }
    }

    /// The argv a role adds after the recorded headless spelling: the
    /// model flag, the effort flag, then its `args`. An effort flag that
    /// contains `{model}` carries both (OpenCode's
    /// `--model provider/model#variant`), so it replaces the model flag
    /// when the role sets an effort.
    pub fn role_args(&self, role: Role) -> Vec<String> {
        let r = self.role(role);
        let fill = |flag: &[String]| -> Vec<String> {
            flag.iter()
                .map(|a| {
                    a.replace("{model}", &r.model)
                        .replace("{effort}", &r.effort)
                })
                .collect()
        };
        let combined =
            !r.effort.is_empty() && self.effort_flag.iter().any(|a| a.contains("{model}"));
        let mut out = Vec::new();
        if !r.model.is_empty() && !combined {
            out.extend(fill(&self.model_flag));
        }
        if !r.effort.is_empty() {
            out.extend(fill(&self.effort_flag));
        }
        out.extend(r.args.iter().cloned());
        out
    }
}

/// The major version of an `--version` line such as `opencode 2.4.6`.
fn major_version(version: &str) -> Option<u64> {
    version.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        parts.next()?.parse::<u64>().ok()?;
        Some(major)
    })
}

impl HarnessProfile {
    /// OpenCode 2.x takes the variant in `--model provider/model#variant`;
    /// 1.x takes `--variant <effort>`. Adapt the two shipped spellings so a
    /// profile written for either runs on the installed CLI; a custom
    /// spelling is left alone.
    pub fn adapt_opencode(&mut self, version: Option<&str>) {
        let Some(major) = version.and_then(major_version) else {
            return;
        };
        let is = |spelling: &[&str]| {
            self.effort_flag.len() == spelling.len()
                && self.effort_flag.iter().zip(spelling).all(|(a, b)| a == b)
        };
        let legacy = ["--variant", "{effort}"];
        let combined = ["--model", "{model}#{effort}"];
        if major >= 2 && is(&legacy) {
            self.effort_flag = combined.iter().map(|s| s.to_string()).collect();
        } else if major < 2 && is(&combined) {
            self.effort_flag = legacy.iter().map(|s| s.to_string()).collect();
        }
    }
}

/// The role profiles of every harness the settings name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profiles {
    pub harnesses: BTreeMap<Kind, HarnessProfile>,
}

impl Profiles {
    /// The profile of `kind`; a harness the settings do not name has an
    /// empty one, so only the recorded spelling runs.
    pub fn get(&self, kind: Kind) -> HarnessProfile {
        self.harnesses.get(&kind).cloned().unwrap_or_default()
    }

    /// The profiles of the settings files, a later one overriding an earlier
    /// one key by key: a repository's `[harness.claude.generate]` that sets
    /// only `model` keeps the home file's effort and args. Each file's keys
    /// are checked on their own, so an error names its file.
    pub fn from_layers(layers: &[(&toml::Table, String)]) -> anyhow::Result<Profiles> {
        let mut merged = toml::Table::new();
        for (table, label) in layers {
            let Some(harness) = table.get("harness").and_then(|h| h.as_table()) else {
                continue;
            };
            parse_harnesses(harness, label, false)?;
            overlay(&mut merged, harness);
        }
        let label = layers
            .iter()
            .map(|(_, l)| l.as_str())
            .collect::<Vec<_>>()
            .join(" with ");
        parse_harnesses(&merged, &label, true)
    }
}

fn overlay(base: &mut toml::Table, top: &toml::Table) {
    for (k, v) in top {
        match (base.get_mut(k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(t)) => overlay(b, t),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Parses the tables under `[harness]` (`preferred` is a setting, read with
/// the others). `whole` adds the checks that look across keys, which hold
/// only once every file is merged.
fn parse_harnesses(harness: &toml::Table, label: &str, whole: bool) -> anyhow::Result<Profiles> {
    let bad = |path: &str, why: &str| {
        exit::refuse(
            format!("{label}: `{path}` {why}"),
            format!("correct `{path}` in {label}"),
        )
    };
    let strings = |v: &toml::Value, path: &str| -> anyhow::Result<Vec<String>> {
        v.as_array()
            .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect())
            .ok_or_else(|| bad(path, "must be an array of strings"))
    };
    let mut profiles = Profiles::default();
    for (name, value) in harness {
        if name == "preferred" {
            continue;
        }
        let key = format!("harness.{name}");
        let Some(kind) = Kind::from_name(name) else {
            return Err(bad(&key, "is not a harness (claude, codex, opencode)"));
        };
        let table = value
            .as_table()
            .ok_or_else(|| bad(&key, "must be a table"))?;
        let mut hp = HarnessProfile::default();
        for (hk, hv) in table {
            let path = format!("{key}.{hk}");
            match hk.as_str() {
                "model_flag" => hp.model_flag = strings(hv, &path)?,
                "effort_flag" => hp.effort_flag = strings(hv, &path)?,
                _ => {
                    let Some(role) = Role::ALL.into_iter().find(|r| r.as_str() == hk) else {
                        return Err(bad(
                            &path,
                            "is not a known key (model_flag, effort_flag, generate, repair, judge)",
                        ));
                    };
                    let rt = hv.as_table().ok_or_else(|| bad(&path, "must be a table"))?;
                    let rp = hp.role_mut(role);
                    for (rk, rv) in rt {
                        let p = format!("{path}.{rk}");
                        let text = || {
                            rv.as_str()
                                .map(|s| s.trim().to_string())
                                .ok_or_else(|| bad(&p, "must be a string"))
                        };
                        match rk.as_str() {
                            "model" => rp.model = text()?,
                            "effort" => rp.effort = text()?,
                            "args" => rp.args = strings(rv, &p)?,
                            "env" => {
                                let t = rv
                                    .as_table()
                                    .ok_or_else(|| bad(&p, "must be a table of strings"))?;
                                for (ek, ev) in t {
                                    let ev = ev.as_str().ok_or_else(|| {
                                        bad(&format!("{p}.{ek}"), "must be a string")
                                    })?;
                                    rp.env.insert(ek.clone(), ev.to_string());
                                }
                            }
                            _ => {
                                return Err(bad(
                                    &p,
                                    "is not a known key (model, effort, args, env)",
                                ));
                            }
                        }
                    }
                }
            }
        }
        if whole {
            for role in Role::ALL {
                let r = hp.role(role);
                if !r.model.is_empty() && !hp.model_flag.iter().any(|a| a.contains("{model}")) {
                    return Err(bad(
                        &format!("{key}.model_flag"),
                        &format!(
                            "must contain {{model}} when {key}.{}.model is set",
                            role.as_str()
                        ),
                    ));
                }
                if !r.effort.is_empty() && !hp.effort_flag.iter().any(|a| a.contains("{effort}")) {
                    return Err(bad(
                        &format!("{key}.effort_flag"),
                        &format!(
                            "must contain {{effort}} when {key}.{}.effort is set",
                            role.as_str()
                        ),
                    ));
                }
                if !r.effort.is_empty()
                    && r.model.is_empty()
                    && hp.effort_flag.iter().any(|a| a.contains("{model}"))
                {
                    return Err(bad(
                        &format!("{key}.{}.model", role.as_str()),
                        &format!("must be set when {key}.effort_flag contains {{model}}"),
                    ));
                }
            }
        }
        profiles.harnesses.insert(kind, hp);
    }
    Ok(profiles)
}

// ---------------------------------------------------------------- the record

/// The `[probe]` tables of `~/.vitrify/config.toml`: what the last
/// `vitrify init` or `vitrify probe` found on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeRecord {
    /// `git --version`; absent when git was not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude: Option<HarnessRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<HarnessRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode: Option<HarnessRecord>,
}

/// What the probe found for one harness CLI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRecord {
    /// Whether the CLI is on PATH.
    pub found: bool,
    /// Its `--version`, first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The headless streaming spelling it accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless: Option<Vec<String>>,
    /// How it takes the prompt with that spelling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<Prompt>,
    /// Why the headless spelling failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate: Option<RoleRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<RoleRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge: Option<RoleRecord>,
}

/// Whether one role ran with its flags, and why not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleRecord {
    pub works: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

impl ProbeRecord {
    /// The record of a `probe` value. A record that does not read as one
    /// is empty: no harness is working until `vitrify probe` rewrites it.
    pub fn from_toml(value: &toml::Value) -> ProbeRecord {
        value.clone().try_into().unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        *self == ProbeRecord::default()
    }

    pub fn get(&self, kind: Kind) -> Option<&HarnessRecord> {
        match kind {
            Kind::Claude => self.claude.as_ref(),
            Kind::Codex => self.codex.as_ref(),
            Kind::Opencode => self.opencode.as_ref(),
        }
    }

    pub fn set(&mut self, kind: Kind, record: HarnessRecord) {
        let slot = match kind {
            Kind::Claude => &mut self.claude,
            Kind::Codex => &mut self.codex,
            Kind::Opencode => &mut self.opencode,
        };
        *slot = Some(record);
    }

    /// The record as `config.toml` carries it: a `[probe]` table and one
    /// table per harness and role under it.
    pub fn to_toml(&self) -> String {
        #[derive(Serialize)]
        struct Wrapper<'a> {
            probe: &'a ProbeRecord,
        }
        let body = toml::to_string(&Wrapper { probe: self }).unwrap_or_default();
        let mut out = String::from(
            "# What `vitrify init` and `vitrify probe` found on this machine.\n\
             # Run `vitrify probe` rather than edit these tables.\n",
        );
        if !body.trim_start().starts_with("[probe]") {
            out.push_str("[probe]\n");
        }
        out.push_str(&body);
        out
    }
}

impl HarnessRecord {
    pub fn role(&self, role: Role) -> Option<&RoleRecord> {
        match role {
            Role::Generate => self.generate.as_ref(),
            Role::Repair => self.repair.as_ref(),
            Role::Judge => self.judge.as_ref(),
        }
    }

    pub fn set_role(&mut self, role: Role, record: RoleRecord) {
        let slot = match role {
            Role::Generate => &mut self.generate,
            Role::Repair => &mut self.repair,
            Role::Judge => &mut self.judge,
        };
        *slot = Some(record);
    }

    /// Working: found, its headless spelling recorded, and every role ran.
    pub fn works(&self) -> bool {
        self.found
            && self.headless.as_ref().is_some_and(|h| !h.is_empty())
            && self.prompt.is_some()
            && Role::ALL
                .into_iter()
                .all(|r| self.role(r).is_some_and(|rr| rr.works))
    }
}

// ---------------------------------------------------------------- for the run

/// The harness a run uses, with what the probe recorded for it and its
/// role profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub kind: Kind,
    /// The recorded headless spelling: program first.
    pub headless: Vec<String>,
    pub prompt: Prompt,
    pub profile: HarnessProfile,
}

/// Takes the harness from the probe record: `harness.preferred`, else the
/// first of claude, codex and opencode recorded as working. Refuses, naming
/// `vitrify probe`, when none is.
pub fn select(
    settings: &Settings,
    record: &ProbeRecord,
    profiles: &Profiles,
) -> anyhow::Result<Selected> {
    let preferred = settings.harness.preferred.as_str();
    let kind = if preferred.is_empty() {
        Kind::ALL
            .into_iter()
            .find(|k| record.get(*k).is_some_and(HarnessRecord::works))
            .ok_or_else(|| exit::refuse("no working harness is recorded", "vitrify probe"))?
    } else {
        let kind = Kind::from_name(preferred).ok_or_else(|| {
            exit::refuse(
                format!("harness.preferred names `{preferred}`, which is not a harness"),
                "set harness.preferred to claude, codex, opencode or \"\"",
            )
        })?;
        if !record.get(kind).is_some_and(HarnessRecord::works) {
            return Err(exit::refuse(
                format!("{preferred} (harness.preferred) is not recorded as working"),
                "vitrify probe",
            ));
        }
        kind
    };
    let Some(h) = record.get(kind) else {
        return Err(exit::refuse(
            "no working harness is recorded",
            "vitrify probe",
        ));
    };
    let (Some(headless), Some(prompt)) = (h.headless.clone(), h.prompt) else {
        return Err(exit::refuse(
            "no working harness is recorded",
            "vitrify probe",
        ));
    };
    let mut profile = profiles.get(kind);
    if kind == Kind::Opencode {
        profile.adapt_opencode(h.version.as_deref());
    }
    Ok(Selected {
        kind,
        headless,
        prompt,
        profile,
    })
}

/// A session's process, described for the run to spawn: in its own
/// process group, with its own `TMPDIR`, its output to log files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCommand {
    pub program: String,
    pub args: Vec<String>,
    /// Variables to set on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// What to write to stdin, then close it; `None`: stdin is null.
    pub stdin: Option<String>,
    pub cwd: PathBuf,
}

impl Selected {
    /// The process for one `role` session over `prompt`, run in `cwd`: the
    /// recorded headless spelling, the role's argv, and the prompt on
    /// stdin or as the last argument, as the probe recorded.
    pub fn command(&self, role: Role, prompt: &str, cwd: &Path) -> SessionCommand {
        let mut argv = self.headless.iter();
        let program = argv
            .next()
            .cloned()
            .unwrap_or_else(|| self.kind.name().to_string());
        let mut args: Vec<String> = argv.cloned().collect();
        args.extend(self.profile.role_args(role));
        let stdin = match self.prompt {
            Prompt::Stdin => Some(prompt.to_string()),
            Prompt::Argument => {
                args.push(prompt.to_string());
                None
            }
        };
        SessionCommand {
            program,
            args,
            env: self
                .profile
                .role(role)
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            stdin,
            cwd: cwd.to_path_buf(),
        }
    }
}

/// What a session's streamed output says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcript {
    /// The assistant's final text; the report line is its last line.
    pub text: String,
    /// The cost the harness reported, in US dollars; `None` when it reports none.
    pub cost_usd: Option<f64>,
    /// The shell commands the session ran, from the tool calls its log records.
    pub shell_commands: Vec<String>,
}

/// Reads a harness's streamed output (one JSON event per line, as its
/// headless spelling writes it). Lines that are not JSON are skipped, so a
/// truncated last line or a stray warning costs nothing. Output with no
/// event at all is taken as plain text.
pub fn parse_stream(kind: Kind, output: &str) -> Transcript {
    let events: Vec<serde_json::Value> = output
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter(|v| v.is_object())
        .collect();
    if events.is_empty() {
        return Transcript {
            text: output.trim().to_string(),
            ..Transcript::default()
        };
    }
    let mut t = Transcript::default();
    match kind {
        Kind::Claude => claude_events(&events, &mut t),
        Kind::Codex => codex_events(&events, &mut t),
        Kind::Opencode => opencode_events(&events, &mut t),
    }
    t
}

fn str_at<'a>(v: &'a serde_json::Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(|x| x.as_str())
}

/// Claude Code `stream-json`: `assistant` events carry text and `tool_use`
/// blocks (`Bash` with `input.command`); the closing `result` event carries
/// the final text and `total_cost_usd`.
fn claude_events(events: &[serde_json::Value], t: &mut Transcript) {
    let mut result = None;
    for v in events {
        match str_at(v, "/type") {
            Some("assistant") => {
                let blocks = v.pointer("/message/content").and_then(|c| c.as_array());
                let mut text = String::new();
                for b in blocks.into_iter().flatten() {
                    match str_at(b, "/type") {
                        Some("text") => text.push_str(str_at(b, "/text").unwrap_or("")),
                        Some("tool_use") if str_at(b, "/name") == Some("Bash") => {
                            t.shell_commands
                                .push(str_at(b, "/input/command").unwrap_or("").to_string());
                        }
                        _ => {}
                    }
                }
                if !text.is_empty() {
                    t.text = text;
                }
            }
            Some("result") => {
                if let Some(r) = str_at(v, "/result") {
                    result = Some(r.to_string());
                }
                if let Some(c) = v.get("total_cost_usd").and_then(|c| c.as_f64()) {
                    t.cost_usd = Some(c);
                }
            }
            _ => {}
        }
    }
    if let Some(r) = result {
        t.text = r;
    }
}

/// Codex `exec --json`: `item.completed` events whose item is an
/// `agent_message` (its `text`) or a `command_execution` (its `command`),
/// counted once per item id. Codex's other event shape (`msg.type` of
/// `agent_message`, `exec_command_begin`, `task_complete`) reads the same.
/// Codex reports tokens, not a cost.
fn codex_events(events: &[serde_json::Value], t: &mut Transcript) {
    let mut seen = std::collections::BTreeSet::new();
    for v in events {
        match str_at(v, "/type") {
            Some("item.started" | "item.updated" | "item.completed") => {
                let id = str_at(v, "/item/id").unwrap_or("").to_string();
                match str_at(v, "/item/type") {
                    Some("agent_message") if str_at(v, "/type") == Some("item.completed") => {
                        t.text = str_at(v, "/item/text").unwrap_or("").to_string();
                    }
                    Some("command_execution") if seen.insert(id) => {
                        t.shell_commands
                            .push(str_at(v, "/item/command").unwrap_or("").to_string());
                    }
                    _ => {}
                }
            }
            _ => match str_at(v, "/msg/type") {
                Some("agent_message") => {
                    t.text = str_at(v, "/msg/message").unwrap_or("").to_string();
                }
                Some("task_complete") => {
                    if let Some(m) = str_at(v, "/msg/last_agent_message") {
                        t.text = m.to_string();
                    }
                }
                Some("exec_command_begin") => {
                    let cmd = match v.pointer("/msg/command") {
                        Some(serde_json::Value::Array(a)) => a
                            .iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(" "),
                        Some(serde_json::Value::String(s)) => s.clone(),
                        _ => String::new(),
                    };
                    t.shell_commands.push(cmd);
                }
                _ => {}
            },
        }
    }
}

/// OpenCode `run --format json`: `text` events carry `part.text`,
/// `tool_use` events whose `part.tool` is `bash` (OpenCode 1.x) or `shell`
/// (2.x) carry `part.state.input.command`, and each `step_finish` carries
/// the step's `part.cost`, summed. An `error` event carries the message a
/// failed call reports.
fn opencode_events(events: &[serde_json::Value], t: &mut Transcript) {
    let mut cost: Option<f64> = None;
    for v in events {
        match str_at(v, "/type") {
            Some("text") => {
                if let Some(text) = str_at(v, "/part/text") {
                    t.text = text.to_string();
                }
            }
            Some("tool_use") if matches!(str_at(v, "/part/tool"), Some("bash" | "shell")) => {
                t.shell_commands.push(
                    str_at(v, "/part/state/input/command")
                        .unwrap_or("")
                        .to_string(),
                );
            }
            Some("step_finish") => {
                if let Some(c) = v.pointer("/part/cost").and_then(|c| c.as_f64()) {
                    cost = Some(cost.unwrap_or(0.0) + c);
                }
            }
            Some("error") => {
                if let Some(message) = str_at(v, "/error/message") {
                    t.text = message.to_string();
                }
            }
            _ => {}
        }
    }
    t.cost_usd = cost;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn working(kind: Kind) -> HarnessRecord {
        let ok = || {
            Some(RoleRecord {
                works: true,
                failure: None,
            })
        };
        HarnessRecord {
            found: true,
            version: Some("1".into()),
            headless: Some(kind.headless().iter().map(|s| s.to_string()).collect()),
            prompt: Some(Prompt::Stdin),
            failure: None,
            generate: ok(),
            repair: ok(),
            judge: ok(),
        }
    }

    fn profiles() -> Profiles {
        let table: toml::Table = crate::config::DEFAULT_CONFIG.parse().unwrap();
        Profiles::from_layers(&[(&table, "config.toml".to_string())]).unwrap()
    }

    fn refusal(err: anyhow::Error) -> String {
        let e = err.downcast_ref::<exit::Exit>().unwrap();
        assert_eq!(e.code, exit::REFUSED);
        e.message.clone()
    }

    #[test]
    fn select_takes_the_first_working_harness_or_refuses_naming_probe() {
        let settings = Settings::default();
        let mut record = ProbeRecord::default();
        let msg = refusal(select(&settings, &record, &profiles()).unwrap_err());
        assert_eq!(msg, "error: no working harness is recorded → vitrify probe");

        // claude found but a role fails: not working
        let mut claude = working(Kind::Claude);
        claude.judge = Some(RoleRecord {
            works: false,
            failure: Some("exit status 1".into()),
        });
        record.set(Kind::Claude, claude);
        assert!(select(&settings, &record, &profiles()).is_err());

        record.set(Kind::Opencode, working(Kind::Opencode));
        assert_eq!(
            select(&settings, &record, &profiles()).unwrap().kind,
            Kind::Opencode
        );
        record.set(Kind::Codex, working(Kind::Codex));
        assert_eq!(
            select(&settings, &record, &profiles()).unwrap().kind,
            Kind::Codex
        );
        record.set(Kind::Claude, working(Kind::Claude));
        assert_eq!(
            select(&settings, &record, &profiles()).unwrap().kind,
            Kind::Claude
        );

        let mut preferring = Settings::default();
        preferring.harness.preferred = "opencode".into();
        assert_eq!(
            select(&preferring, &record, &profiles()).unwrap().kind,
            Kind::Opencode
        );
        record.opencode = Some(HarnessRecord::default());
        let msg = refusal(select(&preferring, &record, &profiles()).unwrap_err());
        assert!(
            msg.contains("opencode (harness.preferred) is not recorded as working"),
            "{msg}"
        );
        assert!(msg.ends_with("→ vitrify probe"), "{msg}");
    }

    #[test]
    fn a_session_command_puts_the_prompt_where_the_probe_found_it() {
        let mut record = ProbeRecord::default();
        record.set(Kind::Claude, working(Kind::Claude));
        let sel = select(&Settings::default(), &record, &profiles()).unwrap();
        let cmd = sel.command(Role::Repair, "the prompt", Path::new("/w/s0"));
        assert_eq!(cmd.program, "claude");
        assert_eq!(
            cmd.args,
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                "opus",
                "--effort",
                "high",
                "--permission-mode",
                "acceptEdits",
                "--allowedTools",
                "Read,Write,Edit,Glob,Grep,Bash"
            ]
        );
        assert_eq!(cmd.stdin.as_deref(), Some("the prompt"));
        assert_eq!(cmd.cwd, Path::new("/w/s0"));
        assert!(cmd.env.is_empty());

        let mut oc = working(Kind::Opencode);
        oc.prompt = Some(Prompt::Argument);
        record.set(Kind::Opencode, oc);
        let mut s = Settings::default();
        s.harness.preferred = "opencode".into();
        let sel = select(&s, &record, &profiles()).unwrap();
        let cmd = sel.command(Role::Generate, "the prompt", Path::new("/w"));
        assert_eq!(cmd.program, "opencode");
        assert_eq!(
            cmd.args,
            [
                "run",
                "--format",
                "json",
                "--model",
                "opencode/deepseek-v4.1-flash-free#low",
                "the prompt"
            ]
        );
        assert_eq!(cmd.stdin, None);
        assert_eq!(cmd.env[0].0, "OPENCODE_PERMISSION");
        assert!(cmd.env[0].1.contains("\"bash\":\"deny\""));
    }

    #[test]
    fn opencode_profiles_adapt_to_the_installed_major() {
        assert_eq!(major_version(concat!("opencode ", "v", "2.4.6")), Some(2));
        assert_eq!(major_version("opencode 1.19.5"), Some(1));
        assert_eq!(major_version("opencode"), None);
        let table: toml::Table = crate::config::DEFAULT_CONFIG.parse().unwrap();
        let profiles = Profiles::from_layers(&[(&table, "config.toml".to_string())]).unwrap();
        let mut current = profiles.get(Kind::Opencode);
        assert_eq!(
            current.role_args(Role::Generate),
            ["--model", "opencode/deepseek-v4.1-flash-free#low"]
        );
        // a 1.x CLI takes the variant as its own flag
        current.adapt_opencode(Some("opencode 1.19.5"));
        assert_eq!(
            current.role_args(Role::Generate),
            [
                "--model",
                "opencode/deepseek-v4.1-flash-free",
                "--variant",
                "low"
            ]
        );
        // and back
        current.adapt_opencode(Some("opencode 2.4.6"));
        assert_eq!(
            current.role_args(Role::Generate),
            ["--model", "opencode/deepseek-v4.1-flash-free#low"]
        );

        let legacy = HarnessProfile {
            model_flag: vec!["--model".into(), "{model}".into()],
            effort_flag: vec!["--variant".into(), "{effort}".into()],
            generate: RoleProfile {
                model: "opencode/kimi-k3".into(),
                effort: "high".into(),
                ..RoleProfile::default()
            },
            ..HarnessProfile::default()
        };
        let mut upgraded = legacy.clone();
        upgraded.adapt_opencode(Some("opencode 2.4.6"));
        assert_eq!(
            upgraded.role_args(Role::Generate),
            ["--model", "opencode/kimi-k3#high"]
        );
        // an unknown version or a custom spelling is left alone
        let mut unknown = legacy.clone();
        unknown.adapt_opencode(Some("opencode"));
        assert_eq!(unknown, legacy);
        let mut custom = legacy;
        custom.effort_flag = vec!["--reasoning".into(), "{effort}".into()];
        let before = custom.clone();
        custom.adapt_opencode(Some("opencode 2.4.6"));
        assert_eq!(custom, before);
    }

    #[test]
    fn the_record_round_trips_through_toml() {
        let mut record = ProbeRecord {
            git: Some("git version 2.50.1".into()),
            ..ProbeRecord::default()
        };
        record.set(Kind::Claude, working(Kind::Claude));
        record.set(
            Kind::Codex,
            HarnessRecord {
                found: false,
                ..HarnessRecord::default()
            },
        );
        let text = record.to_toml();
        assert!(
            text.contains("[probe]\ngit = \"git version 2.50.1\""),
            "{text}"
        );
        assert!(text.contains("[probe.claude]\nfound = true"), "{text}");
        assert!(text.contains("prompt = \"stdin\""), "{text}");
        assert!(
            text.contains("[probe.claude.generate]\nworks = true"),
            "{text}"
        );
        assert!(text.contains("[probe.codex]\nfound = false"), "{text}");
        let table: toml::Table = text.parse().unwrap();
        assert_eq!(ProbeRecord::from_toml(&table["probe"]), record);
        // a record that does not read as one is empty
        let bad: toml::Table = "[probe]\nclaude = 3\n".parse().unwrap();
        assert!(ProbeRecord::from_toml(&bad["probe"]).is_empty());
    }

    #[test]
    fn profiles_refuse_typos_and_flags_without_placeholders() {
        let parse = |text: &str| {
            let t: toml::Table = text.parse().unwrap();
            Profiles::from_layers(&[(&t, "c.toml".to_string())])
        };
        let msg = refusal(parse("[harness.claude.generate]\nmodle = \"x\"\n").unwrap_err());
        assert!(
            msg.contains("`harness.claude.generate.modle` is not a known key"),
            "{msg}"
        );
        let msg = refusal(parse("[harness.claude.worker]\nmodel = \"x\"\n").unwrap_err());
        assert!(
            msg.contains("`harness.claude.worker` is not a known key"),
            "{msg}"
        );
        let msg = refusal(parse("[harness.claude.judge]\nmodel = \"opus\"\n").unwrap_err());
        assert!(msg.contains("must contain {model}"), "{msg}");
        let msg = refusal(parse("[harness.codex.judge]\nenv = { A = 1 }\n").unwrap_err());
        assert!(
            msg.contains("`harness.codex.judge.env.A` must be a string"),
            "{msg}"
        );
        // an effort flag carrying {model} needs a model to fill it
        let msg = refusal(
            parse(
                "[harness.opencode]\nmodel_flag = [\"--model\", \"{model}\"]\neffort_flag = [\"--model\", \"{model}#{effort}\"]\n[harness.opencode.judge]\neffort = \"max\"\n",
            )
            .unwrap_err(),
        );
        assert!(
            msg.contains("`harness.opencode.judge.model` must be set"),
            "{msg}"
        );
    }

    #[test]
    fn claude_stream_gives_the_result_cost_and_bash_commands() {
        // as Claude Code's `-p --output-format stream-json --verbose` writes it
        let out = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"echo hi","description":"Print hi"}}]}}
{"type":"user","message":{"content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"hi","is_error":false}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_2","name":"Edit","input":{"file_path":"a"}}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"Done.\n{\"unit\":\"U-004\"}"}]}}
{"type":"rate_limit_event"}
{"type":"result","subtype":"success","is_error":false,"num_turns":2,"result":"Done.\n{\"unit\":\"U-004\"}","total_cost_usd":0.1026}
"#;
        let t = parse_stream(Kind::Claude, out);
        assert_eq!(t.text, "Done.\n{\"unit\":\"U-004\"}");
        assert_eq!(t.cost_usd, Some(0.1026));
        assert_eq!(t.shell_commands, ["echo hi"]);
        // cut off before the result: the last assistant text
        let cut: String = out.lines().take(5).collect::<Vec<_>>().join("\n") + "\n{\"type\":\"res";
        let t = parse_stream(Kind::Claude, &cut);
        assert_eq!(t.text, "Done.\n{\"unit\":\"U-004\"}");
        assert_eq!(t.cost_usd, None);
    }

    #[test]
    fn codex_stream_gives_the_last_message_and_commands() {
        let out = r#"{"type":"thread.started","thread_id":"t"}
{"type":"turn.started"}
{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"bash -lc ls","status":"in_progress"}}
{"type":"item.completed","item":{"id":"item_0","type":"command_execution","command":"bash -lc ls","exit_code":0,"status":"completed"}}
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"OK"}}
{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":1}}
"#;
        let t = parse_stream(Kind::Codex, out);
        assert_eq!(t.text, "OK");
        assert_eq!(t.cost_usd, None);
        assert_eq!(t.shell_commands, ["bash -lc ls"]);
        let msg_shape = r#"{"msg":{"type":"exec_command_begin","command":["bash","-lc","make"]}}
{"msg":{"type":"agent_message","message":"partial"}}
{"msg":{"type":"task_complete","last_agent_message":"final"}}
"#;
        let t = parse_stream(Kind::Codex, msg_shape);
        assert_eq!(t.text, "final");
        assert_eq!(t.shell_commands, ["bash -lc make"]);
    }

    #[test]
    fn opencode_stream_sums_step_costs() {
        let out = r#"{"type":"step_start","part":{"type":"step-start"}}
{"type":"tool_use","part":{"type":"tool","tool":"bash","state":{"status":"completed","input":{"command":"pytest -q"}}}}
{"type":"tool_use","part":{"type":"tool","tool":"shell","state":{"status":"completed","input":{"command":"make test"}}}}
{"type":"tool_use","part":{"type":"tool","tool":"edit","state":{"status":"completed","input":{}}}}
{"type":"step_finish","part":{"type":"step-finish","cost":0.25}}
{"type":"text","part":{"type":"text","text":"OK"}}
{"type":"step_finish","part":{"type":"step-finish","cost":0.5}}
"#;
        let t = parse_stream(Kind::Opencode, out);
        assert_eq!(t.text, "OK");
        assert_eq!(t.cost_usd, Some(0.75));
        assert_eq!(t.shell_commands, ["pytest -q", "make test"]);
    }

    #[test]
    fn opencode_errors_carry_their_message() {
        let out = r#"{"type":"error","error":{"type":"provider.no-route","message":"Model unavailable: opencode/kimi-k3.1-pro"}}
"#;
        let t = parse_stream(Kind::Opencode, out);
        assert_eq!(t.text, "Model unavailable: opencode/kimi-k3.1-pro");
    }

    #[test]
    fn plain_output_is_the_text() {
        let t = parse_stream(Kind::Claude, "OK\n");
        assert_eq!(t.text, "OK");
        assert!(t.shell_commands.is_empty());
    }
}
