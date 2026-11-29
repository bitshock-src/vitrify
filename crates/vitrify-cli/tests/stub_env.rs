//! The end-to-end harness itself: the calc fixture committed, a home set
//! up, the stub answering as `claude`, and vitrify running in it.

mod support;

use std::io::Write;
use std::process::{Command, Stdio};

use support::Env;

#[test]
fn calc_is_committed_on_main_with_a_set_up_home() {
    let env = Env::calc();
    assert_eq!(env.git(&["branch", "--show-current"]), "main");
    assert_eq!(env.git(&["status", "--porcelain"]), "");
    assert_eq!(env.sdd_dir("calc"), "specs/calc");
    assert!(env.home.join("config.toml").exists());
    assert!(env.repo.join("specs/calc/units/U-001-errors.md").exists());
}

#[test]
fn the_stub_answers_as_claude_on_the_envs_path() {
    let env = Env::calc();
    // resolved through the Env's PATH, not the test's
    let path = env.var("PATH").unwrap().to_string();
    let found = path
        .split(':')
        .map(|d| std::path::Path::new(d).join("claude"))
        .find(|p| p.exists())
        .unwrap();
    assert_eq!(found, env.bin.join("claude"));
    let mut c = Command::new(found);
    c.args(["-p", "--output-format", "stream-json", "--verbose"])
        .current_dir(&env.repo)
        .env_clear()
        .envs(env.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"vitrify generate calc:U-002\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let t = vitrify_cli::harness::parse_stream(
        vitrify_cli::harness::Kind::Claude,
        &String::from_utf8_lossy(&out.stdout),
    );
    assert!(
        vitrify_core::prompt::parse_report(&t.text).is_ok(),
        "{}",
        t.text
    );
    // it copied the unit's reference file into the checkout
    assert!(env.repo.join("calc/tokenizer.py").exists());
    assert_eq!(env.stub_log().len(), 2);
}

#[test]
fn vitrify_runs_in_the_env() {
    let env = Env::calc();
    env.vitrify(&["status"]).assert().success();
    let out = env.vitrify(&["probe", "--json"]).output().unwrap();
    let record = String::from_utf8_lossy(&out.stdout);
    assert!(record.contains("claude"), "{record}");
}
