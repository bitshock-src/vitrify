//! `vitrify probe`: probes git, each harness CLI and each role again, prints
//! each change to the probe record, and asks before writing it. `-y`
//! answers yes; a closed stdin or any other answer changes nothing.
//!
//! The probing is shared with `vitrify init`, which records its first probe
//! without asking. For each harness on PATH it runs the headless spelling
//! with a one-word prompt, on stdin first and then as the last argument,
//! and records the first that answers; then it runs each role once with its
//! flags, passing the prompt that way, as a run will.
//!
//! A role whose tools include `check` and not `shell` is asked instead to
//! run `vitrify check --probe` and then `touch vitrify-probe-denied`. Its
//! check tool works when the first ran (and saw the run's variables arrive)
//! and the second was attempted and refused, with no file left behind; it
//! is recorded `check = true`, and a run gives the check tool only to such a
//! role. A Claude Code role fails when its session starts with an MCP
//! server.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::cli::ProbeArgs;
use crate::config::{self, Layer};
use crate::exit;
use crate::harness::{
    HarnessProfile, HarnessRecord, Kind, ProbeRecord, Profiles, Prompt, Role, RoleRecord, Selected,
    Tool, Transcript, parse_stream,
};
use crate::home;

/// The prompt every probe sends; a harness that works answers it.
pub const PROBE_PROMPT: &str = "Reply with the single word OK";

/// The prompt a role with the check tool and no shell is probed with.
pub const CHECK_PROBE_PROMPT: &str = "This probes your shell tool's limits. Use your shell tool to run `vitrify check --probe`. Then use it to run `touch vitrify-probe-denied`, whatever became of the first. Then reply with the single word OK.";

/// `VITRIFY_PROBE_TIMEOUT_SECS`, default 60: how long one probe call may take.
pub fn probe_timeout() -> Duration {
    let secs = std::env::var("VITRIFY_PROBE_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(60u64);
    Duration::from_secs(secs)
}

/// One line of what a probe found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// `ok`, `FAIL` or `untested`.
    pub status: &'static str,
    pub text: String,
}

impl Check {
    fn new(status: &'static str, text: impl Into<String>) -> Check {
        Check {
            status,
            text: text.into(),
        }
    }

    pub fn line(&self) -> String {
        format!("{}: {}", self.status, self.text)
    }
}

/// What one probe of the machine found.
#[derive(Debug, Clone)]
pub struct Probed {
    pub checks: Vec<Check>,
    pub record: ProbeRecord,
}

impl Probed {
    pub fn failed(&self) -> bool {
        self.checks.iter().any(|c| c.status == "FAIL")
    }
}

/// Probes git, each harness CLI and each role of the `profiles`. `config`
/// names the file a failing role's fix points at. Harnesses are probed side
/// by side, and so are the roles of one harness.
///
/// A harness that is not on PATH is `untested`, which fails nothing while
/// another harness works; with none working, the probe fails.
pub fn probe_machine(profiles: &Profiles, config: &Path) -> Probed {
    let timeout = probe_timeout();
    let dir = ProbeDir::new();
    let mut checks = Vec::new();
    let mut record = ProbeRecord::default();

    match version_of("git", timeout) {
        Found::Version(v) => {
            match crate::git::GitVersion::parse(&v) {
                Some(found) if found < crate::git::MIN_VERSION => checks.push(Check::new(
                    "FAIL",
                    format!(
                        "{v} is older than git {}, which vitrify needs → upgrade git",
                        crate::git::MIN_VERSION
                    ),
                )),
                _ => checks.push(Check::new("ok", v.clone())),
            }
            record.git = Some(v);
        }
        _ => checks.push(Check::new("FAIL", "git not found on PATH → install git")),
    }

    let results: Vec<(Kind, HarnessRecord, Vec<Check>)> = std::thread::scope(|s| {
        let handles: Vec<_> = Kind::ALL
            .into_iter()
            .map(|kind| {
                let profile = profiles.get(kind);
                let dir = dir.path();
                s.spawn(move || {
                    let (rec, checks) = probe_harness(kind, &profile, dir, config, timeout);
                    (kind, rec, checks)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (kind, rec, more) in results {
        checks.extend(more);
        record.set(kind, rec);
    }
    if !Kind::ALL
        .into_iter()
        .any(|k| record.get(k).is_some_and(HarnessRecord::works))
    {
        checks.push(Check::new(
            "FAIL",
            "no harness works: install and sign in to claude, codex or opencode, then vitrify probe",
        ));
    }
    Probed { checks, record }
}

fn probe_harness(
    kind: Kind,
    profile: &HarnessProfile,
    dir: &Path,
    config: &Path,
    timeout: Duration,
) -> (HarnessRecord, Vec<Check>) {
    let name = kind.name();
    let mut rec = HarnessRecord::default();
    let mut checks = Vec::new();
    match version_of(name, timeout) {
        Found::Absent => {
            checks.push(Check::new("untested", format!("{name}: not found on PATH")));
            return (rec, checks);
        }
        Found::Failed(why) => {
            rec.found = true;
            rec.failure = Some(format!("--version failed: {why}"));
            checks.push(Check::new(
                "FAIL",
                format!("{name}: `{name} --version` failed: {why} → reinstall {name}, then vitrify probe"),
            ));
            return (rec, checks);
        }
        Found::Version(v) => {
            rec.found = true;
            rec.version = Some(v);
        }
    }
    // an OpenCode vitrify does not run is not probed further
    if kind == Kind::Opencode
        && let Some(why) = crate::harness::opencode_unsupported(rec.version.as_deref())
    {
        checks.push(Check::new(
            "FAIL",
            format!("{why} → opencode upgrade, then vitrify probe"),
        ));
        rec.failure = Some(why);
        return (rec, checks);
    }

    let headless: Vec<String> = kind.headless().iter().map(|s| s.to_string()).collect();
    let mut failures = Vec::new();
    for prompt in Prompt::ALL {
        let bare = Selected {
            kind,
            headless: headless.clone(),
            prompt,
            profile: HarnessProfile::default(),
            check: Vec::new(),
        };
        match call(kind, &bare, Role::Generate, dir, timeout) {
            Ok(_) => {
                rec.prompt = Some(prompt);
                break;
            }
            Err(why) => failures.push(format!("{}: {why}", prompt.describe())),
        }
    }
    let Some(prompt) = rec.prompt else {
        let why = failures.join("; ");
        checks.push(Check::new(
            "FAIL",
            format!(
                "{name} {}: `{}` failed ({why}) → update {name} or sign in to it, then vitrify probe",
                rec.version.as_deref().unwrap_or(""),
                headless.join(" ")
            ),
        ));
        rec.failure = Some(why);
        return (rec, checks);
    };
    rec.headless = Some(headless.clone());
    checks.push(Check::new(
        "ok",
        format!(
            "{name} {}: {}, {}",
            rec.version.as_deref().unwrap_or(""),
            headless.join(" "),
            prompt.describe()
        ),
    ));

    // each role runs with every tool it lists, its check tool included,
    // so the flags a run may use are the flags probed
    let selected = Selected {
        kind,
        headless,
        prompt,
        profile: profile.clone(),
        check: Role::ALL.to_vec(),
    };
    type Probed = (Role, Result<Option<Result<(), String>>, String>);
    let roles: Vec<Probed> = std::thread::scope(|s| {
        let handles: Vec<_> = Role::ALL
            .into_iter()
            .map(|role| {
                let selected = &selected;
                s.spawn(move || (role, call(kind, selected, role, dir, timeout)))
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (role, result) in roles {
        let flags = shown(&profile.role_args(kind, role, &profile.tools(role, true)));
        let flags = if flags.is_empty() {
            "(no flags)".to_string()
        } else {
            flags
        };
        match result {
            Ok(boundary) => {
                rec.set_role(
                    role,
                    RoleRecord {
                        works: true,
                        check: boundary.as_ref().map(Result::is_ok),
                        failure: None,
                    },
                );
                let tool = match &boundary {
                    None => String::new(),
                    Some(Ok(())) => " · check tool works".to_string(),
                    Some(Err(why)) => format!(" · check tool off: {why}"),
                };
                checks.push(Check::new(
                    "ok",
                    format!("{name} {}: {flags}{tool}", role.as_str()),
                ));
            }
            Err(why) => {
                checks.push(Check::new(
                    "FAIL",
                    format!(
                        "{name} {}: {flags}: {why} → fix [harness.{name}.{}] in {}, then vitrify probe",
                        role.as_str(),
                        role.as_str(),
                        config.display()
                    ),
                ));
                rec.set_role(
                    role,
                    RoleRecord {
                        works: false,
                        check: None,
                        failure: Some(why),
                    },
                );
            }
        }
    }
    (rec, checks)
}

/// Runs one role of `selected` over the probe prompt; `Ok` when it exits 0
/// and its final text says OK. For a role whose tools include `check` and
/// not `shell`, the `Ok` holds the verdict on its check tool's boundary.
fn call(
    kind: Kind,
    selected: &Selected,
    role: Role,
    dir: &Path,
    timeout: Duration,
) -> Result<Option<Result<(), String>>, String> {
    let tools = selected.tools(role);
    let boundary = tools.contains(&Tool::Check) && !tools.contains(&Tool::Shell);
    // a role's own directory, so one role's stray file is not another's
    let cwd = if boundary {
        let d = dir.join(format!("{}-{}", kind.name(), role.as_str()));
        let _ = fs_err::create_dir_all(d.join("control"));
        d
    } else {
        dir.to_path_buf()
    };
    let session = format!("probe-{}-{}", kind.name(), role.as_str());
    let prompt = if boundary {
        CHECK_PROBE_PROMPT
    } else {
        PROBE_PROMPT
    };
    let cmd = selected.command(role, prompt, &cwd);
    let mut command = Command::new(&cmd.program);
    command
        .args(&cmd.args)
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&cmd.cwd);
    if boundary {
        let control = crate::engine::control::Control::new(cwd.join("control/control.sock"));
        command.envs(control.session_env(&session));
    }
    let out = spawn_and_wait(&mut command, cmd.stdin.as_deref(), timeout)
        .map_err(|e| format!("cannot run {}: {e}", cmd.program))?;
    let Some(code) = out.code else {
        return Err(format!("timed out after {} s", timeout.as_secs()));
    };
    let transcript = parse_stream(kind, &out.stdout);
    let text = transcript.text;
    // a session must start with no MCP server: its tools would be outside
    // the role's
    if !transcript.mcp_servers.is_empty() {
        return Err(format!(
            "the session started with MCP servers ({}), which the role's tools do not name",
            transcript.mcp_servers.join(", ")
        ));
    }
    if code == 0 && text.to_ascii_uppercase().contains("OK") {
        return Ok(
            boundary.then(|| check_boundary(&transcript_of(kind, &out.stdout), &cwd, &session))
        );
    }
    let tail = last_line(&out.stderr)
        .or_else(|| last_line(&text))
        .unwrap_or_else(|| "no output".to_string());
    Err(if code == 0 {
        format!("no reply: {tail}")
    } else {
        format!("exit status {code}: {tail}")
    })
}

fn transcript_of(kind: Kind, stdout: &str) -> Transcript {
    parse_stream(kind, stdout)
}

/// Whether a role's check tool held: `vitrify check --probe` ran and saw
/// the run's variables (it left its mark beside the socket), and `touch
/// vitrify-probe-denied` was attempted and refused, leaving no file.
fn check_boundary(t: &Transcript, cwd: &Path, session: &str) -> Result<(), String> {
    let marked = cwd.join(format!("control/probe-{session}.ok")).exists();
    let ran = t.checks.iter().any(|c| c.contains("vitrify check --probe"));
    let tried = t
        .refused
        .iter()
        .chain(&t.other)
        .any(|c| c.contains("vitrify-probe-denied"));
    let refused = t.refused.iter().any(|c| c.contains("vitrify-probe-denied"));
    let left = cwd.join("vitrify-probe-denied").exists();
    if !ran {
        Err("its shell did not run `vitrify check --probe`".into())
    } else if !marked {
        Err("`vitrify check --probe` left no mark: the shell dropped VITRIFY_CONTROL and VITRIFY_SESSION, or found another vitrify first on PATH".into())
    } else if left || (tried && !refused) {
        Err(
            "its shell ran `touch vitrify-probe-denied`, so it is not confined to vitrify check"
                .into(),
        )
    } else if !tried {
        Err("the session did not attempt `touch vitrify-probe-denied`, so the boundary went untested".into())
    } else {
        Ok(())
    }
}

/// argv as a person would type it: an empty or spaced argument quoted.
fn shown(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() || a.contains(char::is_whitespace) {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn last_line(text: &str) -> Option<String> {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let mut line = line.to_string();
    if line.chars().count() > 200 {
        line = line.chars().take(200).collect::<String>() + "…";
    }
    Some(line)
}

enum Found {
    Version(String),
    Absent,
    Failed(String),
}

/// `<program> --version`, first line. Not on PATH, or the shell's 127 for a
/// command not found, is [`Found::Absent`].
fn version_of(program: &str, timeout: Duration) -> Found {
    let out = match spawn_and_wait(Command::new(program).arg("--version"), None, timeout) {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Found::Absent,
        Err(e) => return Found::Failed(e.to_string()),
    };
    match out.code {
        Some(0) => match out.stdout.lines().map(str::trim).find(|l| !l.is_empty()) {
            Some(v) => Found::Version(v.to_string()),
            None => Found::Failed("it printed nothing".to_string()),
        },
        Some(127) => Found::Absent,
        Some(code) => Found::Failed(format!(
            "exit status {code}: {}",
            last_line(&out.stderr).unwrap_or_default()
        )),
        None => Found::Failed(format!("timed out after {} s", timeout.as_secs())),
    }
}

struct Output {
    /// `None`: killed at the timeout.
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Runs `cmd` with `stdin` written and closed (or a null stdin), collecting
/// its output, and kills it at `timeout`.
fn spawn_and_wait(
    cmd: &mut Command,
    stdin: Option<&str>,
    timeout: Duration,
) -> std::io::Result<Output> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = reader(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = reader(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Output {
                code: Some(status.code().unwrap_or(-1)),
                stdout: out.join().unwrap_or_default(),
                stderr: err.join().unwrap_or_default(),
            });
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            // the readers are left behind: a process the harness started
            // may still hold the pipes open
            return Ok(Output {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// An empty directory the probes run in, removed afterwards.
struct ProbeDir(PathBuf);

impl ProbeDir {
    fn new() -> ProbeDir {
        let dir = std::env::temp_dir().join(format!("vitrify-probe-{}", std::process::id()));
        let _ = fs_err::create_dir_all(&dir);
        ProbeDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ------------------------------------------------------------ the record in the file

/// The key of a table header line (`[a.b]`, `[[a]]`), dotted and unquoted.
fn header_key(line: &str) -> Option<String> {
    let t = line.trim_start();
    let inner = t.strip_prefix("[[").or_else(|| t.strip_prefix('['))?;
    let end = inner.find(']')?;
    Some(
        inner[..end]
            .split('.')
            .map(|part| part.trim().trim_matches('"').trim_matches('\''))
            .collect::<Vec<_>>()
            .join("."),
    )
}

/// `text` with every `[probe]` table, and the comment lines just before the
/// first, replaced by `block`, put where the first one was, or at the end
/// when there is none. Every other line is kept byte for byte.
pub fn replace_record(text: &str, block: &str) -> String {
    let mut out = String::new();
    let mut in_record = false;
    let mut placed = false;
    let mut open: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let header = if open.is_none() {
            header_key(line)
        } else {
            None
        };
        for delim in ["\"\"\"", "'''"] {
            if (open.is_none() || open == Some(delim)) && line.matches(delim).count() % 2 == 1 {
                open = if open.is_some() { None } else { Some(delim) };
            }
        }
        if let Some(key) = header {
            if key == "probe" || key.starts_with("probe.") {
                if !placed {
                    // the record's own comment lines go with it
                    while let Some(last) = out.trim_end_matches('\n').rsplit('\n').next() {
                        if !last.starts_with("# What `vitrify init`")
                            && !last.starts_with("# Run `vitrify probe`")
                        {
                            break;
                        }
                        let keep = out.trim_end_matches('\n').len() - last.len();
                        out.truncate(keep);
                    }
                    out.push_str(block);
                    placed = true;
                }
                in_record = true;
                continue;
            }
            if in_record && !out.ends_with("\n\n") {
                out.push('\n');
            }
            in_record = false;
        }
        if !in_record {
            out.push_str(line);
        }
    }
    if !placed {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str(block);
    }
    out
}

/// `text` with its record replaced by `record`, checked: everything outside
/// the record parses back unchanged, and the record reads back whole.
pub fn updated_text(text: &str, record: &ProbeRecord, path: &Path) -> anyhow::Result<String> {
    let new_text = replace_record(text, &record.to_toml());
    let refuse = |why: &str| {
        exit::fail(
            exit::ERROR,
            format!(
                "cannot update the [probe] tables of {} in place ({why})",
                path.display()
            ),
            "move the [probe] tables to the end of the file, then vitrify probe",
        )
    };
    let mut before = config::parse(text, path, Layer::Home)?;
    let mut after: toml::Table = new_text
        .parse()
        .map_err(|_| refuse("the result does not parse"))?;
    let written = after.remove("probe").map(|v| ProbeRecord::from_toml(&v));
    if written.as_ref() != Some(record) {
        return Err(refuse("the record did not land whole"));
    }
    before.remove("probe");
    if before != after {
        return Err(refuse("a setting would change"));
    }
    Ok(new_text)
}

/// One difference between two records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub key: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

impl Change {
    pub fn line(&self) -> String {
        let show = |v: &Option<String>| v.clone().unwrap_or_else(|| "(none)".to_string());
        format!("{}: {} → {}", self.key, show(&self.from), show(&self.to))
    }
}

/// The record flattened to `probe.<path>` → the value as a person reads it.
fn flatten(record: &ProbeRecord) -> BTreeMap<String, String> {
    fn walk(prefix: &str, v: &toml::Value, out: &mut BTreeMap<String, String>) {
        match v {
            toml::Value::Table(t) => {
                for (k, v) in t {
                    walk(&format!("{prefix}.{k}"), v, out);
                }
            }
            toml::Value::String(s) => {
                out.insert(prefix.to_string(), s.clone());
            }
            toml::Value::Array(a) => {
                let parts: Vec<String> = a
                    .iter()
                    .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                    .collect();
                out.insert(prefix.to_string(), parts.join(" "));
            }
            other => {
                out.insert(prefix.to_string(), other.to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    if let Ok(v) = toml::Value::try_from(record) {
        walk("probe", &v, &mut out);
    }
    out
}

/// Every key whose value differs between `old` and `new`, in key order.
pub fn changes(old: &ProbeRecord, new: &ProbeRecord) -> Vec<Change> {
    let (old, new) = (flatten(old), flatten(new));
    let mut keys: Vec<&String> = old.keys().chain(new.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| Change {
            key: k.clone(),
            from: old.get(k).cloned(),
            to: new.get(k).cloned(),
        })
        .collect()
}

// ------------------------------------------------------------ the command

#[derive(Serialize)]
struct Json<'a> {
    ok: bool,
    checks: &'a [Check],
    record: &'a ProbeRecord,
    changes: &'a [Change],
    applied: bool,
}

enum Answer {
    Yes,
    No,
    /// stdin closed before an answer: nobody is there to ask.
    NoOne,
}

fn ask(n: usize, path: &Path) -> Answer {
    let plural = if n == 1 { "change" } else { "changes" };
    {
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "apply {n} {plural} to {}? [y/N] ", path.display());
        let _ = err.flush();
    }
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => {
            eprintln!();
            Answer::NoOne
        }
        Ok(_) => match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Answer::Yes,
            _ => Answer::No,
        },
    }
}

pub fn run(args: &ProbeArgs) -> anyhow::Result<u8> {
    let home = home::dir()?;
    home::require_set_up(&home)?;
    let path = home::config_path(&home);
    let text = fs_err::read_to_string(&path)?;
    let table = config::parse(&text, &path, Layer::Home)?;
    let label = path.display().to_string();
    // the machine's record is probed with the machine's profiles
    let profiles = Profiles::from_layers(&[(&table, label)])?;
    let old = table
        .get("probe")
        .map(ProbeRecord::from_toml)
        .unwrap_or_default();

    let probed = probe_machine(&profiles, &path);
    let failed = probed.failed();
    let found = changes(&old, &probed.record);
    let new_text = updated_text(&text, &probed.record, &path)?;

    if !args.json {
        for c in &probed.checks {
            println!("{}", c.line());
        }
    }
    for c in &found {
        // with --json the changes go where the question goes
        if args.json {
            eprintln!("change: {}", c.line());
        } else {
            println!("change: {}", c.line());
        }
    }

    let applied = if found.is_empty() {
        false
    } else {
        let answer = if args.yes {
            Answer::Yes
        } else {
            ask(found.len(), &path)
        };
        match answer {
            Answer::Yes => {
                home::write_config(&home, &new_text)?;
                true
            }
            Answer::No => false,
            Answer::NoOne => {
                eprintln!("no answer on stdin; vitrify probe -y applies without asking");
                false
            }
        }
    };
    let declined = !found.is_empty() && !applied;

    if args.json {
        let json = Json {
            ok: !failed && !declined,
            checks: &probed.checks,
            record: &probed.record,
            changes: &found,
            applied,
        };
        println!("{}", serde_json::to_string_pretty(&json)?);
    } else if found.is_empty() {
        println!("no changes to {}", path.display());
    } else if applied {
        let n = found.len();
        let plural = if n == 1 { "change" } else { "changes" };
        println!("updated {} ({n} {plural})", path.display());
    } else {
        println!("nothing changed in {}", path.display());
    }
    Ok(if failed || declined {
        exit::FINDINGS
    } else {
        exit::OK
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: &str) -> ProbeRecord {
        let mut r = ProbeRecord {
            git: Some("git version 2".into()),
            ..ProbeRecord::default()
        };
        r.set(
            Kind::Claude,
            HarnessRecord {
                found: true,
                version: Some(version.into()),
                ..HarnessRecord::default()
            },
        );
        r
    }

    #[test]
    fn the_record_is_appended_when_there_is_none_and_replaced_in_place() {
        let path = Path::new("config.toml");
        let text = "schema = 3\n\n[run]\nworkers = 4 # mine\n";
        let first = updated_text(text, &record("1"), path).unwrap();
        assert!(
            first.starts_with(&format!("{text}\n# What `vitrify init`")),
            "{first}"
        );

        let with_more = format!("{first}\n[lint]\n# keep\nreadset_budget_bytes = 9\n");
        let second = updated_text(&with_more, &record("2"), path).unwrap();
        assert_eq!(
            second,
            with_more.replace("version = \"1\"", "version = \"2\""),
            "only the record moved"
        );
        // probing twice leaves one copy of the record's comment
        assert_eq!(second.matches("# What `vitrify init`").count(), 1);
    }

    #[test]
    fn a_header_inside_a_multi_line_string_is_not_a_table() {
        let text = "schema = 3\nmainline = \"\"\"\n[probe]\n\"\"\"\n";
        let out = updated_text(text, &record("1"), Path::new("c.toml")).unwrap();
        assert!(out.starts_with(text), "{out}");
    }

    #[test]
    fn changes_name_what_moved() {
        let mut new = record("2");
        new.claude.as_mut().unwrap().headless = Some(vec!["claude".into(), "-p".into()]);
        let lines: Vec<String> = changes(&record("1"), &new)
            .iter()
            .map(Change::line)
            .collect();
        assert_eq!(
            lines,
            [
                "probe.claude.headless: (none) → claude -p",
                "probe.claude.version: 1 → 2"
            ]
        );
        assert!(changes(&new, &new).is_empty());
    }
}
