//! The harness CLIs as vitrify drives them: `--version`, and the headless
//! invocation of each, with its prompt read the way that CLI reads it and
//! its output streamed in that CLI's format, ending in a final result.
//!
//! | CLI | headless | streams with | prompt |
//! |---|---|---|---|
//! | `claude` | `-p` | `--output-format stream-json --verbose` | the positional prompt, else stdin |
//! | `codex` | `exec` | `--json` | the positional prompt, else (or for `-`) stdin |
//! | `opencode` | `run` | `--format json` | the positional message, else stdin |
//!
//! Scripted through variables, each a comma-separated list:
//!
//! - `STUB_ABSENT=<names>`: those CLIs act as not installed: exit 127.
//! - `STUB_FAIL=<names>`: they answer `--version` but fail every session,
//!   as a CLI that is not signed in does.
//! - `STUB_REJECT=<flags>`: any CLI rejects these flags, as an unknown
//!   option; `--flag=value` rejects only that value, so `--model=best`
//!   rejects one model and `--tools=` an empty tool list.
//! - `STUB_VERSION_<NAME>=<text>`: what `<name> --version` prints.
//! - `STUB_SLEEP_MS=<ms>`: wait that long before answering a session.
//! - `STUB_ARGV_LOG=<file>`: append one JSON line per session: the CLI, its
//!   argv, how the prompt came and the prompt.
//! - `STUB_MCP=<names>`: the MCP servers a `claude` session starts with
//!   unless it is given `--strict-mcp-config`.
//! - `STUB_IGNORE=<flags>`: any CLI ignores these flags, as an older CLI
//!   that does not know them might.
//!
//! Permissions are emulated where vitrify sets them:
//!
//! - `claude --permission-mode dontAsk` runs a shell or write call only when
//!   `--allowedTools` names it (`Bash`, `Bash(<prefix> *)`, `Write`), and
//!   reports any other as a `permission_denied` event, exiting 0 as Claude
//!   Code does.
//! - `opencode run --standalone` reads `OPENCODE_CONFIG_CONTENT`'s
//!   `permissions` rules for `shell` and `edit` as OpenCode does (the last
//!   matching rule decides, with whole-value wildcards), and reports a
//!   refused call as a tool call in error.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::session::{self, Reply, Step};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    Claude,
    Codex,
    Opencode,
}

impl Harness {
    fn from_name(name: &str) -> Option<Harness> {
        match name {
            "claude" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            "opencode" => Some(Harness::Opencode),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Opencode => "opencode",
        }
    }

    fn version(self) -> String {
        let var = format!("STUB_VERSION_{}", self.name().to_ascii_uppercase());
        std::env::var(var).unwrap_or_else(|_| {
            match self {
                Harness::Claude => "2.1.332 (Claude Code)",
                Harness::Codex => "codex-cli 0.167.0",
                Harness::Opencode => "2.4.6",
            }
            .to_string()
        })
    }

    /// The flags that take a value, and whether they take several (until
    /// the next flag, as Claude Code's tool lists do).
    fn value_flags(self) -> &'static [(&'static str, bool)] {
        match self {
            Harness::Claude => &[
                ("--output-format", false),
                ("--input-format", false),
                ("--model", false),
                ("--effort", false),
                ("--permission-mode", false),
                ("--permission-prompts", false),
                ("--fallback-model", false),
                ("--system-prompt", false),
                ("--append-system-prompt", false),
                ("--settings", false),
                ("--session-id", false),
                ("--max-budget-usd", false),
                ("--allowedTools", true),
                ("--allowed-tools", true),
                ("--disallowedTools", true),
                ("--disallowed-tools", true),
                ("--tools", true),
                ("--add-dir", true),
                ("--mcp-config", true),
            ],
            Harness::Codex => &[
                ("-m", false),
                ("--model", false),
                ("-c", false),
                ("--config", false),
                ("-s", false),
                ("--sandbox", false),
                ("-C", false),
                ("--cd", false),
                ("-p", false),
                ("--profile", false),
                ("-o", false),
                ("--output-last-message", false),
                ("--color", false),
                ("--enable", false),
                ("--disable", false),
            ],
            Harness::Opencode => &[
                ("-m", false),
                ("--model", false),
                ("--agent", false),
                ("--format", false),
                ("-s", false),
                ("--session", false),
                ("--title", false),
                ("-f", false),
                ("--file", false),
            ],
        }
    }
}

/// One session the stub was asked for.
#[derive(Debug, Clone)]
pub struct Request {
    pub harness: Harness,
    /// The argv after the program name.
    #[allow(dead_code)]
    pub args: Vec<String>,
    pub prompt: String,
    pub cwd: PathBuf,
    flags: Vec<(String, Vec<String>)>,
}

impl Request {
    /// The value of a flag the invocation gave, the last one when repeated.
    #[allow(dead_code)]
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(f, _)| f == name)
            .map(|(_, v)| v.first().map_or("", String::as_str))
    }

    /// Whether the invocation gave a flag at all.
    #[allow(dead_code)]
    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == name)
    }
}

fn listed(var: &str, item: &str) -> bool {
    std::env::var(var).is_ok_and(|v| v.split(',').any(|x| x.trim() == item))
}

/// Splits argv into flags with their values, and positional arguments.
fn split(harness: Harness, args: &[String]) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let spec = harness.value_flags();
    let mut flags = Vec::new();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if a == "-" || !a.starts_with('-') {
            positional.push(a.clone());
            continue;
        }
        if let Some((name, value)) = a.split_once('=') {
            flags.push((name.to_string(), vec![value.to_string()]));
            continue;
        }
        match spec.iter().find(|(f, _)| f == a) {
            Some((_, many)) => {
                let mut values = Vec::new();
                while i < args.len() && (values.is_empty() || *many) {
                    if !values.is_empty() && args[i].starts_with('-') {
                        break;
                    }
                    values.push(args[i].clone());
                    i += 1;
                }
                flags.push((a.clone(), values));
            }
            None => flags.push((a.clone(), Vec::new())),
        }
    }
    (flags, positional)
}

/// The rejection `STUB_REJECT` asks for, worded as that CLI words it.
fn rejection(harness: Harness, flags: &[(String, Vec<String>)]) -> Option<(String, u8)> {
    let reject = std::env::var("STUB_REJECT").ok()?;
    for entry in reject.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let (name, value) = match entry.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (entry, None),
        };
        let Some((_, values)) = flags.iter().find(|(f, values)| {
            f == name && value.is_none_or(|v| values.first().map_or("", String::as_str) == v)
        }) else {
            continue;
        };
        let given = values.first().map_or("", String::as_str);
        return Some(match (harness, value) {
            (Harness::Claude, None) => (format!("error: unknown option '{name}'"), 1),
            (Harness::Claude, Some(_)) => (
                format!("error: option '{name} <value>' argument '{given}' is invalid."),
                1,
            ),
            (Harness::Codex, None) => (format!("error: unexpected argument '{name}' found"), 2),
            (Harness::Codex, Some(_)) => {
                (format!("error: invalid value '{given}' for '{name}'"), 2)
            }
            (Harness::Opencode, _) => (
                format!("Error: Unknown argument: {}", name.trim_start_matches('-')),
                1,
            ),
        });
    }
    None
}

/// OpenCode 2.x rejects an unknown flag before it reads the prompt.
fn unknown_flag(harness: Harness, flags: &[(String, Vec<String>)]) -> Option<(String, u8)> {
    if harness != Harness::Opencode {
        return None;
    }
    let known: Vec<&str> = Harness::Opencode
        .value_flags()
        .iter()
        .map(|(f, _)| *f)
        .chain([
            "--continue",
            "-c",
            "--fork",
            "--worktree",
            "-w",
            "--archived",
            "--thinking",
            "--auto",
            "--standalone",
            "--help",
            "-h",
            "--version",
            "-v",
        ])
        .collect();
    flags
        .iter()
        .find(|(f, _)| !known.contains(&f.as_str()))
        .map(|(f, _)| {
            (
                format!(
                    "Error: Unrecognized flag: {} in command opencode run",
                    f.trim_start_matches('-')
                ),
                1,
            )
        })
}

fn read_stdin() -> String {
    let mut text = String::new();
    let _ = std::io::stdin().read_to_string(&mut text);
    text
}

pub fn main() -> u8 {
    let argv: Vec<String> = std::env::args().collect();
    let name = argv
        .first()
        .map(Path::new)
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let Some(harness) = Harness::from_name(&name) else {
        eprintln!("stub-worker: install it under the name claude, codex or opencode");
        return 2;
    };
    if listed("STUB_ABSENT", &name) {
        eprintln!("{name}: command not found");
        return 127;
    }
    let args: Vec<String> = argv[1..].to_vec();
    if args
        .iter()
        .any(|a| a == "--version" || (a == "-v" && harness == Harness::Claude))
    {
        println!("{}", harness.version());
        return 0;
    }
    let (mut flags, mut positional) = split(harness, &args);
    flags.retain(|(f, _)| !listed("STUB_IGNORE", f));
    if let Some((message, code)) = unknown_flag(harness, &flags) {
        eprintln!("{message}");
        return code;
    }
    if let Some((message, code)) = rejection(harness, &flags) {
        eprintln!("{message}");
        return code;
    }
    let has = |f: &str| flags.iter().any(|(n, _)| n == f);
    let value = |f: &str| {
        flags
            .iter()
            .rev()
            .find(|(n, _)| n == f)
            .and_then(|(_, v)| v.first().cloned())
    };

    // the headless invocation, and whether it streams
    let stream = match harness {
        Harness::Claude => {
            if !has("-p") && !has("--print") {
                eprintln!("stub: claude without -p would start an interactive session");
                return 2;
            }
            match value("--output-format").as_deref() {
                Some("stream-json") if !has("--verbose") => {
                    eprintln!(
                        "Error: When using --print, --output-format=stream-json requires --verbose"
                    );
                    return 1;
                }
                Some("stream-json") => Format::Stream,
                Some("json") => Format::Json,
                _ => Format::Text,
            }
        }
        Harness::Codex | Harness::Opencode => {
            let sub = if harness == Harness::Codex {
                "exec"
            } else {
                "run"
            };
            if positional.first().map(String::as_str) != Some(sub) {
                eprintln!("stub: {name} needs `{sub}` to run headless");
                return 2;
            }
            positional.remove(0);
            let streams = if harness == Harness::Codex {
                has("--json")
            } else {
                value("--format").as_deref() == Some("json")
            };
            if streams {
                Format::Stream
            } else {
                Format::Text
            }
        }
    };

    let (prompt, via) = match harness {
        Harness::Claude | Harness::Codex | Harness::Opencode
            if positional.is_empty() || positional == ["-"] =>
        {
            (read_stdin(), "stdin")
        }
        _ => (positional.join(" "), "argument"),
    };
    if prompt.trim().is_empty() {
        eprintln!(
            "{}",
            match harness {
                Harness::Claude =>
                    "Error: Input must be provided either through stdin or as a prompt argument when using --print",
                Harness::Codex =>
                    "No prompt provided. Either specify one as an argument or pipe the prompt into stdin.",
                Harness::Opencode => "Error: You must provide a message or a command",
            }
        );
        return 1;
    }
    log_request(harness, &args, via, &prompt);
    if listed("STUB_FAIL", &name) {
        eprintln!("{name}: not signed in → run `{name} login`");
        return 1;
    }
    if let Some(ms) = std::env::var("STUB_SLEEP_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    let request = Request {
        harness,
        args,
        prompt,
        cwd: std::env::current_dir().unwrap_or_default(),
        flags,
    };
    let started = std::time::Instant::now();
    let reply = session::respond(&request);
    render(&request, stream, &reply, started);
    if let Some(text) = &reply.stderr {
        eprintln!("{text}");
    }
    session::ended(&reply);
    reply.exit
}

fn log_request(harness: Harness, args: &[String], via: &str, prompt: &str) {
    let Ok(path) = std::env::var("STUB_ARGV_LOG") else {
        return;
    };
    let line = serde_json::json!({
        "harness": harness.name(),
        "args": args,
        "prompt_via": via,
        "prompt": prompt,
    });
    if let Ok(mut f) = std::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    /// Claude Code's single JSON result.
    Json,
    /// One JSON event per line, as the session happens.
    Stream,
}

/// Runs a shell step in the session's directory: its output.
fn shell(command: &str, cwd: &Path) -> (String, i32) {
    match Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(cwd)
        .output()
    {
        Ok(o) => (
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
            o.status.code().unwrap_or(-1),
        ),
        Err(e) => (e.to_string(), -1),
    }
}

fn emit(event: serde_json::Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{event}");
    let _ = out.flush();
}

/// Carries out a step's effect in the session's directory: a write puts
/// the file in place, a command runs. Returns a tool's output and status.
fn perform(step: &Step, cwd: &Path) -> (String, i32) {
    match step {
        Step::Text(_) => (String::new(), 0),
        Step::Pause(ms) => {
            std::thread::sleep(std::time::Duration::from_millis(*ms));
            (String::new(), 0)
        }
        Step::Beat(ms) => {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(*ms);
            while std::time::Instant::now() < until {
                emit(serde_json::json!({"type": "stream_event", "event": {"type": "ping"}}));
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            (String::new(), 0)
        }
        Step::Shell(c) | Step::Exec(c) => shell(c, cwd),
        Step::Write { path, content } => {
            let to = cwd.join(path);
            let wrote = to
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&to, content));
            match wrote {
                Ok(()) => (format!("File created successfully at: {path}"), 0),
                Err(e) => (e.to_string(), 1),
            }
        }
    }
}

/// Whether the harness lets a step run, as vitrify's flags set it up: `Err`
/// with the refusal when it does not.
fn permitted(req: &Request, step: &Step) -> Result<(), String> {
    match req.harness {
        Harness::Claude => {
            if req.flag("--permission-mode") != Some("dontAsk") {
                return Ok(());
            }
            let list = |flag: &str| -> Vec<String> {
                req.flags
                    .iter()
                    .filter(|(f, _)| f == flag)
                    .flat_map(|(_, v)| v.iter())
                    .flat_map(|v| v.split(','))
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect()
            };
            let builtin = list("--tools");
            let allowed = list("--allowedTools");
            let denied = |tool: &str| {
                format!(
                    "Permission to use {tool} has been denied because Claude Code is running in don't ask mode."
                )
            };
            match step {
                Step::Shell(command) => {
                    let has_tool = !req.has_flag("--tools") || builtin.iter().any(|t| t == "Bash");
                    let ok = has_tool
                        && allowed.iter().any(|a| {
                            a == "Bash"
                                || a.strip_prefix("Bash(")
                                    .and_then(|r| r.strip_suffix(" *)"))
                                    .is_some_and(|prefix| {
                                        let c = command.trim();
                                        c == prefix
                                            || c.strip_prefix(prefix)
                                                .is_some_and(|r| r.starts_with(' '))
                                    })
                        });
                    if ok { Ok(()) } else { Err(denied("Bash")) }
                }
                Step::Write { .. } => {
                    if allowed.iter().any(|a| a == "Write") {
                        Ok(())
                    } else {
                        Err(denied("Write"))
                    }
                }
                _ => Ok(()),
            }
        }
        Harness::Opencode => {
            if !req.has_flag("--standalone") {
                return Ok(());
            }
            let raw = std::env::var("OPENCODE_CONFIG_CONTENT").unwrap_or_default();
            let Ok(config) = serde_json::from_str::<serde_json::Value>(&raw) else {
                return Ok(());
            };
            let rules = config
                .get("permissions")
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default();
            let denied = |what: &str| format!("permission denied: {what}");
            match step {
                Step::Shell(command) if !opencode_allows(&rules, "shell", command.trim()) => {
                    Err(denied(command))
                }
                Step::Write { path, .. } if !opencode_allows(&rules, "edit", path) => {
                    Err(denied(path))
                }
                _ => Ok(()),
            }
        }
        Harness::Codex => Ok(()),
    }
}

/// Whether OpenCode's `permissions` rules allow `action` on `resource`:
/// the last rule whose action and resource match decides, and only `allow`
/// allows (an `ask` is refused in a headless run). With no rule matching,
/// OpenCode's own base policy allows.
fn opencode_allows(rules: &[serde_json::Value], action: &str, resource: &str) -> bool {
    fn field<'a>(r: &'a serde_json::Value, k: &str) -> &'a str {
        r.get(k).and_then(|v| v.as_str()).unwrap_or("")
    }
    rules
        .iter()
        .rev()
        .find(|r| {
            let pattern = field(r, "resource");
            wildcard(field(r, "action"), action)
                && (wildcard(pattern, resource)
                    // a shell pattern ending in ` *` also matches the bare
                    // command
                    || (action == "shell" && pattern.strip_suffix(" *") == Some(resource)))
        })
        .is_none_or(|r| field(r, "effect") == "allow")
}

/// OpenCode's whole-value wildcards: `*` any run of characters, `?` one.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    // the last `*` seen, and the text position it was tried at
    let (mut pi, mut ti, mut star) = (0, 0, None::<(usize, usize)>);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The MCP servers a `claude` session starts with.
fn mcp_servers(req: &Request) -> Vec<serde_json::Value> {
    if req.has_flag("--strict-mcp-config") {
        return Vec::new();
    }
    std::env::var("STUB_MCP")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| serde_json::json!({"name": n, "status": "connected", "source": "user"}))
        .collect()
}

/// Writes the session's output in the harness's own format, carrying out
/// each step as it is streamed.
fn render(req: &Request, format: Format, reply: &Reply, started: std::time::Instant) {
    use serde_json::json;
    let last_text = reply
        .steps
        .iter()
        .rev()
        .find_map(|s| match s {
            Step::Text(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_default();
    if format != Format::Stream {
        for step in &reply.steps {
            if permitted(req, step).is_ok() {
                perform(step, &req.cwd);
            }
        }
        if !reply.finished {
            return;
        }
        if format == Format::Json {
            emit(
                json!({"type": "result", "subtype": "success", "is_error": reply.exit != 0,
                "result": last_text, "total_cost_usd": reply.cost_usd}),
            );
        } else {
            println!("{last_text}");
        }
        return;
    }
    match req.harness {
        Harness::Claude => {
            emit(json!({"type": "system", "subtype": "init",
                "session_id": format!("stub-{}", std::process::id()),
                "mcp_servers": mcp_servers(req),
                "permissionMode": req.flag("--permission-mode").unwrap_or("default"),
                "model": req.flag("--model").unwrap_or("stub")}));
            for (n, step) in reply.steps.iter().enumerate() {
                let id = format!("toolu_{n}");
                let tool = match step {
                    Step::Text(t) => {
                        emit(json!({"type": "assistant",
                            "message": {"content": [{"type": "text", "text": t}]}}));
                        continue;
                    }
                    Step::Exec(_) | Step::Pause(_) | Step::Beat(_) => {
                        perform(step, &req.cwd);
                        continue;
                    }
                    Step::Shell(c) => json!({"type": "tool_use", "id": id, "name": "Bash",
                        "input": {"command": c}}),
                    Step::Write { path, content } => json!({"type": "tool_use", "id": id,
                        "name": "Write", "input": {"file_path": path,
                        "content": String::from_utf8_lossy(content)}}),
                };
                emit(json!({"type": "assistant", "message": {"content": [tool]}}));
                let (output, code) = match permitted(req, step) {
                    Ok(()) => perform(step, &req.cwd),
                    Err(why) => {
                        let tool = if matches!(step, Step::Shell(_)) {
                            "Bash"
                        } else {
                            "Write"
                        };
                        emit(json!({"type": "system", "subtype": "permission_denied",
                            "tool_name": tool, "tool_use_id": id,
                            "decision_reason_type": "mode", "message": why}));
                        (why, 1)
                    }
                };
                emit(json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": id, "content": output, "is_error": code != 0}]}}));
            }
            if let Some(kind) = &reply.error {
                emit(
                    json!({"type": "result", "subtype": "error_during_execution",
                    "is_error": true, "api_error_status": if kind == "rate-limit" { 429 } else { 529 },
                    "errors": [format!("{kind}: stub")], "result": "",
                    "total_cost_usd": reply.cost_usd}),
                );
            } else if reply.finished {
                emit(
                    json!({"type": "result", "subtype": if reply.exit == 0 { "success" } else { "error_during_execution" },
                    "is_error": reply.exit != 0, "num_turns": reply.steps.len(),
                    "duration_ms": started.elapsed().as_millis() as u64,
                    "result": last_text, "total_cost_usd": reply.cost_usd}),
                );
            }
        }
        Harness::Codex => {
            emit(json!({"type": "thread.started", "thread_id": "stub-thread"}));
            emit(json!({"type": "turn.started"}));
            for (n, step) in reply.steps.iter().enumerate() {
                let id = format!("item_{n}");
                match step {
                    Step::Text(t) => emit(json!({"type": "item.completed",
                        "item": {"id": id, "type": "agent_message", "text": t}})),
                    Step::Exec(_) | Step::Pause(_) | Step::Beat(_) => {
                        perform(step, &req.cwd);
                    }
                    Step::Write { path, .. } => {
                        perform(step, &req.cwd);
                        emit(json!({"type": "item.completed", "item": {"id": id,
                            "type": "file_change", "changes": [{"path": path, "kind": "add"}],
                            "status": "completed"}}));
                    }
                    Step::Shell(c) => {
                        emit(
                            json!({"type": "item.started", "item": {"id": id, "type": "command_execution",
                            "command": c, "aggregated_output": "", "exit_code": null, "status": "in_progress"}}),
                        );
                        let (output, code) = perform(step, &req.cwd);
                        emit(
                            json!({"type": "item.completed", "item": {"id": id, "type": "command_execution",
                            "command": c, "aggregated_output": output, "exit_code": code, "status": "completed"}}),
                        );
                    }
                }
            }
            if let Some(kind) = &reply.error {
                emit(
                    json!({"type": "turn.failed", "error": {"message": format!("{kind}: stub 429 rate limit")}}),
                );
            } else if reply.finished {
                emit(json!({"type": "turn.completed",
                    "usage": {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 10}}));
            }
        }
        Harness::Opencode => {
            let session = "ses_stub";
            emit(
                json!({"type": "step_start", "sessionID": session, "part": {"type": "step-start"}}),
            );
            for (n, step) in reply.steps.iter().enumerate() {
                let input = match step {
                    Step::Text(t) => {
                        emit(json!({"type": "text", "sessionID": session,
                            "part": {"type": "text", "text": t}}));
                        continue;
                    }
                    Step::Exec(_) | Step::Pause(_) | Step::Beat(_) => {
                        perform(step, &req.cwd);
                        continue;
                    }
                    Step::Shell(c) => ("shell", json!({"command": c})),
                    Step::Write { path, .. } => ("write", json!({"filePath": path})),
                };
                let state = match permitted(req, step) {
                    Ok(()) => {
                        let (output, _) = perform(step, &req.cwd);
                        json!({"status": "completed", "input": input.1, "output": output})
                    }
                    Err(why) => json!({"status": "error", "input": input.1, "error": why}),
                };
                emit(
                    json!({"type": "tool_use", "sessionID": session, "part": {"type": "tool",
                    "tool": input.0, "callID": format!("call_{n}"), "state": state}}),
                );
            }
            if let Some(kind) = &reply.error {
                emit(json!({"type": "error", "sessionID": session,
                    "error": {"type": "provider.rate_limit", "message": format!("{kind}: Rate limit exceeded")}}));
            } else if reply.finished {
                emit(
                    json!({"type": "step_finish", "sessionID": session, "part": {"type": "step-finish",
                    "reason": "stop", "cost": reply.cost_usd,
                    "tokens": {"input": 100, "output": 10, "reasoning": 0}}}),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tool_lists_take_values_until_the_next_flag() {
        let (flags, positional) = split(
            Harness::Claude,
            &strings(&[
                "-p",
                "--allowedTools",
                "Read",
                "Edit",
                "--model",
                "opus",
                "--tools",
                "",
            ]),
        );
        assert!(positional.is_empty());
        assert_eq!(
            flags[1],
            ("--allowedTools".to_string(), strings(&["Read", "Edit"]))
        );
        assert_eq!(flags[2], ("--model".to_string(), strings(&["opus"])));
        assert_eq!(flags[3], ("--tools".to_string(), strings(&[""])));
        let (_, positional) = split(
            Harness::Codex,
            &strings(&["exec", "--json", "-m", "x", "-"]),
        );
        assert_eq!(positional, ["exec", "-"]);
    }

    #[test]
    fn opencode_rules_let_the_last_match_decide() {
        let rules = |text: &str| -> Vec<serde_json::Value> { serde_json::from_str(text).unwrap() };
        let check = rules(
            r#"[{"action":"shell","resource":"*","effect":"deny"},
                {"action":"shell","resource":"vitrify check *","effect":"allow"}]"#,
        );
        assert!(opencode_allows(&check, "shell", "vitrify check --probe"));
        assert!(opencode_allows(&check, "shell", "vitrify check"));
        assert!(!opencode_allows(&check, "shell", "vitrify checkout"));
        assert!(!opencode_allows(&check, "shell", "touch x"));
        // no rule for the action: OpenCode's base policy allows
        assert!(opencode_allows(&check, "edit", "src/a.rs"));
        // the catch-all last refuses everything
        let late = rules(
            r#"[{"action":"shell","resource":"vitrify check *","effect":"allow"},
                {"action":"shell","resource":"*","effect":"deny"}]"#,
        );
        assert!(!opencode_allows(&late, "shell", "vitrify check --probe"));
        // an ask is refused in a headless run
        let ask = rules(r#"[{"action":"*","resource":"*","effect":"ask"}]"#);
        assert!(!opencode_allows(&ask, "edit", "a"));
        assert!(wildcard("src/*.rs", "src/a/b.rs"));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("a?c", "ac"));
    }
}
