//! The set-up check: every command but `init`, on a machine `init` has not
//! set up, refuses naming `vitrify init`, and a run with no working harness
//! recorded refuses naming `vitrify probe`. Every command
//! reads both settings files first, so one that does not parse stops every
//! command alike.

mod setup_kit;

use predicates::prelude::*;
use setup_kit::Machine;
use vitrify_cli::config;
use vitrify_cli::harness;

/// One invocation of every command but `init`.
const COMMANDS: [&[&str]; 9] = [
    &["probe"],
    &["brief"],
    &["schema"],
    &["new", "tdd", "x"],
    &["lint"],
    &["plan"],
    &["stamp", "--sdd", "x"],
    &["run"],
    &["status"],
];

#[test]
fn every_command_but_init_refuses_an_unset_machine_naming_init() {
    let m = Machine::new(&["claude"]);
    for args in COMMANDS {
        m.vitrify()
            .args(args)
            .assert()
            .code(3)
            .stdout("")
            .stderr(predicate::str::contains(
                "vitrify is not set up on this machine",
            ))
            .stderr(predicate::str::ends_with(
                "config.toml not found → vitrify init\n",
            ));
    }
    assert!(!m.home.exists(), "no command but init creates the home");
}

#[test]
fn a_settings_file_that_does_not_parse_stops_every_command() {
    let m = Machine::new(&["claude"]);
    m.set_up();
    let text = m.config_text().replace("[lint]", "[lint");
    std::fs::write(m.config_path(), text).unwrap();
    for args in COMMANDS {
        m.vitrify()
            .args(args)
            .assert()
            .code(3)
            .stderr(predicate::str::contains("config.toml does not parse: line"))
            .stderr(predicate::str::contains(
                "or move the file aside and run vitrify init",
            ));
    }
}

#[test]
fn a_home_file_of_another_schema_is_refused_with_its_fix() {
    let m = Machine::new(&["claude"]);
    std::fs::create_dir_all(&m.home).unwrap();
    std::fs::write(m.config_path(), "schema = 1\n[run]\nworker_cap = 20\n").unwrap();
    m.vitrify()
        .arg("plan")
        .assert()
        .code(3)
        .stderr(predicate::str::contains(
            "has schema = 1; this vitrify reads schema = 3",
        ))
        .stderr(predicate::str::ends_with(
            "config.toml aside, then run vitrify init\n",
        ));
}

#[test]
fn a_repository_file_is_read_by_every_command_and_may_not_carry_probe_tables() {
    let m = Machine::new(&["claude"]);
    m.set_up();
    std::fs::create_dir_all(m.cwd.join(".git")).unwrap();
    std::fs::create_dir_all(m.cwd.join(".vitrify")).unwrap();
    std::fs::write(
        m.cwd.join(".vitrify/config.toml"),
        "[probe.claude]\nfound = true\n",
    )
    .unwrap();
    m.vitrify()
        .arg("status")
        .assert()
        .code(3)
        .stderr(predicate::str::contains(
            ".vitrify/config.toml has [probe] tables",
        ));
    // from a subdirectory too, and init alike
    std::fs::create_dir_all(m.cwd.join("src")).unwrap();
    let fresh = setup_kit::Machine {
        cwd: m.cwd.join("src"),
        ..Machine::new(&["claude"])
    };
    fresh
        .vitrify()
        .arg("init")
        .assert()
        .code(3)
        .stderr(predicate::str::contains("has [probe] tables"));
}

#[test]
fn a_variable_overrides_both_files() {
    let m = Machine::new(&["claude"]);
    m.set_up();
    std::fs::create_dir_all(m.cwd.join(".vitrify")).unwrap();
    std::fs::write(m.cwd.join(".vitrify/config.toml"), "[run]\nworkers = 2\n").unwrap();
    let repo = Some(m.cwd.as_path());
    let cfg = config::load(&m.home, repo, &[]).unwrap();
    assert_eq!(cfg.settings.run.workers, 2);
    let vars = [("VITRIFY_RUN_WORKERS".to_string(), "7".to_string())];
    let cfg = config::load(&m.home, repo, &vars).unwrap();
    assert_eq!(cfg.settings.run.workers, 7);
    m.vitrify()
        .arg("plan")
        .env("VITRIFY_RUN_WORKERS", "none")
        .assert()
        .code(3)
        .stderr(predicate::str::contains("VITRIFY_RUN_WORKERS=none"));
}

#[test]
fn a_run_with_no_working_harness_recorded_refuses_naming_probe() {
    // a run with no working harness, through the selection `vitrify run` makes
    let mut m = Machine::new(&["claude"]);
    m.with_env("STUB_FAIL", "claude");
    m.vitrify().arg("init").assert().code(2);
    let cfg = config::load(&m.home, None, &[]).unwrap();
    let err = harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap_err();
    let exit = err.downcast_ref::<vitrify_cli::exit::Exit>().unwrap();
    assert_eq!(exit.code, vitrify_cli::exit::REFUSED);
    assert_eq!(
        exit.message,
        "error: no working harness is recorded → vitrify probe"
    );

    // a machine set up afterwards selects its working harness
    let m = Machine::new(&["claude"]);
    m.set_up();
    let cfg = config::load(&m.home, None, &[]).unwrap();
    let sel = harness::select(&cfg.settings, &cfg.probe, &cfg.profiles).unwrap();
    assert_eq!(sel.kind, harness::Kind::Claude);
}

#[test]
fn the_stub_streams_like_the_harness_it_stands_in_for() {
    // the stub's stream, read by the parser the run uses: text, cost and the
    // shell commands a session ran
    let m = Machine::new(&["claude", "codex", "opencode"]);
    let marker = m.tmp.path().join("ran");
    let command = format!("touch {}", marker.display());
    for kind in harness::Kind::ALL {
        let selected = harness::Selected {
            kind,
            headless: kind.headless().iter().map(|s| s.to_string()).collect(),
            prompt: if kind == harness::Kind::Opencode {
                harness::Prompt::Argument
            } else {
                harness::Prompt::Stdin
            },
            profile: harness::HarnessProfile {
                repair: harness::RoleProfile {
                    tools: vec![harness::Tool::Files, harness::Tool::Shell],
                    ..Default::default()
                },
                ..Default::default()
            },
            check: Vec::new(),
        };
        let cmd = selected.command(
            harness::Role::Repair,
            "Reply with the single word OK",
            &m.cwd,
        );
        let mut child = std::process::Command::new(m.bin.join(&cmd.program));
        child
            .args(&cmd.args)
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&cmd.cwd)
            .env("STUB_RUN", &command)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = child.spawn().unwrap();
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            if let Some(text) = &cmd.stdin {
                stdin.write_all(text.as_bytes()).unwrap();
            }
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{kind:?}");
        let t = harness::parse_stream(kind, &String::from_utf8_lossy(&out.stdout));
        assert_eq!(t.text, "OK", "{kind:?}");
        assert_eq!(t.other, std::slice::from_ref(&command), "{kind:?}");
        assert!(t.refused.is_empty(), "{kind:?}");
        assert_eq!(
            t.cost_usd.is_some(),
            kind != harness::Kind::Codex,
            "{kind:?}"
        );
        assert!(marker.exists(), "{kind:?} ran the command");
        std::fs::remove_file(&marker).unwrap();
    }
}
