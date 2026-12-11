//! The harness CLIs (Claude Code, Codex, OpenCode), their roles and the
//! probe record.
//!
//! - **Role profiles** are the `[harness.<name>]` tables of the settings
//!   files: the CLI's spellings of its model and effort flags, and per role
//!   (`generate`, `repair`) a model, an effort, a brief variant
//!   (`lean` or `strict`), the abstract tools the role has (`files`,
//!   `check`, `shell`, `agents`), more argv and variables. vitrify builds
//!   each harness's own permission flags from the tools ([`tool_flags`]), so
//!   it knows what a session may do and can tell it; `args` may not spell
//!   them.
//! - **The probe record** is the home file's `[probe]` tables: what
//!   `vitrify init` and `vitrify probe` found. Only recorded spellings are
//!   ever run.
//! - **For the run**: [`select`] takes the harness, [`Selected::command`]
//!   describes a session's process (the run spawns it), and [`parse_stream`]
//!   reads a harness's streamed output back into the final assistant text,
//!   the cost, the commands the session ran (checks through `vitrify check`
//!   and `vitrify note`, and any other) and the calls the harness refused.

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
            Kind::Opencode => &["opencode", "run", "--standalone", "--format", "json"],
        }
    }
}

/// What a session is for; each has its own profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// A unit's first session: writes its code and tests, and checks them.
    Generate,
    /// A repair session: reads a whole failure, fixes the code it may
    /// change, and checks its fix.
    Repair,
}

impl Role {
    pub const ALL: [Role; 2] = [Role::Generate, Role::Repair];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Generate => "generate",
            Role::Repair => "repair",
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

/// An abstract tool a role may have; [`tool_flags`] spells it for each
/// harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tool {
    /// Read, write, edit and search files.
    Files,
    /// A shell that runs only `vitrify check` and `vitrify note`.
    Check,
    /// A shell that runs any command.
    Shell,
    /// Subagents.
    Agents,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::Files, Tool::Check, Tool::Shell, Tool::Agents];

    pub fn as_str(self) -> &'static str {
        match self {
            Tool::Files => "files",
            Tool::Check => "check",
            Tool::Shell => "shell",
            Tool::Agents => "agents",
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.as_str() == name)
    }
}

/// The brief variant a role's sessions get: `lean` for frontier models,
/// which do best with the reasons and room to decide; `strict` for small
/// ones, which need more structure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Brief {
    #[default]
    Lean,
    Strict,
}

impl Brief {
    pub fn as_str(self) -> &'static str {
        match self {
            Brief::Lean => "lean",
            Brief::Strict => "strict",
        }
    }

    pub fn from_name(name: &str) -> Option<Brief> {
        [Brief::Lean, Brief::Strict]
            .into_iter()
            .find(|b| b.as_str() == name)
    }
}

/// The argv flags vitrify owns: a role's `tools` spell them, so a profile's
/// `args` may not.
const TOOL_FLAGS: [&str; 9] = [
    "--tools",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--permission-mode",
    "--dangerously-skip-permissions",
    "--strict-mcp-config",
    "--sandbox",
];

/// Whether an argument of a profile's `args` spells a tool flag.
fn is_tool_flag(arg: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(n, _)| n);
    TOOL_FLAGS.contains(&name) || arg.contains("features.shell_tool")
}

/// Claude Code's built-in file tools.
const CLAUDE_FILES: [&str; 5] = ["Read", "Write", "Edit", "Glob", "Grep"];
/// The commands the `check` tool allows, as shell prefixes.
pub const CHECK_PREFIXES: [&str; 2] = ["vitrify check", "vitrify note"];

/// The argv and variables a harness needs for a role with `tools`:
///
/// | Tool | Claude Code | Codex | OpenCode |
/// |---|---|---|---|
/// | `files` | `Read,Write,Edit,Glob,Grep` in `--tools` and `--allowedTools` | `--sandbox workspace-write` (else `read-only`) | `edit` `*` `allow` (else `deny`) |
/// | `check` | `Bash` in `--tools`; `Bash(vitrify check *)` and `Bash(vitrify note *)` in `--allowedTools` | refused at load | `shell` `*` `deny`, then `shell` `vitrify check *` and `vitrify note *` `allow` |
/// | `shell` | `Bash` in `--tools` and `--allowedTools` | `features.shell_tool=true` (else `false`) | `shell` `*` `allow` (else `deny`) |
/// | `agents` | `Agent` in `--tools` and `--allowedTools` | refused at load | `subagent` `*` `allow` (else `deny`) |
///
/// Every Claude Code role also runs with `--permission-mode dontAsk`, which
/// refuses whatever the allow list does not name, and without the user's
/// MCP servers (`--strict-mcp-config`, `ENABLE_CLAUDEAI_MCP_SERVERS=false`).
/// OpenCode reads its rules, `permissions` as (action, resource, effect),
/// from `OPENCODE_CONFIG_CONTENT`, with `--standalone`; it never fetches the
/// web, and runs with its automations off.
pub fn tool_flags(kind: Kind, tools: &[Tool]) -> (Vec<String>, Vec<(String, String)>) {
    let has = |t: Tool| tools.contains(&t);
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match kind {
        Kind::Claude => {
            let mut builtin: Vec<String> = Vec::new();
            let mut allowed: Vec<String> = Vec::new();
            if has(Tool::Files) {
                builtin.extend(strings(&CLAUDE_FILES));
                allowed.extend(strings(&CLAUDE_FILES));
            }
            if has(Tool::Shell) || has(Tool::Check) {
                builtin.push("Bash".into());
            }
            if has(Tool::Shell) {
                allowed.push("Bash".into());
            } else if has(Tool::Check) {
                allowed.extend(CHECK_PREFIXES.iter().map(|p| format!("Bash({p} *)")));
            }
            if has(Tool::Agents) {
                builtin.push("Agent".into());
                allowed.push("Agent".into());
            }
            let mut args = vec!["--tools".to_string(), builtin.join(",")];
            if !allowed.is_empty() {
                args.extend(["--allowedTools".to_string(), allowed.join(",")]);
            }
            args.extend(strings(&[
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
            ]));
            (
                args,
                vec![(
                    "ENABLE_CLAUDEAI_MCP_SERVERS".to_string(),
                    "false".to_string(),
                )],
            )
        }
        Kind::Codex => {
            let sandbox = if has(Tool::Files) {
                "workspace-write"
            } else {
                "read-only"
            };
            let shell = if has(Tool::Shell) { "true" } else { "false" };
            (
                vec![
                    "--sandbox".into(),
                    sandbox.into(),
                    "-c".into(),
                    format!("features.shell_tool={shell}"),
                ],
                Vec::new(),
            )
        }
        Kind::Opencode => {
            let effect = |yes: bool| if yes { "allow" } else { "deny" };
            // (action, resource, effect); OpenCode lets the last rule that
            // matches decide
            let mut rules: Vec<(&str, String, &str)> =
                vec![("edit", "*".to_string(), effect(has(Tool::Files)))];
            if has(Tool::Shell) {
                rules.push(("shell", "*".to_string(), "allow"));
            } else {
                // the catch-all comes first: after the prefixes it would
                // refuse them too, and hide the shell tool from the model
                rules.push(("shell", "*".to_string(), "deny"));
                if has(Tool::Check) {
                    // a pattern ending in ` *` also matches the bare command
                    rules.extend(
                        CHECK_PREFIXES
                            .iter()
                            .map(|p| ("shell", format!("{p} *"), "allow")),
                    );
                }
            }
            rules.push(("subagent", "*".to_string(), effect(has(Tool::Agents))));
            rules.push(("webfetch", "*".to_string(), "deny"));
            let rules: Vec<String> = rules
                .iter()
                .map(|(action, resource, effect)| {
                    format!(
                        "{{\"action\":\"{action}\",\"resource\":\"{resource}\",\"effect\":\"{effect}\"}}"
                    )
                })
                .collect();
            // `"automations": false`: a session is offered no tool that
            // schedules work to run after it
            let content = format!(
                "{{\"automations\":false,\"permissions\":[{}]}}",
                rules.join(",")
            );
            (
                Vec::new(),
                vec![("OPENCODE_CONFIG_CONTENT".to_string(), content)],
            )
        }
    }
}

/// `files, check` as a person reads a tool list; `(no tools)` when empty.
pub fn shown_tools(tools: &[Tool]) -> String {
    if tools.is_empty() {
        "(no tools)".to_string()
    } else {
        tools
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>()
            .join(", ")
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
    /// The brief variant its sessions get.
    pub brief: Brief,
    /// The tools it has, in the order written; empty is a role with no
    /// tools.
    pub tools: Vec<Tool>,
    /// More argv, after the model, effort and tool flags, as written.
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
}

impl HarnessProfile {
    pub fn role(&self, role: Role) -> &RoleProfile {
        match role {
            Role::Generate => &self.generate,
            Role::Repair => &self.repair,
        }
    }

    fn role_mut(&mut self, role: Role) -> &mut RoleProfile {
        match role {
            Role::Generate => &mut self.generate,
            Role::Repair => &mut self.repair,
        }
    }

    /// The tools a role runs with: its `tools`, less `check` unless
    /// `check` (the probe recorded the role's check tool as working).
    pub fn tools(&self, role: Role, check: bool) -> Vec<Tool> {
        self.role(role)
            .tools
            .iter()
            .copied()
            .filter(|t| *t != Tool::Check || check)
            .collect()
    }

    /// The argv a role adds after the recorded headless spelling: the
    /// model flag, the effort flag, the flags of `tools` on `kind`
    /// ([`tool_flags`]), then its `args`. An effort flag that contains
    /// `{model}` carries both (OpenCode's `--model provider/model#variant`),
    /// so it replaces the model flag when the role sets an effort.
    pub fn role_args(&self, kind: Kind, role: Role, tools: &[Tool]) -> Vec<String> {
        let mut out = self.model_args(role);
        out.extend(tool_flags(kind, tools).0);
        out.extend(self.role(role).args.iter().cloned());
        out
    }

    /// The variables a role's sessions get: its `env`, then those `tools`
    /// need on `kind`, which win.
    pub fn role_env(&self, kind: Kind, role: Role, tools: &[Tool]) -> Vec<(String, String)> {
        let mut env: BTreeMap<String, String> = self.role(role).env.clone();
        env.extend(tool_flags(kind, tools).1);
        env.into_iter().collect()
    }

    /// The model and effort flags of a role.
    pub fn model_args(&self, role: Role) -> Vec<String> {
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
        out
    }
}

/// The oldest OpenCode vitrify runs. 2.4.3 is the first whose `opencode
/// run` works in the directory it starts in: older ones take an inherited
/// `PWD`, so a session would work in the directory vitrify was started in
/// rather than its own worktree. 2.4.0 added the `automations` key.
pub const OPENCODE_MIN: (u64, u64, u64) = (2, 4, 3);

/// `major.minor.patch` from an `--version` line such as `opencode 2.4.6`:
/// its first word of that shape, less a leading `v` and any pre-release or
/// build suffix.
pub fn semver(version: &str) -> Option<(u64, u64, u64)> {
    version.split_whitespace().find_map(|word| {
        let core = word.trim_start_matches('v').split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let v = (
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        parts.next().is_none().then_some(v)
    })
}

/// Why vitrify will not run the OpenCode whose `--version` printed
/// `version`: older than [`OPENCODE_MIN`], or no version in it. `None` for
/// one it runs.
pub fn opencode_unsupported(version: Option<&str>) -> Option<String> {
    let (a, b, c) = OPENCODE_MIN;
    let text = version.unwrap_or("").trim();
    match semver(text) {
        Some(v) if v >= OPENCODE_MIN => None,
        Some(_) => Some(format!(
            "opencode {} is older than {a}.{b}.{c}, the oldest OpenCode vitrify runs",
            text.trim_start_matches("opencode ")
        )),
        None => Some(format!(
            "`opencode --version` printed `{text}`, which names no version; vitrify runs OpenCode {a}.{b}.{c} or later"
        )),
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
                "model_flag" | "effort_flag" => {
                    let flag = strings(hv, &path)?;
                    if kind == Kind::Opencode && flag.iter().any(|a| a == "--variant") {
                        return Err(exit::refuse(
                            format!(
                                "{label}: `{path}` spells `--variant`, a flag OpenCode does not have: it takes the variant in the model, as `provider/model#variant`"
                            ),
                            format!(
                                "set `{key}.effort_flag = [\"--model\", \"{{model}}#{{effort}}\"]` and `{key}.model_flag = [\"--model\", \"{{model}}\"]` in {label}"
                            ),
                        ));
                    }
                    if hk == "model_flag" {
                        hp.model_flag = flag;
                    } else {
                        hp.effort_flag = flag;
                    }
                }
                _ => {
                    let Some(role) = Role::ALL.into_iter().find(|r| r.as_str() == hk) else {
                        return Err(bad(
                            &path,
                            "is not a known key (model_flag, effort_flag, generate, repair)",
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
                            "brief" => {
                                let name = text()?;
                                rp.brief = Brief::from_name(&name)
                                    .ok_or_else(|| bad(&p, "must be \"lean\" or \"strict\""))?;
                            }
                            "tools" => {
                                rp.tools = Vec::new();
                                for name in strings(rv, &p)? {
                                    let tool = Tool::from_name(&name).ok_or_else(|| {
                                        bad(
                                            &p,
                                            &format!(
                                                "lists `{name}`, which is not a tool (files, check, shell, agents)"
                                            ),
                                        )
                                    })?;
                                    if !rp.tools.contains(&tool) {
                                        rp.tools.push(tool);
                                    }
                                }
                            }
                            "args" => {
                                rp.args = strings(rv, &p)?;
                                if let Some(flag) = rp.args.iter().find(|a| is_tool_flag(a)) {
                                    return Err(exit::refuse(
                                        format!(
                                            "{label}: `{p}` spells the tool flag `{flag}`, which vitrify builds from the role's `tools`"
                                        ),
                                        format!(
                                            "remove `{flag}` from `{p}`, and list the role's tools in `{path}.tools` (files, check, shell, agents)"
                                        ),
                                    ));
                                }
                            }
                            "env" => {
                                let t = rv
                                    .as_table()
                                    .ok_or_else(|| bad(&p, "must be a table of strings"))?;
                                for (ek, ev) in t {
                                    let ev = ev.as_str().ok_or_else(|| {
                                        bad(&format!("{p}.{ek}"), "must be a string")
                                    })?;
                                    if ek == "OPENCODE_PERMISSION" {
                                        return Err(exit::refuse(
                                            format!(
                                                "{label}: `{p}.{ek}` is never read by OpenCode, so its rules do not hold"
                                            ),
                                            format!(
                                                "remove it, and list the role's tools in `{path}.tools` (files, check, shell, agents): vitrify passes them where OpenCode reads them"
                                            ),
                                        ));
                                    }
                                    rp.env.insert(ek.clone(), ev.to_string());
                                }
                            }
                            _ => {
                                return Err(bad(
                                    &p,
                                    "is not a known key (model, effort, brief, tools, args, env)",
                                ));
                            }
                        }
                    }
                }
            }
        }
        for role in Role::ALL {
            let r = hp.role(role);
            for tool in [Tool::Check, Tool::Agents] {
                if kind == Kind::Codex && r.tools.contains(&tool) {
                    let why = match tool {
                        Tool::Check => {
                            "Codex's rules govern commands outside its sandbox, not inside it, so a shell confined to `vitrify check` cannot be enforced"
                        }
                        _ => "Codex has no subagents",
                    };
                    return Err(exit::refuse(
                        format!(
                            "{label}: `{key}.{}.tools` lists `{}`: {why}",
                            role.as_str(),
                            tool.as_str()
                        ),
                        format!(
                            "remove `{}` from `{key}.{}.tools`",
                            tool.as_str(),
                            role.as_str()
                        ),
                    ));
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
}

/// Whether one role ran with its flags, and why not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleRecord {
    pub works: bool,
    /// For a role whose tools include `check`: whether its check tool ran
    /// `vitrify check` and refused anything else. A run gives the check
    /// tool only to a role recorded with `check = true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<bool>,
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
        }
    }

    pub fn set_role(&mut self, role: Role, record: RoleRecord) {
        let slot = match role {
            Role::Generate => &mut self.generate,
            Role::Repair => &mut self.repair,
        };
        *slot = Some(record);
    }

    /// Working: found, its headless spelling recorded, and both roles,
    /// generate and repair, ran.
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
    /// The roles the probe recorded with a working check tool.
    pub check: Vec<Role>,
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
    if kind == Kind::Opencode
        && let Some(why) = opencode_unsupported(h.version.as_deref())
    {
        return Err(exit::refuse(why, "opencode upgrade, then vitrify probe"));
    }
    let profile = profiles.get(kind);
    let check = Role::ALL
        .into_iter()
        .filter(|r| h.role(*r).and_then(|rr| rr.check) == Some(true))
        .collect();
    Ok(Selected {
        kind,
        headless,
        prompt,
        profile,
        check,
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
    /// The tools a `role` session runs with: its profile's, less `check`
    /// when the probe did not record the role's check tool as working.
    pub fn tools(&self, role: Role) -> Vec<Tool> {
        self.profile.tools(role, self.check.contains(&role))
    }

    /// The brief variant a `role` session gets.
    pub fn brief(&self, role: Role) -> Brief {
        self.profile.role(role).brief
    }

    /// The process for one `role` session over `prompt`, run in `cwd`: the
    /// recorded headless spelling, the role's argv with its tools' flags,
    /// and the prompt on stdin or as the last argument, as the probe
    /// recorded.
    pub fn command(&self, role: Role, prompt: &str, cwd: &Path) -> SessionCommand {
        let tools = self.tools(role);
        let mut argv = self.headless.iter();
        let program = argv
            .next()
            .cloned()
            .unwrap_or_else(|| self.kind.name().to_string());
        let mut args: Vec<String> = argv.cloned().collect();
        args.extend(self.profile.role_args(self.kind, role, &tools));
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
            env: self.profile.role_env(self.kind, role, &tools),
            stdin,
            cwd: cwd.to_path_buf(),
        }
    }
}

/// The kind of error a failed harness call reports at its stream's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorKind {
    /// Not signed in, or credentials refused.
    Auth,
    /// The provider's rate limit.
    RateLimit,
    /// The provider is overloaded.
    Overloaded,
    Other,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Auth => "auth",
            ErrorKind::RateLimit => "rate-limit",
            ErrorKind::Overloaded => "overloaded",
            ErrorKind::Other => "other",
        }
    }

    /// A kind that passes by itself: the session is queued again after a
    /// back-off, and it counts as no attempt.
    pub fn is_transient(self) -> bool {
        matches!(self, ErrorKind::RateLimit | ErrorKind::Overloaded)
    }

    /// The kind an HTTP status names, when it names one.
    pub fn of_status(status: u64) -> Option<ErrorKind> {
        match status {
            401 | 403 => Some(ErrorKind::Auth),
            429 => Some(ErrorKind::RateLimit),
            502..=504 | 529 => Some(ErrorKind::Overloaded),
            _ => None,
        }
    }

    /// The kind an error message names; `None` when it names none of the
    /// three.
    pub fn of_text(text: &str) -> Option<ErrorKind> {
        let t = text.to_ascii_lowercase();
        let any = |words: &[&str]| words.iter().any(|w| t.contains(w));
        if any(&[
            "rate limit",
            "rate_limit",
            "rate-limit",
            "too many requests",
            " 429",
        ]) {
            Some(ErrorKind::RateLimit)
        } else if any(&[
            "overloaded",
            " 529",
            " 503",
            "capacity",
            "temporarily unavailable",
        ]) {
            Some(ErrorKind::Overloaded)
        } else if any(&[
            "not signed in",
            "unauthorized",
            "authentication",
            "invalid api key",
            "credentials",
            " 401",
            " 403",
            "log in",
            "login",
        ]) {
            Some(ErrorKind::Auth)
        } else {
            None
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
    /// The calls of `vitrify check` and `vitrify note` that ran.
    pub checks: Vec<String>,
    /// Every other shell command that ran.
    pub other: Vec<String>,
    /// The shell commands the harness refused to run.
    pub refused: Vec<String>,
    /// The MCP servers the session started with, by name, where the
    /// harness says (Claude Code's `init` event).
    pub mcp_servers: Vec<String>,
    /// The error the stream ended with, when it ended with one.
    pub error: Option<ErrorKind>,
}

impl Transcript {
    /// Every shell command that ran, checks first.
    pub fn commands(&self) -> Vec<String> {
        self.checks.iter().chain(&self.other).cloned().collect()
    }

    /// Records a shell command that ran, as a check or another command.
    fn ran(&mut self, command: String) {
        if is_check(&command) {
            self.checks.push(command);
        } else {
            self.other.push(command);
        }
    }
}

/// Whether a command is a call of `vitrify check` or `vitrify note`, also
/// when a harness wraps it in `bash -lc '…'`.
pub fn is_check(command: &str) -> bool {
    let mut c = command.trim();
    for wrapper in [
        "bash -lc ",
        "bash -c ",
        "sh -c ",
        "/bin/bash -lc ",
        "/bin/sh -c ",
    ] {
        if let Some(rest) = c.strip_prefix(wrapper) {
            c = rest
                .trim()
                .trim_matches(|ch| ch == '\'' || ch == '"')
                .trim();
        }
    }
    CHECK_PREFIXES
        .iter()
        .any(|p| c == *p || c.strip_prefix(p).is_some_and(|r| r.starts_with(' ')))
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

/// Claude Code `stream-json`: the `init` event lists the MCP servers;
/// `assistant` events carry text and `tool_use` blocks (`Bash` with
/// `input.command`); a `system` event of subtype `permission_denied` names
/// the `tool_use_id` of a call it refused, which then did not run; the
/// closing `result` event carries the final text and `total_cost_usd`.
fn claude_events(events: &[serde_json::Value], t: &mut Transcript) {
    let mut result = None;
    let refused: std::collections::BTreeSet<&str> = events
        .iter()
        .filter(|v| {
            str_at(v, "/type") == Some("system")
                && str_at(v, "/subtype") == Some("permission_denied")
        })
        .filter_map(|v| str_at(v, "/tool_use_id"))
        .collect();
    for v in events {
        match str_at(v, "/type") {
            Some("system") if str_at(v, "/subtype") == Some("init") => {
                let servers = v.get("mcp_servers").and_then(|m| m.as_array());
                t.mcp_servers = servers
                    .into_iter()
                    .flatten()
                    .map(|m| str_at(m, "/name").unwrap_or("?").to_string())
                    .collect();
            }
            Some("assistant") => {
                let blocks = v.pointer("/message/content").and_then(|c| c.as_array());
                let mut text = String::new();
                for b in blocks.into_iter().flatten() {
                    match str_at(b, "/type") {
                        Some("text") => text.push_str(str_at(b, "/text").unwrap_or("")),
                        Some("tool_use") if str_at(b, "/name") == Some("Bash") => {
                            let command = str_at(b, "/input/command").unwrap_or("").to_string();
                            if str_at(b, "/id").is_some_and(|id| refused.contains(id)) {
                                t.refused.push(command);
                            } else {
                                t.ran(command);
                            }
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
                let failed = v.get("is_error").and_then(|e| e.as_bool()) == Some(true)
                    || str_at(v, "/subtype").is_some_and(|s| s.starts_with("error"));
                if failed {
                    let errors: Vec<String> = match v.get("errors") {
                        Some(serde_json::Value::Array(a)) => a
                            .iter()
                            .map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string))
                            .collect(),
                        Some(other) => vec![other.to_string()],
                        None => Vec::new(),
                    };
                    let text = format!(
                        "{} {} {}",
                        str_at(v, "/subtype").unwrap_or(""),
                        errors.join(" "),
                        str_at(v, "/result").unwrap_or("")
                    );
                    t.error = v
                        .get("api_error_status")
                        .and_then(|s| s.as_u64())
                        .and_then(ErrorKind::of_status)
                        .or_else(|| ErrorKind::of_text(&text))
                        .or(Some(ErrorKind::Other));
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
            Some("error" | "turn.failed") => {
                let message = str_at(v, "/message")
                    .or_else(|| str_at(v, "/error/message"))
                    .unwrap_or("");
                t.error = Some(ErrorKind::of_text(message).unwrap_or(ErrorKind::Other));
            }
            Some("item.started" | "item.updated" | "item.completed") => {
                let id = str_at(v, "/item/id").unwrap_or("").to_string();
                match str_at(v, "/item/type") {
                    Some("agent_message") if str_at(v, "/type") == Some("item.completed") => {
                        t.text = str_at(v, "/item/text").unwrap_or("").to_string();
                    }
                    Some("command_execution") if seen.insert(id) => {
                        t.ran(str_at(v, "/item/command").unwrap_or("").to_string());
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
                    t.ran(cmd);
                }
                _ => {}
            },
        }
    }
}

/// OpenCode `run --format json`: `text` events carry `part.text`,
/// `tool_use` events whose `part.tool` is `shell` carry
/// `part.state.input.command` (a call whose `part.state.status`
/// is `error` with a permission refusal did not run), and each
/// `step_finish` carries the step's `part.cost`, summed. An `error` event
/// carries the message a failed call reports.
fn opencode_events(events: &[serde_json::Value], t: &mut Transcript) {
    let mut cost: Option<f64> = None;
    for v in events {
        match str_at(v, "/type") {
            Some("text") => {
                if let Some(text) = str_at(v, "/part/text") {
                    t.text = text.to_string();
                }
            }
            Some("tool_use") if str_at(v, "/part/tool") == Some("shell") => {
                let command = str_at(v, "/part/state/input/command")
                    .unwrap_or("")
                    .to_string();
                let error = str_at(v, "/part/state/error").unwrap_or("");
                let denied = str_at(v, "/part/state/status") == Some("error")
                    && (error.contains("denied") || error.contains("permission"));
                if denied {
                    t.refused.push(command);
                } else {
                    t.ran(command);
                }
            }
            Some("step_finish") => {
                if let Some(c) = v.pointer("/part/cost").and_then(|c| c.as_f64()) {
                    cost = Some(cost.unwrap_or(0.0) + c);
                }
            }
            Some("error") => {
                let message = str_at(v, "/error/message").unwrap_or("");
                if !message.is_empty() {
                    t.text = message.to_string();
                }
                let kind = format!("{} {message}", str_at(v, "/error/type").unwrap_or(""));
                t.error = Some(ErrorKind::of_text(&kind).unwrap_or(ErrorKind::Other));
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
                check: Some(true),
                failure: None,
            })
        };
        HarnessRecord {
            found: true,
            version: Some(if kind == Kind::Opencode { "2.4.6" } else { "1" }.into()),
            headless: Some(kind.headless().iter().map(|s| s.to_string()).collect()),
            prompt: Some(Prompt::Stdin),
            failure: None,
            generate: ok(),
            repair: ok(),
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
        claude.repair = Some(RoleRecord {
            works: false,
            check: None,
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
                "--tools",
                "Read,Write,Edit,Glob,Grep,Bash,Agent",
                "--allowedTools",
                "Read,Write,Edit,Glob,Grep,Bash(vitrify check *),Bash(vitrify note *),Agent",
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
            ]
        );
        assert_eq!(cmd.stdin.as_deref(), Some("the prompt"));
        assert_eq!(cmd.cwd, Path::new("/w/s0"));
        assert_eq!(
            cmd.env,
            [(
                "ENABLE_CLAUDEAI_MCP_SERVERS".to_string(),
                "false".to_string()
            )]
        );

        // a role whose check tool the probe did not record gets no shell
        let mut unchecked = working(Kind::Claude);
        unchecked.generate.as_mut().unwrap().check = Some(false);
        record.set(Kind::Claude, unchecked);
        let sel = select(&Settings::default(), &record, &profiles()).unwrap();
        assert_eq!(sel.tools(Role::Generate), [Tool::Files, Tool::Agents]);
        let cmd = sel.command(Role::Generate, "p", Path::new("/w"));
        assert!(
            cmd.args
                .windows(2)
                .any(|w| w == ["--tools", "Read,Write,Edit,Glob,Grep,Agent"]),
            "{:?}",
            cmd.args
        );
        assert!(
            !cmd.args.iter().any(|a| a.contains("Bash")),
            "{:?}",
            cmd.args
        );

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
                "--standalone",
                "--format",
                "json",
                "--model",
                "amazon-bedrock/global.amazon.ergo-1.0",
                "the prompt"
            ]
        );
        assert_eq!(cmd.stdin, None);
        assert_eq!(cmd.env[0].0, "OPENCODE_CONFIG_CONTENT");
        assert!(
            cmd.env[0]
                .1
                .contains(r#"{"action":"shell","resource":"vitrify check *","effect":"allow"}"#)
        );
        assert!(
            cmd.env[0]
                .1
                .contains(r#"{"action":"webfetch","resource":"*","effect":"deny"}"#)
        );
    }

    #[test]
    fn every_tool_is_spelled_for_every_harness() {
        let all = [Tool::Files, Tool::Shell, Tool::Agents];
        let (args, _) = tool_flags(Kind::Claude, &all);
        assert_eq!(
            args[..4],
            [
                "--tools",
                "Read,Write,Edit,Glob,Grep,Bash,Agent",
                "--allowedTools",
                "Read,Write,Edit,Glob,Grep,Bash,Agent"
            ]
        );
        // no tools: none at all, and nothing allowed
        let (args, env) = tool_flags(Kind::Claude, &[]);
        assert_eq!(
            args,
            [
                "--tools",
                "",
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config"
            ]
        );
        assert_eq!(env[0].0, "ENABLE_CLAUDEAI_MCP_SERVERS");
        let (args, env) = tool_flags(Kind::Codex, &[Tool::Files]);
        assert_eq!(
            args,
            [
                "--sandbox",
                "workspace-write",
                "-c",
                "features.shell_tool=false"
            ]
        );
        assert!(env.is_empty());
        let (args, _) = tool_flags(Kind::Codex, &[]);
        assert_eq!(args[..2], ["--sandbox", "read-only"]);
        let (args, env) = tool_flags(Kind::Opencode, &all);
        assert!(args.is_empty());
        assert_eq!(
            env[0].1,
            r#"{"automations":false,"permissions":[{"action":"edit","resource":"*","effect":"allow"},{"action":"shell","resource":"*","effect":"allow"},{"action":"subagent","resource":"*","effect":"allow"},{"action":"webfetch","resource":"*","effect":"deny"}]}"#
        );
        let (_, env) = tool_flags(Kind::Opencode, &[]);
        assert_eq!(
            env[0].1,
            r#"{"automations":false,"permissions":[{"action":"edit","resource":"*","effect":"deny"},{"action":"shell","resource":"*","effect":"deny"},{"action":"subagent","resource":"*","effect":"deny"},{"action":"webfetch","resource":"*","effect":"deny"}]}"#
        );
    }

    #[test]
    fn opencode_older_than_the_floor_is_refused() {
        assert_eq!(semver(concat!("opencode ", "v", "2.4.6")), Some((2, 4, 6)));
        assert_eq!(semver("2.5.0-beta.1"), Some((2, 5, 0)));
        assert_eq!(semver("opencode 2.4"), None);
        assert_eq!(semver("opencode"), None);
        assert_eq!(opencode_unsupported(Some("opencode 2.4.3")), None);
        assert_eq!(opencode_unsupported(Some("2.5.1")), None);
        assert_eq!(
            opencode_unsupported(Some("opencode 2.4.2")).as_deref(),
            Some("opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs")
        );
        assert_eq!(
            opencode_unsupported(Some("opencode 1.19.5")).as_deref(),
            Some("opencode 1.19.5 is older than 2.4.3, the oldest OpenCode vitrify runs")
        );
        assert_eq!(
            opencode_unsupported(None).as_deref(),
            Some(
                "`opencode --version` printed ``, which names no version; vitrify runs OpenCode 2.4.3 or later"
            )
        );

        // a run refuses a record of an older OpenCode, however it is chosen
        let mut record = ProbeRecord::default();
        let mut old = working(Kind::Opencode);
        old.version = Some("opencode 2.4.2".into());
        record.set(Kind::Opencode, old);
        let msg = refusal(select(&Settings::default(), &record, &profiles()).unwrap_err());
        assert_eq!(
            msg,
            "error: opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs → opencode upgrade, then vitrify probe"
        );
        let mut preferring = Settings::default();
        preferring.harness.preferred = "opencode".into();
        assert!(select(&preferring, &record, &profiles()).is_err());
        // another harness recorded first is unaffected
        record.set(Kind::Claude, working(Kind::Claude));
        assert_eq!(
            select(&Settings::default(), &record, &profiles())
                .unwrap()
                .kind,
            Kind::Claude
        );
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
        let msg = refusal(parse("[harness.claude.repair]\nmodel = \"opus\"\n").unwrap_err());
        assert!(msg.contains("must contain {model}"), "{msg}");
        let msg = refusal(
            parse("[harness.opencode]\neffort_flag = [\"--variant\", \"{effort}\"]\n").unwrap_err(),
        );
        assert!(
            msg.contains(
                "`harness.opencode.effort_flag` spells `--variant`, a flag OpenCode does not have"
            ),
            "{msg}"
        );
        assert!(
            msg.ends_with(
                "→ set `harness.opencode.effort_flag = [\"--model\", \"{model}#{effort}\"]` and `harness.opencode.model_flag = [\"--model\", \"{model}\"]` in c.toml"
            ),
            "{msg}"
        );
        let msg = refusal(parse("[harness.codex.repair]\nenv = { A = 1 }\n").unwrap_err());
        assert!(
            msg.contains("`harness.codex.repair.env.A` must be a string"),
            "{msg}"
        );
        // the judge is retired: its table is an unknown key
        let msg = refusal(parse("[harness.claude.judge]\nmodel = \"best\"\n").unwrap_err());
        assert!(
            msg.contains("`harness.claude.judge` is not a known key"),
            "{msg}"
        );
        // an effort flag carrying {model} needs a model to fill it
        let msg = refusal(
            parse(
                "[harness.opencode]\nmodel_flag = [\"--model\", \"{model}\"]\neffort_flag = [\"--model\", \"{model}#{effort}\"]\n[harness.opencode.repair]\neffort = \"max\"\n",
            )
            .unwrap_err(),
        );
        assert!(
            msg.contains("`harness.opencode.repair.model` must be set"),
            "{msg}"
        );
        // tool flags belong to `tools`
        let msg = refusal(
            parse("[harness.claude.generate]\nargs = [\"--permission-mode\", \"acceptEdits\"]\n")
                .unwrap_err(),
        );
        assert!(
            msg.contains("spells the tool flag `--permission-mode`"),
            "{msg}"
        );
        assert!(msg.contains("harness.claude.generate.tools"), "{msg}");
        let msg = refusal(
            parse("[harness.codex.repair]\nargs = [\"-c\", \"features.shell_tool=false\"]\n")
                .unwrap_err(),
        );
        assert!(msg.contains("features.shell_tool"), "{msg}");
        let msg = refusal(
            parse("[harness.codex.generate]\ntools = [\"files\", \"check\"]\n").unwrap_err(),
        );
        assert!(msg.contains("lists `check`"), "{msg}");
        assert!(msg.contains("cannot be enforced"), "{msg}");
        let msg = refusal(parse("[harness.codex.generate]\ntools = [\"agents\"]\n").unwrap_err());
        assert!(msg.contains("Codex has no subagents"), "{msg}");
        let msg = refusal(
            parse("[harness.claude.generate]\ntools = [\"files\", \"web\"]\n").unwrap_err(),
        );
        assert!(msg.contains("lists `web`, which is not a tool"), "{msg}");
        let msg = refusal(parse("[harness.claude.generate]\nbrief = \"loose\"\n").unwrap_err());
        assert!(msg.contains("must be \"lean\" or \"strict\""), "{msg}");
        let msg = refusal(
            parse("[harness.opencode.generate]\nenv = { OPENCODE_PERMISSION = \"{}\" }\n")
                .unwrap_err(),
        );
        assert!(msg.contains("is never read by OpenCode"), "{msg}");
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
        assert_eq!(t.other, ["echo hi"]);
        assert!(t.checks.is_empty() && t.refused.is_empty());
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
        assert_eq!(t.other, ["bash -lc ls"]);
        let msg_shape = r#"{"msg":{"type":"exec_command_begin","command":["bash","-lc","make"]}}
{"msg":{"type":"agent_message","message":"partial"}}
{"msg":{"type":"task_complete","last_agent_message":"final"}}
"#;
        let t = parse_stream(Kind::Codex, msg_shape);
        assert_eq!(t.text, "final");
        assert_eq!(t.other, ["bash -lc make"]);
    }

    #[test]
    fn opencode_stream_sums_step_costs() {
        let out = r#"{"type":"step_start","part":{"type":"step-start"}}
{"type":"tool_use","part":{"type":"tool","tool":"shell","state":{"status":"completed","input":{"command":"pytest -q"}}}}
{"type":"tool_use","part":{"type":"tool","tool":"shell","state":{"status":"completed","input":{"command":"make test"}}}}
{"type":"tool_use","part":{"type":"tool","tool":"edit","state":{"status":"completed","input":{}}}}
{"type":"step_finish","part":{"type":"step-finish","cost":0.25}}
{"type":"text","part":{"type":"text","text":"OK"}}
{"type":"step_finish","part":{"type":"step-finish","cost":0.5}}
"#;
        let t = parse_stream(Kind::Opencode, out);
        assert_eq!(t.text, "OK");
        assert_eq!(t.cost_usd, Some(0.75));
        assert_eq!(t.other, ["pytest -q", "make test"]);
    }

    #[test]
    fn opencode_errors_carry_their_message() {
        let out = r#"{"type":"error","error":{"type":"provider.no-route","message":"Model unavailable: opencode/kimi-k3.1-pro"}}
"#;
        let t = parse_stream(Kind::Opencode, out);
        assert_eq!(t.text, "Model unavailable: opencode/kimi-k3.1-pro");
    }

    #[test]
    fn a_failed_call_names_its_error_kind() {
        let claude = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"api_error_status":429,"errors":["Rate limited"],"result":""}"#;
        assert_eq!(
            parse_stream(Kind::Claude, claude).error,
            Some(ErrorKind::RateLimit)
        );
        let claude = r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: 529 Overloaded"}"#;
        assert_eq!(
            parse_stream(Kind::Claude, claude).error,
            Some(ErrorKind::Overloaded)
        );
        let claude = r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#;
        assert_eq!(parse_stream(Kind::Claude, claude).error, None);
        let oc = r#"{"type":"error","error":{"type":"provider.auth","message":"Invalid API key"}}"#;
        assert_eq!(
            parse_stream(Kind::Opencode, oc).error,
            Some(ErrorKind::Auth)
        );
        let codex = r#"{"type":"turn.failed","error":{"message":"stream error: overloaded"}}"#;
        assert_eq!(
            parse_stream(Kind::Codex, codex).error,
            Some(ErrorKind::Overloaded)
        );
        assert!(ErrorKind::RateLimit.is_transient());
        assert!(!ErrorKind::Auth.is_transient());
        assert_eq!(
            ErrorKind::of_text("claude: not signed in → run `claude login`"),
            Some(ErrorKind::Auth)
        );
    }

    #[test]
    fn plain_output_is_the_text() {
        let t = parse_stream(Kind::Claude, "OK\n");
        assert_eq!(t.text, "OK");
        assert!(t.commands().is_empty());
    }

    #[test]
    fn refused_calls_are_read_from_the_stream_and_checks_counted_apart() {
        // as Claude Code writes them under --permission-mode dontAsk: the
        // run still exits 0
        let out = r#"{"type":"system","subtype":"init","mcp_servers":[{"name":"mcp-local-rag","status":"connected"}]}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"vitrify check"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_2","name":"Bash","input":{"command":"pytest -q"}}]}}
{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"toolu_2","decision_reason_type":"mode","message":"Permission to use Bash has been denied"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_3","name":"Bash","input":{"command":"vitrify note \"tokens are a list\""}}]}}
{"type":"result","subtype":"success","result":"done","total_cost_usd":0.1}
"#;
        let t = parse_stream(Kind::Claude, out);
        assert_eq!(
            t.checks,
            ["vitrify check", "vitrify note \"tokens are a list\""]
        );
        assert!(t.other.is_empty());
        assert_eq!(t.refused, ["pytest -q"]);
        assert_eq!(t.mcp_servers, ["mcp-local-rag"]);

        let oc = r#"{"type":"tool_use","part":{"tool":"shell","state":{"status":"completed","input":{"command":"vitrify check test"}}}}
{"type":"tool_use","part":{"tool":"shell","state":{"status":"error","input":{"command":"touch x"},"error":"permission denied: touch x"}}}
"#;
        let t = parse_stream(Kind::Opencode, oc);
        assert_eq!(t.checks, ["vitrify check test"]);
        assert_eq!(t.refused, ["touch x"]);
        assert!(is_check("bash -lc 'vitrify check -- pytest -q tests/a.py'"));
        assert!(!is_check("vitrify checkout"));
        assert!(!is_check("echo vitrify check"));
    }
}
