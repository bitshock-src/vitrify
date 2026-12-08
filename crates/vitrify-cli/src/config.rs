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
/// `schema = 2`; any other value is refused.
pub const SCHEMA: i64 = 2;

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
    /// A session's wall-clock limit.
    pub session_timeout_minutes: u64,
    /// Repairs per unit per run before the judge decides.
    pub repair_attempts: u32,
    /// Test passes per SDD per run after its first.
    pub repair_cycles: u32,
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

/// The ten settings, in [`Settings::from_values`] order.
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
        name: "run.session_timeout_minutes",
        default: Default_::Count(30, 1),
    },
    Key {
        name: "run.repair_attempts",
        default: Default_::Count(3, 0),
    },
    Key {
        name: "run.repair_cycles",
        default: Default_::Count(5, 0),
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
    fn from_values(values: &[Value]) -> Settings {
        let s = |i: usize| match &values[i] {
            Value::Str(s) => s.clone(),
            Value::Int(n) => n.to_string(),
        };
        let n = |i: usize| match &values[i] {
            Value::Int(n) => *n as u64,
            Value::Str(_) => 0,
        };
        let jobs = match n(2) {
            0 => std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
            n => n as usize,
        };
        Settings {
            mainline: s(0),
            authoring: AuthoringSettings { approval: s(9) },
            run: RunSettings {
                workers: n(1) as usize,
                jobs,
                session_timeout_minutes: n(3),
                repair_attempts: n(4) as u32,
                repair_cycles: n(5) as u32,
                worktree_dir: s(6),
            },
            lint: LintSettings {
                readset_budget_bytes: n(7),
            },
            harness: HarnessSettings { preferred: s(8) },
        }
    }
}

/// What `vitrify init` writes to `~/.vitrify/config.toml`, before the probe
/// record it appends: every setting at its default and the shipped role
/// profiles.
pub const DEFAULT_CONFIG: &str = r#"schema = 2                     # this file's format; any other value is refused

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
session_timeout_minutes = 30   # a session's wall-clock limit
repair_attempts = 3            # repairs per unit per run before the judge decides
repair_cycles = 5              # test passes per SDD per run after its first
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
#   generate  a unit's first session: reads and writes files, runs no shell
#   repair    a repair session: reads and writes files, and runs the failing
#             commands in a shell to check its fix
#   judge     failures no path explains: nothing but the prompt
#
# A role has `model`, `effort`, `args` (more argv, as written) and `env`
# (variables set for its sessions). An empty model or effort leaves out its
# flag, so the harness's own default applies. The argv goes after the
# headless spelling the probe recorded. `vitrify init` and `vitrify probe`
# run each role once with its flags, so a flag the CLI rejects or a model
# the account cannot reach fails there, not in a run.
#
# The profiles grant each role the permissions it needs. Sessions run in
# pooled worktrees outside the repository, and only the paths a unit owns
# ever land.

# Claude Code. --model takes an alias (opus, sonnet, fable, best) or a full
# model name; --effort takes low, medium, high, xhigh or max. --tools sets
# the built-in tools a session has; --allowedTools approves them without
# asking. A CLAUDE_CODE_EFFORT_LEVEL variable in the shell outranks --effort.
[harness.claude]
model_flag = ["--model", "{model}"]
effort_flag = ["--effort", "{effort}"]

[harness.claude.generate]
model = "opus"
effort = "medium"
args = ["--permission-mode", "acceptEdits", "--allowedTools", "Read,Write,Edit,Glob,Grep", "--tools", "Read,Write,Edit,Glob,Grep"]

[harness.claude.repair]
model = "opus"
effort = "high"
args = ["--permission-mode", "acceptEdits", "--allowedTools", "Read,Write,Edit,Glob,Grep,Bash"]

# `best` is the strongest model the account can reach.
[harness.claude.judge]
model = "best"
effort = "xhigh"
args = ["--tools", ""]

# Codex. -m takes a model slug; the effort is a config override. --sandbox
# workspace-write lets a session edit its worktree, and turning off the
# shell tool keeps a generate session from running commands.
[harness.codex]
model_flag = ["-m", "{model}"]
effort_flag = ["-c", "model_reasoning_effort=\"{effort}\""]

[harness.codex.generate]
model = "gpt-6.1-sol"
effort = "medium"
args = ["--sandbox", "workspace-write", "-c", "features.shell_tool=false"]

[harness.codex.repair]
model = "gpt-6.1-sol"
effort = "high"
args = ["--sandbox", "workspace-write"]

[harness.codex.judge]
model = "gpt-6-astra"
effort = "xhigh"
args = ["--sandbox", "read-only", "-c", "features.shell_tool=false"]

# OpenCode. Models are provider/model, so pick the provider you have
# credentials for. OpenCode 2.x takes the effort as a variant in the same
# argument, provider/model#variant, so `effort_flag` contains {model} and
# replaces `model_flag` when a role sets an effort. The defaults use
# OpenCode's free open-weight DeepSeek V4.1 Flash, which needs no paid
# provider; for stronger sessions pick a model you can reach, such as
# opencode/kimi-k3.1-pro or opencode/glm-5.3. Permissions are OpenCode's
# own JSON, passed in OPENCODE_PERMISSION.
[harness.opencode]
model_flag = ["--model", "{model}"]
effort_flag = ["--model", "{model}#{effort}"]

[harness.opencode.generate]
model = "opencode/deepseek-v4.1-flash-free"
effort = "low"
env = { OPENCODE_PERMISSION = '{"edit":"allow","bash":"deny","webfetch":"deny"}' }

[harness.opencode.repair]
model = "opencode/deepseek-v4.1-flash-free"
effort = "high"
env = { OPENCODE_PERMISSION = '{"edit":"allow","bash":"allow","webfetch":"deny"}' }

[harness.opencode.judge]
model = "opencode/deepseek-v4.1-flash-free"
effort = "max"
env = { OPENCODE_PERMISSION = '{"edit":"deny","bash":"deny","webfetch":"deny"}' }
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
        assert_eq!(s.run.session_timeout_minutes, 30);
        assert_eq!(s.run.repair_attempts, 3);
        assert_eq!(s.run.repair_cycles, 5);
        assert_eq!(s.run.worktree_dir, "");
        assert_eq!(s.lint.readset_budget_bytes, 65536);
        assert_eq!(s.harness.preferred, "");
        // jobs = 0 is one per core
        let cores = std::thread::available_parallelism().unwrap().get();
        assert_eq!(s.run.jobs, cores);
        assert!(DEFAULT_CONFIG.starts_with("schema = 2 "));
        // the profiles parse, with the Claude Code defaults of the plan
        let claude = config.profiles.get(Kind::Claude);
        assert_eq!(
            claude.role_args(Role::Judge),
            ["--model", "best", "--effort", "xhigh", "--tools", ""]
        );
        // OpenCode 2.x takes model and variant in one --model argument
        let opencode = config.profiles.get(Kind::Opencode);
        assert_eq!(
            opencode.role_args(Role::Generate),
            ["--model", "opencode/deepseek-v4.1-flash-free#low"]
        );
        assert_eq!(
            opencode.role_args(Role::Repair),
            ["--model", "opencode/deepseek-v4.1-flash-free#high"]
        );
        assert_eq!(
            opencode.role_args(Role::Judge),
            ["--model", "opencode/deepseek-v4.1-flash-free#max"]
        );
        assert!(config.probe.is_empty());
    }

    #[test]
    fn a_repository_overrides_the_home_and_variables_override_both() {
        let d = dirs(
            "schema = 2\nmainline = \"trunk\"\n[run]\nworkers = 6\njobs = 3\n",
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
        let home = "schema = 2\n[authoring]\napproval = \"agent\"\n";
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
        let d = dirs("schema = 2\n[authoring]\napproval = \"robot\"\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("config.toml"), "{msg}");
        assert!(
            msg.contains("`authoring.approval` must be one of \"human\", \"agent\""),
            "{msg}"
        );

        let d = dirs("schema = 2\n", None);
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
        let d = dirs("schema = 2\n[run]\nworkers = 0\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(
            msg.contains("`run.workers` must be an integer of at least 1"),
            "{msg}"
        );
        assert!(msg.contains("config.toml"), "{msg}");

        let d = dirs("schema = 2\n", None);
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
        let d = dirs("schema = 2\n[run]\nworker_cap = 4\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(msg.contains("`run.worker_cap` is not a setting"), "{msg}");
        assert!(msg.contains("workers, jobs"), "{msg}");
        let d = dirs("schema = 2\n[authoring]\nsignoff = \"agent\"\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(
            msg.contains("`authoring.signoff` is not a setting"),
            "{msg}"
        );
        assert!(msg.contains("approval"), "{msg}");
        let d = dirs("schema = 2\n[harness.gemini]\nmodel_flag = []\n", None);
        let (_, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert!(msg.contains("`harness.gemini` is not a setting"), "{msg}");
    }

    #[test]
    fn the_schema_must_be_2() {
        for text in ["schema = 1\n", "schema = \"2\"\n", "[run]\nworkers = 1\n"] {
            let d = dirs(text, None);
            let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
            assert_eq!(code, exit::REFUSED, "{text}");
            assert!(msg.contains("this vitrify reads schema = 2"), "{msg}");
            assert!(
                msg.ends_with("aside, then run vitrify init"),
                "the fix moves the file aside, then inits: {msg}"
            );
        }
        // a repository's file may leave it out, and may not set another
        let d = dirs("schema = 2\n", Some("[run]\nworkers = 1\n"));
        load(&d.home, Some(&d.repo), &[]).unwrap();
        let d = dirs("schema = 2\n", Some("schema = 3\n"));
        let (code, msg) = message(load(&d.home, Some(&d.repo), &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains(".vitrify/config.toml has schema = 3"), "{msg}");
    }

    #[test]
    fn a_repository_may_not_carry_probe_tables() {
        let d = dirs("schema = 2\n", Some("[probe.claude]\nfound = true\n"));
        let (code, msg) = message(load(&d.home, Some(&d.repo), &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("has [probe] tables"), "{msg}");
        assert!(msg.contains(".vitrify/config.toml"), "{msg}");
        // the home file carries them
        let d = dirs("schema = 2\n[probe]\ngit = \"git version 2.50.1\"\n", None);
        let config = load(&d.home, None, &[]).unwrap();
        assert_eq!(config.probe.git.as_deref(), Some("git version 2.50.1"));
    }

    #[test]
    fn a_file_that_does_not_parse_names_the_file_and_line() {
        let d = dirs("schema = 2\n[run\nworkers = 1\n", None);
        let (code, msg) = message(load(&d.home, None, &[]).unwrap_err());
        assert_eq!(code, exit::REFUSED);
        assert!(msg.contains("config.toml does not parse: line 2"), "{msg}");
        assert!(msg.contains("→ fix line 2 of"), "{msg}");
        assert!(!msg.contains('\n'), "one line: {msg}");
        let d = dirs("schema = 2\n", Some("mainline = \n"));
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
        let generate = config.profiles.get(Kind::Claude).role_args(Role::Generate);
        assert_eq!(&generate[..4], ["--model", "sonnet", "--effort", "medium"]);
        assert!(generate.contains(&"acceptEdits".to_string()));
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
