//! Tier 2 (`cargo test -- --ignored`): `vitrify run` under load. A
//! generated repository of ten SDDs with four units each, whose commands
//! sleep for real, so forty sessions start at once and test passes overlap;
//! then the same run interrupted while everything is in flight.

mod support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use support::Env;

const SDDS: usize = 10;
const UNITS: usize = 4;

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const TDD: &str = "---
tdd: load
title: load — many small packages
status: Approved
---

# load — many small packages

## 1. Context & Scope

### 1.1 Problem Statement

A run must keep forty sessions and ten test passes going at once.

### 1.2 Goals (In Scope)

- Ten packages of four modules each, every module holding one constant.

### 1.3 Non-Goals (Out of Scope)

- Anything a module could compute.

## 2. High-Level Architecture

### 2.2 System Components

Python 3.10 or later, standard library only.
";

fn sdd_md(slug: &str) -> String {
    let modules: Vec<String> = (1..=UNITS).map(|k| format!("{slug}.m{k}")).collect();
    format!(
        "---
sdd: {slug}
title: {slug} — four constants
schema_version: 3.0
status: Active
tdd: ../../docs/tdd/load.md
scope_roots: [{slug}/]
inputs: []
tests: []
unmanaged: [{slug}/__init__.py]
commands:
  bootstrap: none
  build: sleep 0.3 && python3 -m compileall -q -f {slug}
  lint: none
  test: sleep 0.5 && python3 -c \"import {imports}\"
---

# {slug}

## Overview

Build the package `{slug}`: four modules, each holding one constant (TDD §1.2). Out of scope:
anything a module could compute (TDD §1.3).

## Ground Rules

- Standard library only (TDD §2.2). A module imports nothing.

## Technology Decisions

| Dimension | Decision | Pin | Authority |
| --- | --- | --- | --- |
| Language | Python (CPython) | ≥ 3.10, < 4 | TDD §2.2 |
| Dependencies | none: standard library only | — | TDD §2.2 |
",
        imports = modules.join(", ")
    )
}

fn unit_md(slug: &str, k: usize) -> String {
    format!(
        "---
unit: U-00{k}
title: Constant {k}
owns:
  - {slug}/m{k}.py
consumes: [C-00{k}]
---

# U-00{k} — Constant {k}

## Requirements

- **U-00{k}.R1** — THE SYSTEM SHALL define `VALUE = {k}` in `{slug}/m{k}.py`.

## Implementation

- Create `{slug}/m{k}.py` holding the one line `VALUE = {k}`, surface per C-00{k}.

## Verification

| Covers | Command |
| --- | --- |
| all | `sleep 0.2 && python3 -c \"import {slug}.m{k} as m; assert m.VALUE == {k}\"` |
"
    )
}

fn contract_md(slug: &str, k: usize) -> String {
    format!(
        "# C-00{k} — Constant {k}

- Producer: U-00{k}

## Surface

    Module: {slug}/m{k}.py  (import as {slug}.m{k})

    VALUE: int

## Semantics

- `VALUE` SHALL be {k}.
"
    )
}

const DECISIONS: &str = "# Decisions and questions

## Decisions

None.

## Questions

None.
";

/// Replaces the fixture's tree with the load repository, commits it, and
/// points the stub at its reference solution.
fn load_env() -> Env {
    let mut env = Env::calc();
    for entry in std::fs::read_dir(&env.repo).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|n| n != ".git") {
            if path.is_dir() {
                std::fs::remove_dir_all(&path).unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
        }
    }
    let reference: PathBuf = env.tmp.path().join("load-reference");
    write(&env.repo, ".gitignore", "__pycache__/\n*.pyc\n");
    write(&env.repo, "docs/tdd/load.md", TDD);
    for s in 0..SDDS {
        let slug = format!("s{s}");
        write(&env.repo, &format!("specs/{slug}/sdd.md"), &sdd_md(&slug));
        write(&env.repo, &format!("specs/{slug}/decisions.md"), DECISIONS);
        write(&env.repo, &format!("{slug}/__init__.py"), "");
        for k in 1..=UNITS {
            let dir = format!("specs/{slug}");
            write(
                &env.repo,
                &format!("{dir}/units/U-00{k}-m{k}.md"),
                &unit_md(&slug, k),
            );
            write(
                &env.repo,
                &format!("{dir}/contracts/C-00{k}-m{k}.md"),
                &contract_md(&slug, k),
            );
            write(
                &reference,
                &format!("{slug}/m{k}.py"),
                &format!("VALUE = {k}\n"),
            );
        }
    }
    env.commit_all("the load repository");
    let reference = reference.display().to_string();
    env.set("STUB_REFERENCE", &reference);
    env.set("VITRIFY_RUN_WORKERS", "40");
    env.set("VITRIFY_RUN_JOBS", "8");
    env
}

/// A wall-time allowance: `local` on a workstation, five times that on CI,
/// whose shared runners are several times slower.
fn patience(local: Duration) -> Duration {
    if std::env::var_os("CI").is_some() {
        local * 5
    } else {
        local
    }
}

/// A `vitrify run` in the background whose stdout and stderr are read on
/// threads as it writes them, so a full pipe never stalls it.
struct Running {
    child: Child,
    stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start(env: &Env) -> Running {
        let mut child = env.spawn_run();
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let mut readers = Vec::new();
        if let Some(mut pipe) = child.stdout.take() {
            let sink = Arc::clone(&stdout);
            readers.push(std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                sink.lock().unwrap().extend(buf);
            }));
        }
        if let Some(mut pipe) = child.stderr.take() {
            let sink = Arc::clone(&stderr);
            readers.push(std::thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    sink.lock().unwrap().extend_from_slice(&chunk[..n]);
                }
            }));
        }
        Running {
            child,
            stdout,
            stderr,
            readers,
        }
    }

    /// Waits until `done` holds while the run goes on. When the run ends
    /// first, or the wait outlasts its allowance, fails with what the run
    /// wrote to stderr, the stub's log and the run's last events.
    fn wait_for(&mut self, env: &Env, what: &str, done: impl Fn() -> bool) {
        let until = Instant::now() + patience(Duration::from_secs(60));
        while !done() {
            let ended = self.child.try_wait().unwrap();
            if ended.is_none() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if ended.is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            let events: Vec<String> = env
                .events()
                .iter()
                .rev()
                .take(40)
                .map(|e| e.to_string())
                .collect();
            panic!(
                "{} waiting for {what} ({:?})\nstderr:\n{}\nstub log:\n{}\nlast events, newest first:\n{}",
                if ended.is_some() {
                    "the run ended"
                } else {
                    "timed out"
                },
                ended,
                String::from_utf8_lossy(&self.stderr.lock().unwrap()),
                env.stub_log().join("\n"),
                events.join("\n"),
            );
        }
    }

    fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits for the run to end and gathers what it wrote.
    fn finish(mut self) -> Output {
        let status = self.child.wait().unwrap();
        for reader in self.readers {
            let _ = reader.join();
        }
        Output {
            status,
            stdout: self.stdout.lock().unwrap().clone(),
            stderr: self.stderr.lock().unwrap().clone(),
        }
    }
}

fn named<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["event"] == name).collect()
}

fn show(out: &Output) -> String {
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
#[ignore = "tier 2: forty sessions and real sleeps"]
fn the_load_repository_is_lint_clean() {
    let env = load_env();
    let out = env.vitrify(&["lint"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", show(&out));
}

#[test]
#[ignore = "tier 2: forty sessions and real sleeps"]
fn forty_sessions_across_ten_sdds_run_at_once_and_complete() {
    let env = load_env();
    let started = Instant::now();
    let out = env.run();
    assert_eq!(out.status.code(), Some(0), "{}", show(&out));
    let events = env.events();
    assert_eq!(named(&events, "dispatched").len(), SDDS * UNITS);
    // every session was dispatched before the first one landed
    let first_landed = events.iter().position(|e| e["event"] == "landed").unwrap();
    let dispatched_before = events[..first_landed]
        .iter()
        .filter(|e| e["event"] == "dispatched")
        .count();
    assert_eq!(dispatched_before, SDDS * UNITS);
    assert_eq!(named(&events, "test-started").len(), SDDS);
    assert_eq!(named(&events, "published").len(), SDDS);
    // ten passes of about 1.5 s each, on eight tokens, overlap
    let took = started.elapsed();
    assert!(took < patience(Duration::from_secs(60)), "took {took:?}");
    let report = env.report();
    assert!(
        report.contains("sessions    40: 40 generate, 0 repair"),
        "{report}"
    );
}

#[test]
#[ignore = "tier 2: forty sessions and real sleeps"]
fn a_signal_under_load_stops_every_job_and_the_next_run_finishes() {
    let mut env = load_env();
    // the sessions sleep far longer than the waits below, so the signal
    // finds all forty in flight
    let rules: Vec<String> = (0..SDDS)
        .flat_map(|s| (1..=UNITS).map(move |k| format!("s{s}:U-00{k}#{n}=sleep:600000", n = 1)))
        .collect();
    env.script(&rules.join(";"));
    let mut run = Running::start(&env);
    let starts = || {
        env.stub_log()
            .iter()
            .filter(|l| l.starts_with("start"))
            .count()
    };
    run.wait_for(&env, "every session to start", || starts() == SDDS * UNITS);
    // run.json is rewritten once per batch of messages, so on a slow machine
    // it lists the groups some time after the stubs started
    let snapshot = || -> Option<Value> {
        let dir = env.last_run()?;
        serde_json::from_str(&std::fs::read_to_string(dir.join("run.json")).ok()?).ok()
    };
    let groups = || -> Vec<i64> {
        snapshot()
            .and_then(|s| s["process_groups"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|g| g["pgid"].as_i64())
            .collect()
    };
    run.wait_for(&env, "run.json to list a process group per session", || {
        groups().len() == SDDS * UNITS
    });
    let groups = groups();

    let stopped = Instant::now();
    let pid = run.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-INT", &pid])
            .status()
            .unwrap()
            .success()
    );
    let out = run.finish();
    assert_eq!(out.status.code(), Some(130), "{}", show(&out));
    // killed by process group, not left to the 30 s drain
    let took = stopped.elapsed();
    assert!(took < Duration::from_secs(25), "took {took:?}");
    assert_eq!(snapshot().unwrap()["state"], "interrupted");
    // every session's process group is gone
    for pgid in groups {
        let probe = Command::new("kill")
            .args(["-0", "--", &format!("-{pgid}")])
            .output()
            .unwrap();
        assert!(!probe.status.success(), "process group {pgid} is alive");
    }

    env.script("");
    let out = env.run();
    assert_eq!(out.status.code(), Some(0), "{}", show(&out));
    assert_eq!(named(&env.events(), "published").len(), SDDS);
}
