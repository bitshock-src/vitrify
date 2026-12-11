//! The stub-worker as a session, run directly: a tiny SDD
//! bundle in a worktree, a reference tree and defects beside it, and every
//! scripted action.

mod setup_kit;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vitrify_cli::harness::{self, Kind};
use vitrify_core::prompt::{self, Outcome};

struct Bed {
    _tmp: tempfile::TempDir,
    bin: PathBuf,
    wt: PathBuf,
    reference: PathBuf,
    state: PathBuf,
    log: PathBuf,
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(root: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(root.join(rel)).ok()
}

fn bed() -> Bed {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (bin, wt) = (root.join("bin"), root.join("wt"));
    let fx = root.join("fx");
    setup_kit::stub_bin(&bin, &["claude", "codex", "opencode"]);
    write(
        &wt,
        "specs/calc/sdd.md",
        "---\nsdd: calc\ntitle: Calc\nschema_version: 4.0\n---\n\n## Overview\n",
    );
    write(
        &wt,
        "specs/calc/units/U-001-add.md",
        "---\nunit: U-001\ntitle: Add\nowns: [src/calc/add.py, \"tests/gen/**\"]\nconsumes: []\n---\n",
    );
    write(
        &wt,
        "specs/other/sdd.md",
        "---\nsdd: other\ntitle: Other\n---\n",
    );
    write(
        &fx,
        "reference/src/calc/add.py",
        "def add(a, b):\n    return a + b\n",
    );
    write(
        &fx,
        "reference/tests/gen/test_add.py",
        "assert add(1, 2) == 3\n",
    );
    write(&fx, "reference/src/calc/mul.py", "not owned\n");
    write(
        &fx,
        "defects/row/src/calc/add.py",
        "def add(a, b):\n    return a - b\n",
    );
    Bed {
        _tmp: tmp,
        bin,
        wt,
        reference: fx.join("reference"),
        state: root.join("state"),
        log: root.join("stub.log"),
    }
}

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn transcript(&self) -> harness::Transcript {
        harness::parse_stream(Kind::Claude, &self.stdout)
    }

    fn report(&self) -> prompt::SessionReport {
        prompt::parse_report(&self.transcript().text).unwrap()
    }

    /// The paths the stream shows a Write tool call for.
    fn writes(&self) -> Vec<String> {
        self.stdout
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .flat_map(|v| {
                v.pointer("/message/content")
                    .and_then(|c| c.as_array())
                    .cloned()
                    .unwrap_or_default()
            })
            .filter(|b| b["type"] == "tool_use" && b["name"] == "Write")
            .map(|b| b["input"]["file_path"].as_str().unwrap().to_string())
            .collect()
    }
}

impl Bed {
    fn run_as(&self, cli: &str, args: &[&str], prompt: &str, script: &str) -> Ran {
        let mut c = Command::new(self.bin.join(cli));
        c.args(args)
            .current_dir(&self.wt)
            .env("STUB_REFERENCE", &self.reference)
            .env("STUB_STATE", &self.state)
            .env("STUB_LOG", &self.log)
            .env("STUB_SCRIPT", script)
            .env_remove("STUB_DEFECTS")
            .env_remove("STUB_COST_USD")
            .env_remove("STUB_RUN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(prompt.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        Ran {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn claude(&self, prompt: &str, script: &str) -> Ran {
        self.run_as(
            "claude",
            &["-p", "--output-format", "stream-json", "--verbose"],
            prompt,
            script,
        )
    }

    fn generate(&self, script: &str) -> Ran {
        self.claude("vitrify generate calc:U-001\n\nthe brief\n", script)
    }

    fn sdd_repair(&self, script: &str) -> Ran {
        self.claude("vitrify repair calc\n\nthe brief\n", script)
    }

    fn log_lines(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|l| l.split(' ').map(str::to_string).collect())
            .collect()
    }
}

#[test]
fn without_a_rule_a_session_copies_its_owned_reference_files() {
    let b = bed();
    let ran = b.generate("");
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(
        read(&b.wt, "src/calc/add.py").unwrap(),
        "def add(a, b):\n    return a + b\n"
    );
    assert!(read(&b.wt, "tests/gen/test_add.py").is_some());
    assert!(read(&b.wt, "src/calc/mul.py").is_none(), "not owned");
    assert_eq!(ran.writes(), ["src/calc/add.py", "tests/gen/test_add.py"]);
    let t = ran.transcript();
    assert_eq!(t.cost_usd, Some(0.01));
    assert!(t.commands().is_empty());
    let r = ran.report();
    assert_eq!((r.unit(), r.outcome), (Some("U-001"), Outcome::Done));
    // every line of the stream is one JSON object, init first, result last
    let events: Vec<serde_json::Value> = ran
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(events[0]["subtype"], "init");
    assert!(
        events[0]["session_id"]
            .as_str()
            .unwrap()
            .starts_with("stub-")
    );
    let last = events.last().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["is_error"].as_bool()),
        (Some("result"), Some(false))
    );
}

#[test]
fn attempts_count_across_roles_and_pick_their_rule() {
    let b = bed();
    let script = "calc:U-001#1=noop;calc:U-001#*=defect:row";
    b.generate(script);
    assert!(
        read(&b.wt, "src/calc/add.py").is_none(),
        "attempt 1 is a noop"
    );
    let ran = b.claude("vitrify repair calc:U-001\n", script);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    // attempt 2: the defect in place of the reference file, the rest copied
    assert!(read(&b.wt, "src/calc/add.py").unwrap().contains("a - b"));
    assert!(read(&b.wt, "tests/gen/test_add.py").is_some());
    assert!(b.state.join("calc-U-001-1").exists() && b.state.join("calc-U-001-2").exists());
    let log = b.log_lines();
    let shape: Vec<(String, String, String, String)> = log
        .iter()
        .map(|l| (l[0].clone(), l[1].clone(), l[2].clone(), l[3].clone()))
        .collect();
    let s = |a: &str, b: &str, n: &str| (a.into(), b.into(), "calc:U-001".into(), n.into());
    assert_eq!(
        shape,
        [
            s("start", "generate", "1"),
            s("end", "generate", "1"),
            s("start", "repair", "2"),
            s("end", "repair", "2")
        ]
    );
    assert!(log.iter().all(|l| l[4].parse::<u128>().is_ok()));
}

#[test]
fn outside_writes_and_shell_runs_with_a_tool_call_exec_without() {
    let b = bed();
    let ran = b.generate(
        "calc:U-001#1=copy+outside:tests/test_cli.py,specs/calc/sdd.md+shell:echo hi > shell.txt+exec:echo quiet > exec.txt",
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(read(&b.wt, "tests/test_cli.py").is_some());
    assert!(
        read(&b.wt, "specs/calc/sdd.md")
            .unwrap()
            .contains("written by the stub")
    );
    assert_eq!(read(&b.wt, "shell.txt").unwrap(), "hi\n");
    assert_eq!(read(&b.wt, "exec.txt").unwrap(), "quiet\n");
    assert_eq!(ran.transcript().other, ["echo hi > shell.txt"]);
    assert!(ran.stdout.contains("tool_result"));
    assert!(!ran.stdout.contains("exec.txt"), "exec logs no tool call");
}

#[test]
fn questions_environment_and_elsewhere_report_blocked() {
    let b = bed();
    let r = b
        .generate("calc:U-001#*=question:Which rounding?+question:Signed?")
        .report();
    assert_eq!(r.outcome, Outcome::Blocked);
    let asked: Vec<&str> = r.questions.iter().map(|q| q.question.as_str()).collect();
    assert_eq!(asked, ["Which rounding?", "Signed?"]);
    let r = b
        .generate("calc:U-001#*=environment:python3 is missing")
        .report();
    assert_eq!(
        (r.outcome, r.questions.len(), r.environment.as_deref()),
        (Outcome::Blocked, 0, Some("python3 is missing"))
    );
    let r = b
        .generate("calc:U-001#*=copy+elsewhere:calc/errors.py lacks CODES+problem:a stray import+decide:kept a list")
        .report();
    assert_eq!(r.elsewhere.as_deref(), Some("calc/errors.py lacks CODES"));
    assert_eq!(r.problems, ["a stray import"]);
    assert_eq!(r.decisions, ["kept a list"]);
}

#[test]
fn silent_streams_everything_but_the_report_line() {
    let b = bed();
    let ran = b.generate("calc:U-001#*=copy+silent");
    assert_eq!(ran.code, 0);
    assert!(read(&b.wt, "src/calc/add.py").is_some());
    assert!(ran.stdout.lines().last().unwrap().contains("\"result\""));
    assert_eq!(
        prompt::parse_report(&ran.transcript().text),
        Err(prompt::ParseError::NoObject)
    );
}

#[test]
fn crash_exits_1_with_its_stderr_and_no_result() {
    let b = bed();
    let ran = b.generate("calc:U-001#*=crash");
    assert_eq!(ran.code, 1);
    assert_eq!(ran.stderr.trim(), "stub: crashed");
    assert!(!ran.stdout.contains("\"result\""));
}

#[test]
fn sleep_comes_first_and_the_cost_is_scripted() {
    let b = bed();
    let started = std::time::Instant::now();
    let mut c = Command::new(b.bin.join("claude"));
    c.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "vitrify generate calc:U-001",
    ])
    .current_dir(&b.wt)
    .env("STUB_REFERENCE", &b.reference)
    .env("STUB_SCRIPT", "calc:U-001#*=sleep:300+noop")
    .env("STUB_COST_USD", "0.25")
    .env_remove("STUB_STATE")
    .env_remove("STUB_LOG")
    .stdin(Stdio::null());
    let out = c.output().unwrap();
    assert!(started.elapsed().as_millis() >= 300);
    let t = harness::parse_stream(Kind::Claude, &String::from_utf8_lossy(&out.stdout));
    assert_eq!(t.cost_usd, Some(0.25));
    assert!(
        prompt::parse_report(&t.text).is_ok(),
        "the prompt came as the last argument"
    );
    assert!(
        read(&b.wt, "src/calc/add.py").is_none(),
        "noop changes nothing"
    );
}

#[test]
fn a_repair_of_a_whole_sdd_copies_every_unit_of_its_scope_and_reports_its_sdd() {
    let b = bed();
    let ran = b.sdd_repair("");
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(read(&b.wt, "src/calc/add.py").is_some());
    let r = ran.report();
    assert_eq!(r.subject, prompt::Subject::Sdd("calc".into()));
    assert_eq!(r.outcome, Outcome::Done);
    assert!(b.state.join("calc-repair-1").exists());
    assert_eq!(b.log_lines()[0][..4], ["start", "repair", "calc", "1"]);
    // its questions name the unit they park: the first unit, or the one
    // a question starts with
    let r = b
        .sdd_repair("calc:repair#*=question:Which rounding?+question:other:U-002 Which base?")
        .report();
    let named: Vec<Option<&str>> = r.questions.iter().map(|q| q.unit.as_deref()).collect();
    assert_eq!(named, [Some("calc:U-001"), Some("other:U-002")]);
    assert_eq!(r.questions[1].question, "Which base?");
}

#[test]
fn a_broken_script_fails_loudly() {
    let b = bed();
    let ran = b.generate("calc:U-001#*=cpy");
    assert_eq!(ran.code, 2);
    assert!(ran.stderr.contains("unknown action"), "{}", ran.stderr);
    let ran = b.claude("vitrify generate nosuch:U-001\n", "");
    assert_eq!(ran.code, 2);
    assert!(ran.stderr.contains("nosuch"), "{}", ran.stderr);
}

#[test]
fn other_prompts_keep_the_probe_behaviour() {
    let b = bed();
    let ran = b.claude("Reply with the single word OK", "");
    assert_eq!((ran.code, ran.transcript().text.as_str()), (0, "OK"));
    assert!(!b.log.exists(), "the probe is not a session");
    let ran = b.claude("vitrify brief author", "");
    assert_eq!(ran.code, 1);
}

#[test]
fn codex_and_opencode_streams_read_the_same() {
    let b = bed();
    let ran = b.run_as(
        "codex",
        &["exec", "--json", "--skip-git-repo-check"],
        "vitrify generate calc:U-001\n",
        "calc:U-001#*=copy+shell:true",
    );
    let t = harness::parse_stream(Kind::Codex, &ran.stdout);
    assert_eq!(t.other, ["true"]);
    assert!(prompt::parse_report(&t.text).is_ok(), "{}", ran.stdout);
    let ran = b.run_as(
        "opencode",
        &["run", "--format", "json", "vitrify generate calc:U-001"],
        "",
        "calc:U-001#*=noop",
    );
    let t = harness::parse_stream(Kind::Opencode, &ran.stdout);
    assert!(prompt::parse_report(&t.text).is_ok(), "{}", ran.stdout);
}
