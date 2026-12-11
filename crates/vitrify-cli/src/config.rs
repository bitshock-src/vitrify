//! Settings: `~/.vitrify/config.toml`, a repository's `.vitrify/config.toml`
//! and `VITRIFY_<SECTION>_<KEY>` variables.
//!
//! `vitrify init` writes the home file with every setting at its default
//! ([`DEFAULT_CONFIG`]), and from then on the file is the user's: only
//! `vitrify probe` changes it, and only its `[probe]` tables. A repository's
//! file overrides it key by key, role profiles included, and may not carry
//! `[probe]` tables, which describe the machine. Variables override both.
//! Every command reads both files before anything else, so a file that does
//! not parse stops every command alike, naming the file and the fix.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::exit;
use crate::harness::{Kind, ProbeRecord, Profiles};
use crate::home;

/// The format of both settings files. The home file starts with
/// `schema = 3`; any other value is refused.
pub const SCHEMA: i64 = 3;

/// The settings in force, typed. Other commands read them through
/// [`current`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    /// The branch the run publishes to; empty is the primary checkout's branch.
    pub mainline: String,
    pub authoring: AuthoringSettings,
    pub run: RunSettings,
    pub lint: LintSettings,
    pub harness: HarnessSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthoringSettings {
    /// Who sets a TDD `Approved`: `human` or `agent`.
    pub approval: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunSettings {
    /// Sessions at once.
    pub workers: usize,
    /// Test commands at once. The setting's 0 is resolved here to one per
    /// core, so this is never 0.
    pub jobs: usize,
    /// Test passes per SDD per run after its first.
    pub repair_cycles: u32,
    /// A session whose output stays silent this long is stopped.
    pub stall_seconds: u64,
    /// A check a session runs is refused when its last run took longer, and
    /// cut off when it runs longer.
    pub check_seconds: u64,
    /// Where the session pool and test checkouts live; empty is
    /// `<home>/worktrees/<repo>-<hash>`.
    pub worktree_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LintSettings {
    /// The reading-set budget.
    pub readset_budget_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HarnessSettings {
    /// The harness `run` uses; empty is the first of claude, codex and
    /// opencode the probe recorded as working.
    pub preferred: String,
}

impl Default for Settings {
    fn default() -> Settings {
        let values: Vec<Value> = KEYS.iter().map(|k| k.default.value()).collect();
        Settings::from_values(&values)
    }
}

/// Everything both settings files say, read once per process.
#[derive(Debug, Clone)]
pub struct Config {
    /// The vitrify home the settings were read from.
    pub home: PathBuf,
    /// The repository whose `.vitrify/config.toml` applies, when the
    /// command runs inside one.
    pub repo_root: Option<PathBuf>,
    pub settings: Settings,
    /// The role profiles: the home file's, overridden key by key by the
    /// repository's.
    pub profiles: Profiles,
    /// The home file's `[probe]` tables; empty when there are none, or when
    /// they do not read as a record (`vitrify probe` rewrites them).
    pub probe: ProbeRecord,
}

/// The settings files of this process: the home of [`home::dir`] and the
/// repository around the working directory, with the process environment.
/// Read on the first call; later calls return the same.
pub fn current() -> anyhow::Result<&'static Config> {
    static CURRENT: OnceLock<Config> = OnceLock::new();
    if let Some(config) = CURRENT.get() {
        return Ok(config);
    }
    let home = home::dir()?;
    let repo = std::env::current_dir()
        .ok()
        .and_then(|dir| repo_root_from(&dir));
    let env: Vec<(String, String)> = std::env::vars().collect();
    let config = load(&home, repo.as_deref(), &env)?;
    Ok(CURRENT.get_or_init(|| config))
}

/// The repository around `dir`: the nearest directory, `dir` included,
/// that has a `.git` entry (a directory, or a file in a linked worktree).
pub fn repo_root_from(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Which settings file a table came from: the rules differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Home,
    Repository,
}

/// Reads both files and the environment. An absent home file reads as the
/// defaults (the set-up check is [`home::require_set_up`]); an absent
/// repository file adds nothing.
pub fn load(
    home: &Path,
    repo_root: Option<&Path>,
    env: &[(String, String)],
) -> anyhow::Result<Config> {
    let home_path = home::config_path(home);
    let home_table = read_file(&home_path, Layer::Home)?;
    let repo_file = repo_root.map(|r| r.join(".vitrify").join("config.toml"));
    let repo_table = match &repo_file {
        Some(path) => read_file(path, Layer::Repository)?,
        None => None,
    };

    let mut layers: Vec<(&toml::Table, String)> = Vec::new();
    if let Some(t) = &home_table {
        layers.push((t, home_path.display().to_string()));
    }
    if let (Some(t), Some(path)) = (&repo_table, &repo_file) {
        layers.push((t, path.display().to_string()));
    }

    let mut values = Vec::with_capacity(KEYS.len());
    for key in &KEYS {
        let mut value = key.default.value();
        for (table, label) in &layers {
            if let Some(v) = lookup(table, key.name) {
                value = key.read_toml(v).ok_or_else(|| {
                    exit::refuse(
                        format!("{label}: `{}` {}", key.name, key.expects()),
                        format!("correct `{}` in {label}", key.name),
                    )
                })?;
            }
        }
        let var = key.var();
        if let Some((_, raw)) = env.iter().find(|(k, _)| *k == var) {
            value = key.read_env(raw).ok_or_else(|| {
                exit::refuse(
                    format!("{var}={raw}: `{}` {}", key.name, key.expects()),
                    format!("set {var} to one, or unset it"),
                )
            })?;
        }
        values.push(value);
    }

    let profiles = Profiles::from_layers(&layers)?;
    let probe = home_table
        .as_ref()
        .and_then(|t| t.get("probe"))
        .map(ProbeRecord::from_toml)
        .unwrap_or_default();
    Ok(Config {
        home: home.to_path_buf(),
        repo_root: repo_root.map(Path::to_path_buf),
        settings: Settings::from_values(&values),
        profiles,
        probe,
    })
}

/// One settings file, parsed and checked: its schema, its keys and, for a
/// repository's file, the absence of `[probe]` tables. `None` when the file
/// does not exist.
pub fn read_file(path: &Path, layer: Layer) -> anyhow::Result<Option<toml::Table>> {
    if !path.exists() {
        return Ok(None);
    }
    let text = fs_err::read_to_string(path)?;
    let table = parse(&text, path, layer)?;
    check(&table, path, layer)?;
    Ok(Some(table))
}

/// Parses a settings file's text, refusing as [`read_file`] does when it
/// does not parse.
pub fn parse(text: &str, path: &Path, layer: Layer) -> anyhow::Result<toml::Table> {
    text.parse::<toml::Table>().map_err(|e| {
        let (line, col) = e.span().map(|s| line_col(text, s.start)).unwrap_or((1, 1));
        let fix = match layer {
            Layer::Home => format!(
                "fix line {line} of {}, or move the file aside and run vitrify init",
                path.display()
            ),
            Layer::Repository => format!("fix line {line} of {}", path.display()),
        };
        exit::refuse(
            format!(
                "{} does not parse: line {line}, column {col}: {}",
                path.display(),
                e.message().trim()
            ),
            fix,
        )
    })
}

fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

fn check(table: &toml::Table, path: &Path, layer: Layer) -> anyhow::Result<()> {
    let label = path.display();
    match (table.get("schema"), layer) {
        (Some(v), _) if v.as_integer() == Some(SCHEMA) => {}
        (None, Layer::Repository) => {}
        (found, Layer::Home) => {
            let found = found.map_or("no schema".to_string(), |v| format!("schema = {v}"));
            return Err(exit::refuse(
                format!("{label} has {found}; this vitrify reads schema = {SCHEMA}"),
                format!("move {label} aside, then run vitrify init"),
            ));
        }
        (Some(v), Layer::Repository) => {
            return Err(exit::refuse(
                format!("{label} has schema = {v}; this vitrify reads schema = {SCHEMA}"),
                format!("set schema = {SCHEMA} in {label}, or remove the key"),
            ));
        }
    }
    let unknown = |key: &str, known: &str| {
        exit::refuse(
            format!("{label}: `{key}` is not a setting"),
            format!("remove it, or correct its name: {known}"),
        )
    };
    let not_table = |key: &str| {
        exit::refuse(
            format!("{label}: `{key}` must be a table"),
            format!("write it as [{key}]"),
        )
    };
    for (key, value) in table {
        match key.as_str() {
            "schema" | "mainline" => {}
            "probe" if layer == Layer::Home => {}
            "probe" => {
                return Err(exit::refuse(
                    format!(
                        "{label} has [probe] tables, which describe a machine, not a repository"
                    ),
                    format!(
                        "remove them from {label}; vitrify probe keeps them in the home's config.toml"
                    ),
                ));
            }
            "run" | "lint" | "authoring" => {
                let section = value.as_table().ok_or_else(|| not_table(key))?;
                let known: Vec<&str> = KEYS
                    .iter()
                    .filter_map(|k| k.name.strip_prefix(key.as_str())?.strip_prefix('.'))
                    .collect();
                if let Some(bad) = section.keys().find(|k| !known.contains(&k.as_str())) {
                    return Err(unknown(&format!("{key}.{bad}"), &known.join(", ")));
                }
            }
            "harness" => {
                let section = value.as_table().ok_or_else(|| not_table(key))?;
                for name in section.keys() {
                    if name != "preferred" && Kind::from_name(name).is_none() {
                        return Err(unknown(
                            &format!("harness.{name}"),
                            "preferred, or a table [harness.claude], [harness.codex] or [harness.opencode]",
                        ));
                    }
                }
            }
            _ => {
                return Err(unknown(
                    key,
                    "schema, mainline, [run], [lint], [authoring], [harness]",
                ));
            }
        }
    }
    Ok(())
}

fn lookup<'a>(table: &'a toml::Table, dotted: &str) -> Option<&'a toml::Value> {
    match dotted.split_once('.') {
        Some((section, key)) => table.get(section)?.as_table()?.get(key),
        None => table.get(dotted),
    }
}

/// A setting's value before it is typed.
#[derive(Debug, Clone)]
enum Value {
    Str(String),
    Int(i64),
}

#[derive(Debug, Clone, Copy)]
enum Default_ {
    Str(&'static str),
    /// A default, and the smallest value allowed.
    Count(i64, i64),
    /// A string from a closed set.
    OneOf(&'static str, &'static [&'static str]),
}

impl Default_ {
    fn value(self) -> Value {
        match self {
            Default_::Str(s) | Default_::OneOf(s, _) => Value::Str(s.to_string()),
            Default_::Count(n, _) => Value::Int(n),
        }
    }
}

struct Key {
    name: &'static str,
    default: Default_,
}

impl Key {
    /// `VITRIFY_<SECTION>_<KEY>`; `VITRIFY_MAINLINE` for the top-level key.
    fn var(&self) -> String {
        format!(
            "VITRIFY_{}",
            self.name.replace('.', "_").to_ascii_uppercase()
        )
    }

    fn expects(&self) -> String {
        match self.default {
            Default_::Str(_) => "must be a string".to_string(),
            Default_::Count(_, min) => format!("must be an integer of at least {min}"),
            Default_::OneOf(_, set) => format!("must be one of {}", quoted(set)),
        }
    }

    fn read_toml(&self, v: &toml::Value) -> Option<Value> {
        match self.default {
            Default_::Count(_, min) => v.as_integer().filter(|n| *n >= min).map(Value::Int),
            Default_::Str(_) => v.as_str().map(|s| Value::Str(s.to_string())),
            Default_::OneOf(_, set) => v
                .as_str()
                .filter(|s| set.contains(s))
                .map(|s| Value::Str(s.to_string())),
        }
    }

    fn read_env(&self, raw: &str) -> Option<Value> {
        match self.default {
            Default_::Count(_, min) => raw
                .trim()
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= min)
                .map(Value::Int),
            Default_::Str(_) => Some(Value::Str(raw.to_string())),
            Default_::OneOf(_, set) => set
                .contains(&raw.trim())
                .then(|| Value::Str(raw.trim().to_string())),
        }
    }
}

fn quoted(set: &[&str]) -> String {
    set.iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The settings, by name.
const KEYS: [Key; 10] = [
    Key {
        name: "mainline",
        default: Default_::Str(""),
    },
    Key {
        name: "run.workers",
        default: Default_::Count(20, 1),
    },
    Key {
        name: "run.jobs",
        default: Default_::Count(0, 0),
    },
    Key {
        name: "run.repair_cycles",
        default: Default_::Count(5, 0),
    },
    Key {
        name: "run.stall_seconds",
        default: Default_::Count(300, 1),
    },
    Key {
        name: "run.check_seconds",
        default: Default_::Count(90, 1),
    },
    Key {
        name: "run.worktree_dir",
        default: Default_::Str(""),
    },
    Key {
        name: "lint.readset_budget_bytes",
        default: Default_::Count(65536, 1),
    },
    Key {
        name: "harness.preferred",
        default: Default_::OneOf("", &["", "claude", "codex", "opencode"]),
    },
    Key {
        name: "authoring.approval",
        default: Default_::OneOf("human", &["human", "agent"]),
    },
];

impl Settings {
    /// The typed settings of `values`, which hold one value per [`KEYS`]
    /// entry, in its order.
    fn from_values(values: &[Value]) -> Settings {
        let at = |name: &str| -> &Value {
            let i = KEYS
                .iter()
                .position(|k| k.name == name)
                .expect("every setting read is in KEYS");
            &values[i]
        };
        let s = |name: &str| match at(name) {
            Value::Str(s) => s.clone(),
            Value::Int(n) => n.to_string(),
        };
        let n = |name: &str| match at(name) {
            Value::Int(n) => *n as u64,
            Value::Str(_) => 0,
        };
        let jobs = match n("run.jobs") {
            0 => std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
            n => n as usize,
        };
        Settings {
            mainline: s("mainline"),
            authoring: AuthoringSettings {
                approval: s("authoring.approval"),
            },
            run: RunSettings {
                workers: n("run.workers") as usize,
                jobs,
                repair_cycles: n("run.repair_cycles") as u32,
                stall_seconds: n("run.stall_seconds"),
                check_seconds: n("run.check_seconds"),
                worktree_dir: s("run.worktree_dir"),
            },
            lint: LintSettings {
                readset_budget_bytes: n("lint.readset_budget_bytes"),
            },
            harness: HarnessSettings {
                preferred: s("harness.preferred"),
            },
        }
    }
}

/// What `vitrify init` writes to `~/.vitrify/config.toml`, before the probe
/// record it appends: every setting at its default and the shipped role
/// profiles.
pub const DEFAULT_CONFIG: &str = r#"schema = 3                     # this file's format; any other value is refused

# vitrify's settings on this machine. `vitrify init` wrote every setting at
# its default, and the file is yours from now on: only `vitrify probe`
# changes it, and only its [probe] tables, after asking.
#
# A repository's .vitrify/config.toml overrides any of it key by key, role
# profiles included, and may not carry [probe] tables. VITRIFY_<SECTION>_<KEY>
# variables override both: VITRIFY_RUN_WORKERS, VITRIFY_MAINLINE.

mainline = ""                  # the branch a run publishes to; "" = the primary checkout's

[authoring]
approval = "human"             # who sets a TDD Approved: "human" or "agent";
                               #   "agent" signs off after the readiness checklist passes

[run]
workers = 20                   # sessions at once
jobs = 0                       # test commands at once; 0 = one per core
repair_cycles = 5              # repair sessions per SDD per run, each followed by a test
                               #   pass; after the last, the SDD is handed off
stall_seconds = 300            # a session whose output stays silent this long is stopped
check_seconds = 90             # a session's check is refused when it last took longer,
                               #   and cut off when it runs longer
worktree_dir = ""              # where the session pool and test checkouts live;
                               #   "" = ~/.vitrify/worktrees/<repo>-<hash>

[lint]
readset_budget_bytes = 65536   # the reading-set budget

[harness]
preferred = ""                 # the harness a run uses; "" = the first of claude,
                               #   codex and opencode the probe recorded as working

# Role profiles. Each harness has `model_flag` and `effort_flag`, its CLI's
# spellings with {model} and {effort} filled in, and one table per role:
#
#   generate  a unit's first session: writes the unit's code and tests, and
#             checks them with `vitrify check` before it reports
#   repair    a repair session: reads a whole failure, fixes the code it may
#             change, and checks its fix
#
# A role has `model`, `effort`, `brief`, `tools`, `args` (more argv, as
# written) and `env` (variables set for its sessions). An empty model or
# effort leaves out its flag, so the harness's own default applies.
#
# `brief` is the brief variant its sessions get: "lean" for frontier models,
# which do best with reasons and room to decide, or "strict" for small ones,
# which need more structure. Whoever changes a role's model sets its brief
# too. vitrify never reads a model's name to choose anything.
#
# `tools` lists what the role may do, and vitrify spells it in each CLI's
# own permission flags, so `args` may not:
#
#   files   read, write, edit and search files
#   check   a shell that runs only `vitrify check` and `vitrify note`
#   shell   a shell that runs any command
#   agents  subagents, where the harness has them
#
# Claude Code sessions run with --permission-mode dontAsk, which refuses
# whatever the tools do not allow, and without your MCP servers. Codex
# cannot confine a shell to `vitrify check`, so its roles take `files` and
# `shell` only. OpenCode gets its permissions in OPENCODE_CONFIG_CONTENT,
# with --standalone. A role gets `check` in a run only where the probe
# recorded it working.
#
# The argv goes after the headless spelling the probe recorded. `vitrify
# init` and `vitrify probe` run each role once with its flags, so a flag the
# CLI rejects or a model the account cannot reach fails there, not in a
# run. Sessions run in pooled worktrees outside the repository, and only the
# paths a session may change ever land.

# Claude Code. --model takes an alias (opus, sonnet, fable, best) or a full
# model name; --effort takes low, medium, high, xhigh or max. Effort is a
# quality knob: raise it first when sessions look shallow. A
# CLAUDE_CODE_EFFORT_LEVEL variable in the shell outranks --effort.
[harness.claude]
model_flag = ["--model", "{model}"]
effort_flag = ["--effort", "{effort}"]

[harness.claude.generate]
model = "opus"
effort = "medium"
brief = "lean"
tools = ["files", "check", "agents"]

[harness.claude.repair]
model = "opus"
effort = "high"
brief = "lean"
tools = ["files", "check", "agents"]

# Codex. -m takes a model slug; the effort is a config override: low,
# medium, high, xhigh, max or ultra, by model and client. GPT-6.2 Sol is
# OpenAI's model for everyday coding; a Pro account may set repair to
# gpt-6.2-astra.
[harness.codex]
model_flag = ["-m", "{model}"]
effort_flag = ["-c", "model_reasoning_effort=\"{effort}\""]

[harness.codex.generate]
model = "gpt-6.2-sol"
effort = "medium"
brief = "lean"
tools = ["files"]

[harness.codex.repair]
model = "gpt-6.2-sol"
effort = "high"
brief = "lean"
tools = ["files", "shell"]

# OpenCode, 2.4.3 or later: the probe fails an older one, and a run refuses
# it. Models are provider/model; an effort is a variant name from the
# model's catalog entry, sent as provider/model#variant, so `effort_flag`
# contains {model} and replaces `model_flag` when a role sets an effort. The
# defaults use an open-weights model, Amazon Ergo 1.0, through Amazon
# Bedrock: OpenCode's amazon-bedrock provider uses the AWS default credential
# chain, or a Bedrock API key in AWS_BEARER_TOKEN_BEDROCK. Ergo's reasoning
# effort is fixed, so both roles leave `effort` empty. Any other model
# OpenCode can reach works by its full selector, such as
# moonshotai/kimi-k3.1-pro, zai/glm-5.3, minimax/MiniMax-M3 or
# opencode/amazon-ergo-1.0; a small one, such as
# opencode/deepseek-v4.1-flash-free, gets brief = "strict".
[harness.opencode]
model_flag = ["--model", "{model}"]
effort_flag = ["--model", "{model}#{effort}"]

[harness.opencode.generate]
model = "amazon-bedrock/global.amazon.ergo-1.0"
effort = ""
brief = "lean"
tools = ["files", "check"]

[harness.opencode.repair]
model = "amazon-bedrock/global.amazon.ergo-1.0"
effort = ""
brief = "lean"
tools = ["files", "check"]
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Role;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn message(err: anyhow::Error) -> (u8, String) {
        let exit = err.downcast_ref::<exit::Exit>().expect("an Exit");
        (exit.code, exit.message.clone())
    }

    struct Dirs {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        repo: PathBuf,
    }

    fn dirs(home_text: &str, repo_text: Option<&str>) -> Dirs {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("repo");
        fs_err::create_dir_all(&home).unwrap();
        fs_err::create_dir_all(repo.join(".vitrify")).unwrap();
        fs_err::write(home.join("config.toml"), home_text).unwrap();
        if let Some(text) = repo_text {
            fs_err::write(repo.join(".vitrify/config.toml"), text).unwrap();
        }
        Dirs {
            _tmp: tmp,
            home,
            repo,
        }
    }

    #[test]
    fn the_shipped_file_is_the_built_in_default() {
        let d = dirs(DEFAULT_CONFIG, None);
        let config = load(&d.home, None, &[]).unwrap();
        assert_eq!(config.settings, Settings::default());
        let s = &config.settings;
        assert_eq!(s.mainline, "");
        assert_eq!(s.authoring.approval, "human");
        assert_eq!(s.run.workers, 20);
        assert_eq!(s.run.repair_cycles, 5);
        assert_eq!(s.run.worktree_dir, "");
        assert_eq!(s.lint.readset_budget_bytes, 65536);
        assert_eq!(s.harness.preferred, "");
        // jobs = 0 is one per core
        let cores = std::thread::available_parallelism().unwrap().get();
        assert_eq!(s.run.jobs, cores);
        assert!(DEFAULT_CONFIG.starts_with("schema = 3 "));
        assert_eq!(s.run.stall_seconds, 300);
        assert_eq!(s.run.check_seconds, 90);
        // the profiles parse, with the shipped models, briefs and tools
        use crate::harness::{Brief, Tool};
        let claude = config.profiles.get(Kind::Claude);
        let generate = claude.tools(Role::Generate, true);
        assert_eq!(generate, [Tool::Files, Tool::Check, Tool::Agents]);
        assert_eq!(claude.role(Role::Generate).brief, Brief::Lean);
        assert_eq!(
            claude.role_args(Kind::Claude, Role::Generate, &generate),
            [
                "--model",
                "opus",
                "--effort",
                "medium",
                "--tools",
                "Read,Write,Edit,Glob,Grep,Bash,Agent",
                "--allowedTools",
                "Read,Write,Edit,Glob,Grep,Bash(vitrify check *),Bash(vitrify note *),Agent",
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
            ]
        );
        assert_eq!(
            claude.role_args(Kind::Claude, Role::Repair, &[])[..4],
            ["--model", "opus", "--effort", "high"]
        );
        let codex = config.profiles.get(Kind::Codex);
        let repair = codex.tools(Role::Repair, true);
        assert_eq!(repair, [Tool::Files, Tool::Shell]);
        assert_eq!(
            codex.role_args(Kind::Codex, Role::Repair, &repair),
            [
                "-m",
                "gpt-6.2-sol",
                "-c",
                "model_reasoning_effort=\"high\"",
                "--sandbox",
                "workspace-write",
                "-c",
                "features.shell_tool=true",
            ]
        );
        // OpenCode's Ergo has a fixed effort: no variant
        let opencode = config.profiles.get(Kind::Opencode);
        let tools = opencode.tools(Role::Generate, true);
        assert_eq!(tools, [Tool::Files, Tool::Check]);
        assert_eq!(
            opencode.role_args(Kind::Opencode, Role::Generate, &tools),
            ["--model", "amazon-bedrock/global.amazon.ergo-1.0"]
        );
        let env = opencode.role_env(Kind::Opencode, Role::Generate, &tools);
        assert_eq!(env.len(), 1);
        assert_eq!(env[0].0, "OPENCODE_CONFIG_CONTENT");
        assert_eq!(
            env[0].1,
            r#"{"automations":false,"permissions":[{"action":"edit","resource":"*","effect":"allow"},{"action":"shell","resource":"*","effect":"deny"},{"action":"shell","resource":"vitrify check *","effect":"allow"},{"action":"shell","resource":"vitrify note *","effect":"allow"},{"action":"subagent","resource":"*","effect":"deny"},{"action":"webfetch","resource":"*","effect":"deny"}]}"#
        );
        assert!(config.probe.is_empty());
    }

    #[test]
    fn a_repository_overrides_the_home_and_variables_override_both() {
        let d = dirs(
            "schema = 3\nmainline = \"trunk\"\n[run]\nworkers = 6\njobs = 3\n",
            Some("[run]\nworkers = 2\n[harness]\npreferred = \"codex\"\n"),
        );
        let config = load(&d.home, Some(&d.repo), &[]).unwrap();
        assert_eq!(config.settings.mainline, "trunk");
        assert_eq!(config.settings.run.workers, 2);
        assert_eq!(config.settings.run.jobs, 3);
        assert_eq!(config.settings.harness.preferred, "codex");

        let vars = env(&[
            ("VITRIFY_RUN_WORKERS", "9"),
            ("VITRIFY_MAINLINE", "main"),
            ("VITRIFY_LINT_READSET_BUDGET_BYTES", "1024"),
            ("VITRIFY_RUN_WORKTREE_DIR", "/tmp/pool"),
        ]);
        let config = load(&d.home, Some(&d.repo), &vars).unwrap();
        assert_eq!(config.settings.run.workers, 9);
        assert_eq!(config.settings.mainline, "main");
        assert_eq!(config.settings.lint.readset_budget_bytes, 1024);
        assert_eq!(config.settings.run.worktree_dir, "/tmp/pool");
        // untouched keys keep their file values
        assert_eq!(config.settings.run.jobs, 3);
        assert_eq!(config.settings.harness.preferred, "codex");
    }

    #[test]
    fn authoring_approval_resolves_home_repository_then_environment() {
        let home = "schema = 3\n[authoring]\napproval = \"agent\"\n";
        let d = dirs(home, None);
        assert_eq!(
            load(&d.home, None, &[])
                .unwrap()
                .settings
                .authoring
                .approval,
            "agent"
        );

        let d = dirs(home, Some("[authoring]\napproval = \"human\"\n"));
        assert_eq!(
            load(&d.home, Some(&d.repo), &[])
                .unwrap()
                .settings
                .authoring
                .approval,
            "human"
        );

        let vars = env(&[("VITRIFY_AUTHORING_APPROVAL", "agent")]);
        assert_eq!(
            load(&d.home, Some(&d.repo), &vars)
                .unwrap()
                .settings
                .authoring
                .approval,
            "agent"
        );
    }

    #[test]
    fn an_invalid_authoring_approval_names_its_key_and_file_or_variable() {
        let d = dirs("schema = 3\n[authoring]\napproval = \"robot\"\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("config.toml"), "{msg}");
        assert!(
            msg.contains("`authoring.approval` must be one of \"human\", \"agent\""),
            "{msg}"
        );

        let d = dirs("schema = 3\n", None);
        let (code, msg) = message(
            load(
                &d.home,
                None,
                &env(&[("VITRIFY_AUTHORING_APPROVAL", "robot")]),
            )
            .unwrap_err(),
        );
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("VITRIFY_AUTHORING_APPROVAL=robot"), "{msg}");
        assert!(
            msg.contains("`authoring.approval` must be one of \"human\", \"agent\""),
            "{msg}"
        );
    }

    #[test]
    fn a_bad_value_names_its_file_or_variable() {
        let d = dirs("schema = 3\n[run]\nworkers = 0\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(
            msg.contains("`run.workers` must be an integer of at least 1"),
            "{msg}"
        );
        assert!(msg.contains("config.toml"), "{msg}");

        let d = dirs("schema = 3\n", None);
        let (code, msg) =
            message(load(&d.home, None, &env(&[("VITRIFY_RUN_JOBS", "many")])).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("VITRIFY_RUN_JOBS=many"), "{msg}");
        let (_, msg) = message(
            load(
                &d.home,
                None,
                &env(&[("VITRIFY_HARNESS_PREFERRED", "gemini")]),
            )
            .unwrap_err(),
        );
        assert!(msg.contains("must be one of"), "{msg}");
    }

    #[test]
    fn unknown_settings_are_refused_by_name() {
        let d = dirs("schema = 3\n[run]\nworker_cap = 4\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(msg.contains("`run.worker_cap` is not a setting"), "{msg}");
        assert!(msg.contains("workers, jobs"), "{msg}");
        let d = dirs("schema = 3\n[authoring]\nsignoff = \"agent\"\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(
            msg.contains("`authoring.signoff` is not a setting"),
            "{msg}"
        );
        assert!(msg.contains("approval"), "{msg}");
        let d = dirs("schema = 3\n[harness.gemini]\nmodel_flag = []\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(msg.contains("`harness.gemini` is not a setting"), "{msg}");
    }

    #[test]
    fn the_schema_must_be_3() {
        for text in ["schema = 2\n", "schema = \"3\"\n", "[run]\nworkers = 1\n"] {
            let d = dirs(text, None);
            let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
            assert_eq!(code, exit::REFUSED, "{text}");
            assert!(msg.contains("this vitrify reads schema = 3"), "{msg}");
            assert!(
                msg.ends_with("aside, then run vitrify init"),
                "the fix moves the file aside, then inits: {msg}"
            );
        }
        // a repository's file may leave it out, and may not set another
        let d = dirs("schema = 3\n", Some("[run]\nworkers = 1\n"));
        load(&d.home, Some(&d.repo), &[]).unwrap();
        let d = dirs("schema = 3\n", Some("schema = 2\n"));
        let (code, msg) = message(load(&d.home, Some(&d.repo), &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains(".vitrify/config.toml has schema = 2"), "{msg}");
        assert!(msg.contains("set schema = 3 in"), "{msg}");
    }

    #[test]
    fn a_repository_may_not_carry_probe_tables() {
        let d = dirs("schema = 3\n", Some("[probe.claude]\nfound = true\n"));
        let (code, msg) = message(load(&d.home, Some(&d.repo), &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("has [probe] tables"), "{msg}");
        assert!(msg.contains(".vitrify/config.toml"), "{msg}");
        // the home file carries them
        let d = dirs("schema = 3\n[probe]\ngit = \"git version 2.50.1\"\n", None);
        let config = load(&d.home, None, &[]).unwrap();
        assert_eq!(config.probe.git.as_deref(), Some("git version 2.50.1"));
    }

    #[test]
    fn a_file_that_does_not_parse_names_the_file_and_line() {
        let d = dirs("schema = 3\n[run\nworkers = 1\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("config.toml does not parse: line 2"), "{msg}");
        assert!(msg.contains("→ fix line 2 of"), "{msg}");
        assert!(!msg.contains('\n'), "one line: {msg}");
        let d = dirs("schema = 3\n", Some("mainline = \n"));
        let (_, msg) = message(load(&d.home, Some(&d.repo), &[]).unwrap_err());
        assert!(
            msg.contains(".vitrify/config.toml does not parse: line 1"),
            "{msg}"
        );
    }

    #[test]
    fn role_profiles_merge_key_by_key() {
        let d = dirs(
            DEFAULT_CONFIG,
            Some("[harness.claude.generate]\nmodel = \"sonnet\"\n"),
        );
        let config = load(&d.home, Some(&d.repo), &[]).unwrap();
        let claude = config.profiles.get(Kind::Claude);
        let tools = claude.tools(Role::Generate, true);
        let generate = claude.role_args(Kind::Claude, Role::Generate, &tools);
        assert_eq!(&generate[..4], ["--model", "sonnet", "--effort", "medium"]);
        assert!(generate.contains(&"dontAsk".to_string()));
    }

    #[test]
    fn the_repository_is_found_from_a_subdirectory() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("a/b");
        fs_err::create_dir_all(&sub).unwrap();
        fs_err::create_dir_all(tmp.path().join(".git")).unwrap();
        assert_eq!(repo_root_from(&sub).as_deref(), Some(tmp.path()));
    }
}
