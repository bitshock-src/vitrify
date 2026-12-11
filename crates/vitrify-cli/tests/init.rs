//! `vitrify init` with the stub-worker standing in for the harness CLIs:
//! it writes every default and a probe record, refuses an existing
//! `config.toml`, and fails when a role's flags are rejected.

mod setup_kit;

use predicates::prelude::*;
use setup_kit::{Machine, stdout};
use vitrify_cli::config::{self, DEFAULT_CONFIG};
use vitrify_cli::harness::{self, Kind, Prompt};

#[test]
fn init_on_an_empty_home_writes_every_default_and_a_probe_record() {
    let m = Machine::new(&["claude", "codex", "opencode"]);
    let out = m.vitrify().arg("init").output().unwrap();
    let text = stdout(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{text}{}",
        setup_kit::stderr(&out)
    );
    assert!(text.starts_with("ok: git version"), "{text}");
    assert!(
        text.contains(
            "ok: claude 2.1.332 (Claude Code): claude -p --output-format stream-json --verbose, prompt on stdin"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "ok: claude generate: --model opus --effort medium --tools Read,Write,Edit,Glob,Grep,Bash,Agent --allowedTools \"Read,Write,Edit,Glob,Grep,Bash(vitrify check *),Bash(vitrify note *),Agent\" --permission-mode dontAsk --strict-mcp-config · check tool works\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("ok: codex repair: -m gpt-6.2-sol -c model_reasoning_effort=\"high\" --sandbox workspace-write -c features.shell_tool=true\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "ok: opencode 2.4.6: opencode run --standalone --format json, prompt on stdin"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "ok: opencode generate: --model amazon-bedrock/global.amazon.ergo-1.0 · check tool works\n"
        ),
        "{text}"
    );
    assert!(
        text.trim_end()
            .ends_with("with every setting at its default and this probe"),
        "{text}"
    );

    // the shipped defaults byte for byte, then the record
    let written = m.config_text();
    assert!(written.starts_with(DEFAULT_CONFIG), "{written}");
    assert!(written.starts_with("schema = 3"));
    let table = m.config();
    assert_eq!(table["run"]["workers"].as_integer(), Some(20));
    assert_eq!(table["run"]["jobs"].as_integer(), Some(0));
    assert!(table["run"].get("session_timeout_minutes").is_none());
    assert!(table["run"].get("repair_attempts").is_none());
    assert_eq!(table["run"]["repair_cycles"].as_integer(), Some(5));
    assert_eq!(table["run"]["stall_seconds"].as_integer(), Some(300));
    assert_eq!(table["run"]["check_seconds"].as_integer(), Some(90));
    assert_eq!(
        table["lint"]["readset_budget_bytes"].as_integer(),
        Some(65536)
    );
    assert_eq!(
        table["harness"]["claude"]["generate"]["tools"],
        toml::Value::Array(vec!["files".into(), "check".into(), "agents".into()])
    );
    assert_eq!(
        table["harness"]["opencode"]["repair"]["model"].as_str(),
        Some("amazon-bedrock/global.amazon.ergo-1.0")
    );

    let probe = &table["probe"];
    assert!(probe["git"].as_str().unwrap().starts_with("git version"));
    let claude = &probe["claude"];
    assert_eq!(claude["found"].as_bool(), Some(true));
    assert_eq!(claude["version"].as_str(), Some("2.1.332 (Claude Code)"));
    assert_eq!(claude["prompt"].as_str(), Some("stdin"));
    for role in ["generate", "repair"] {
        assert_eq!(claude[role]["works"].as_bool(), Some(true), "{role}");
        assert_eq!(claude[role]["check"].as_bool(), Some(true), "{role}");
    }
    // Codex has no check tool to probe
    assert!(probe["codex"]["generate"].get("check").is_none());
    assert_eq!(probe["codex"]["prompt"].as_str(), Some("stdin"));
    assert_eq!(probe["opencode"]["prompt"].as_str(), Some("stdin"));

    // the file reads back as settings, profiles and a record a run can use
    let cfg = config::load(&m.home, None, &[]).unwrap();
    assert_eq!(cfg.settings, config::Settings::default());
    let selected = harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap();
    assert_eq!(selected.kind, Kind::Claude);
    assert_eq!(selected.prompt, Prompt::Stdin);
}

#[test]
fn init_refuses_an_existing_config() {
    let m = Machine::new(&["claude"]);
    m.set_up();
    let before = m.config_text();
    m.vitrify()
        .arg("init")
        .assert()
        .code(3)
        .stdout("")
        .stderr(predicate::str::contains(
            "config.toml exists: this machine is set up",
        ))
        .stderr(predicate::str::contains("→ vitrify probe checks it again"));
    assert_eq!(m.config_text(), before, "an existing file is never touched");
}

#[test]
fn the_role_flags_reach_the_harness_with_the_prompt_as_a_run_passes_it() {
    let mut m = Machine::new(&["claude", "opencode"]);
    let log = m.tmp.path().join("argv.jsonl");
    m.with_env("STUB_ARGV_LOG", log.to_str().unwrap());
    m.set_up();
    let calls: Vec<serde_json::Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let repair = calls
        .iter()
        .find(|c| {
            c["harness"] == "claude" && c["args"].as_array().unwrap().contains(&"high".into())
        })
        .expect("the repair role ran");
    let args: Vec<&str> = repair["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(
        args,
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
    assert_eq!(repair["prompt_via"], "stdin");
    // a role with the check tool and no shell is probed at its boundary
    let oc_generate = calls
        .iter()
        .find(|c| {
            c["harness"] == "opencode" && c["prompt"] == vitrify_cli::cmd::probe::CHECK_PROBE_PROMPT
        })
        .expect("opencode's generate role ran at its boundary");
    assert_eq!(oc_generate["prompt_via"], "stdin");
    assert_eq!(
        oc_generate["args"],
        serde_json::json!([
            "run",
            "--standalone",
            "--format",
            "json",
            "--model",
            "amazon-bedrock/global.amazon.ergo-1.0"
        ])
    );
}

#[test]
fn an_uninstalled_harness_is_untested_while_another_works() {
    let mut m = Machine::new(&["claude", "codex"]);
    m.with_env("STUB_ABSENT", "codex");
    let out = m.vitrify().args(["init", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", setup_kit::stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["record"]["claude"]["found"], true);
    assert_eq!(json["record"]["codex"]["found"], false);
    assert_eq!(json["record"]["opencode"]["found"], false);
    let checks = json["checks"].as_array().unwrap();
    assert!(
        checks.contains(
            &serde_json::json!({"status": "untested", "text": "codex: not found on PATH"})
        )
    );
    assert!(checks.iter().all(|c| c["status"] != "FAIL"), "{checks:?}");
    // the JSON record is what the file holds
    let table = m.config();
    let file_record: serde_json::Value =
        serde_json::to_value(harness::ProbeRecord::from_toml(&table["probe"])).unwrap();
    assert_eq!(file_record, json["record"]);
}

#[test]
fn no_working_harness_fails_init() {
    let m = Machine::new(&[]);
    m.vitrify()
        .arg("init")
        .assert()
        .code(2)
        .stdout(predicate::str::contains(
            "untested: claude: not found on PATH",
        ))
        .stdout(predicate::str::contains("FAIL: no harness works"));
    // the file is written all the same, and the run will refuse
    let cfg = config::load(&m.home, None, &[]).unwrap();
    let err = harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap_err();
    assert_eq!(
        err.to_string(),
        "error: no working harness is recorded → vitrify probe"
    );
}

#[test]
fn a_harness_that_fails_its_headless_probe_fails_init() {
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_FAIL", "claude");
    m.vitrify()
        .arg("init")
        .assert()
        .code(2)
        .stdout(predicate::str::contains(
            "FAIL: claude 2.1.332 (Claude Code): `claude -p --output-format stream-json --verbose` failed",
        ))
        .stdout(predicate::str::contains("not signed in"));
    let probe = &m.config()["probe"]["claude"];
    assert_eq!(probe["found"].as_bool(), Some(true));
    assert!(probe.get("headless").is_none());
    assert!(probe["failure"].as_str().unwrap().contains("not signed in"));
}

#[test]
fn a_role_whose_flags_the_harness_rejects_fails_init() {
    // the account cannot reach a role's model or effort
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_REJECT", "--effort=high");
    let out = m.vitrify().arg("init").output().unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("ok: claude generate:"), "{text}");
    assert!(
        text.contains("FAIL: claude repair: --model opus --effort high --tools "),
        "{text}"
    );
    assert!(
        text.contains(
            ": exit status 1: error: option '--effort <value>' argument 'high' is invalid."
        ),
        "{text}"
    );
    assert!(text.contains("→ fix [harness.claude.repair] in "), "{text}");
    let repair = &m.config()["probe"]["claude"]["repair"];
    assert_eq!(repair["works"].as_bool(), Some(false));
    assert!(
        repair["failure"]
            .as_str()
            .unwrap()
            .contains("'high' is invalid")
    );

    // so the run, not mid-run but before it starts, refuses naming probe
    let cfg = config::load(&m.home, None, &[]).unwrap();
    let err = harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap_err();
    assert!(err.to_string().ends_with("→ vitrify probe"), "{err}");
}

#[test]
fn a_claude_role_that_starts_with_an_mcp_server_fails_its_probe() {
    // --strict-mcp-config keeps the user's servers out; a CLI that ignores
    // it shows them in its init event, and the role fails
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_MCP", "mcp-local-rag")
        .with_env("STUB_IGNORE", "--strict-mcp-config");
    let out = m.vitrify().arg("init").output().unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("the session started with MCP servers (mcp-local-rag)"),
        "{text}"
    );
}

#[test]
fn a_probe_that_hangs_times_out() {
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_SLEEP_MS", "5000")
        .with_env("VITRIFY_PROBE_TIMEOUT_SECS", "1");
    m.vitrify()
        .arg("init")
        .assert()
        .code(2)
        .stdout(predicate::str::contains("timed out after 1 s"));
}
