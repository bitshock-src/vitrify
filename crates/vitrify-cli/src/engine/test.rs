//! Test passes: an SDD's test sequence in its test checkout.
//!
//! A pass runs Bootstrap, then Build. A failing Bootstrap ends it, since
//! nothing can run without the environment. A failing Build runs Lint, then
//! ends it: one pass reports both, and Test and the rows, which need what
//! Build makes, do not run. Otherwise Lint and Test run one after the
//! other, beside the Verification rows, which run side by side; a failure
//! from Lint on ends nothing, so one pass collects every failure. Each command holds one token of the run's command pool at
//! the pass's priority while it runs, and has its own process group,
//! `TMPDIR` and log `tests/<slug>/<pass>/<name>.log`. A row that failed while
//! another command ran is run once more, alone, after the rest; if it passes
//! then, it passes as flaky. Each step is reported as it ends.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Instant;

use vitrify_core::spec::Sdd;

use super::cmd::{self, Spec};
use super::job::{Cancel, JobId, Msg, Prio, StepKind, StepRecord, TestInput, TestResult};
use super::pool::CommandPool;

/// One Verification row to run: `row-<k>`, its command, and the units whose
/// Verification tables list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub command: String,
    pub units: Vec<String>,
}

/// What one pass of an SDD runs: its four commands (`None` for `none`) and
/// its rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestPlan {
    pub bootstrap: Option<String>,
    pub build: Option<String>,
    pub lint: Option<String>,
    pub test: Option<String>,
    pub rows: Vec<Row>,
}

/// Where a pass runs: the test checkout (every command's working
/// directory), the directory its logs go to, and the directory each
/// command's private `TMPDIR` is made under.
#[derive(Debug, Clone)]
pub struct PassDirs {
    pub checkout: PathBuf,
    pub logs: PathBuf,
    pub scratch: PathBuf,
}

impl PassDirs {
    /// The pass's log directory inside a run directory:
    /// `<run_dir>/tests/<slug>/<pass>`.
    pub fn logs_in(run_dir: &Path, slug: &str, pass: u32) -> PathBuf {
        run_dir.join("tests").join(slug).join(pass.to_string())
    }
}

/// The plan of a pass of `sdd`: its commands, and the rows of its `dirty`
/// units (every row when Test is `none`), each distinct command once, named
/// `row-<k>` in the order the units list them, with every unit whose table
/// lists it.
pub fn plan_for(sdd: &Sdd, dirty: &BTreeSet<String>) -> TestPlan {
    let c = &sdd.commands;
    let every = c.runs("test").is_none();
    let mut rows: Vec<Row> = Vec::new();
    for unit in &sdd.units {
        if !every && !dirty.contains(&unit.id) {
            continue;
        }
        for row in &unit.rows {
            if !rows.iter().any(|r| r.command == row.command) {
                rows.push(Row {
                    name: format!("row-{}", rows.len() + 1),
                    command: row.command.clone(),
                    units: listing(sdd, &row.command),
                });
            }
        }
    }
    let run = |step| c.runs(step).map(str::to_string);
    TestPlan {
        bootstrap: run("bootstrap"),
        build: run("build"),
        lint: run("lint"),
        test: run("test"),
        rows,
    }
}

/// The units of `sdd` whose Verification tables list `command`.
fn listing(sdd: &Sdd, command: &str) -> Vec<String> {
    sdd.units
        .iter()
        .filter(|u| u.rows.iter().any(|r| r.command == command))
        .map(|u| u.id.clone())
        .collect()
}

/// A pass of `sdd` in its test checkout `checkout`, already reset to
/// `input.commit`, with its logs under `run_dir`. The run's wiring resets
/// the checkout (`pool::TestCheckouts`) and calls this.
#[allow(clippy::too_many_arguments)]
pub fn run_pass_at(
    sdd: &Sdd,
    checkout: &Path,
    run_dir: &Path,
    tokens: &CommandPool<Prio>,
    input: &TestInput,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> TestResult {
    let dirs = PassDirs {
        checkout: checkout.to_path_buf(),
        logs: PassDirs::logs_in(run_dir, &input.sdd, input.pass),
        scratch: std::env::temp_dir(),
    };
    run_plan(
        &plan_for(sdd, &input.dirty),
        input,
        &dirs,
        tokens,
        cancel,
        tx,
        job,
    )
}

/// Runs `plan` in `dirs.checkout` and returns the pass's result. A cancel
/// stops every command at once and gives `cancelled: true`.
pub fn run_plan(
    plan: &TestPlan,
    input: &TestInput,
    dirs: &PassDirs,
    tokens: &CommandPool<Prio>,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> TestResult {
    let started = Instant::now();
    let runner = Runner {
        input,
        dirs,
        tokens,
        cancel,
        tx,
        job,
    };
    let mut steps: Vec<StepRecord> = Vec::new();
    let mut ended = false;

    // Bootstrap: a failure ends the pass; Build: a failure runs Lint, then
    // ends the pass
    for (kind, name, command) in [
        (StepKind::Bootstrap, "bootstrap", &plan.bootstrap),
        (StepKind::Build, "build", &plan.build),
    ] {
        let Some(command) = command else { continue };
        match runner.step(kind, name, name, command, &[]) {
            Some(ran) => {
                let failed = !ran.record.passed;
                steps.push(ran.record);
                if failed {
                    ended = true;
                    if kind == StepKind::Build
                        && let Some(lint) = &plan.lint
                        && !cancel.is_cancelled()
                        && let Some(ran) = runner.step(StepKind::Lint, "lint", "lint", lint, &[])
                    {
                        steps.push(ran.record);
                    }
                    break;
                }
            }
            None => {
                ended = true;
                break;
            }
        }
    }

    if !ended && !cancel.is_cancelled() {
        steps.extend(runner.checks(plan));
    }

    let cancelled = cancel.is_cancelled();
    TestResult {
        pass: input.pass,
        commit: input.commit.clone(),
        key: input.key.clone(),
        passed: !cancelled && steps.iter().all(|s| s.passed),
        steps,
        millis: millis(started),
        cancelled,
    }
}

struct Runner<'a> {
    input: &'a TestInput,
    dirs: &'a PassDirs,
    tokens: &'a CommandPool<Prio>,
    cancel: &'a Cancel,
    tx: &'a Sender<Msg>,
    job: JobId,
}

/// A command that ran: its record and when it held its token.
struct Ran {
    record: StepRecord,
    span: (Instant, Instant),
}

impl Runner<'_> {
    /// Lint and Test one after the other, beside the rows; then the flaky
    /// reruns. The steps come back in the order Lint, rows, Test.
    fn checks(&self, plan: &TestPlan) -> Vec<StepRecord> {
        let (serial, rows) = std::thread::scope(|scope| {
            let serial = scope.spawn(|| {
                let mut out: (Option<Ran>, Option<Ran>) = (None, None);
                if let Some(command) = &plan.lint {
                    out.0 = self.step(StepKind::Lint, "lint", "lint", command, &[]);
                }
                if let Some(command) = &plan.test
                    && !self.cancel.is_cancelled()
                {
                    out.1 = self.step(StepKind::Test, "test", "test", command, &[]);
                }
                out
            });
            let rows: Vec<_> = plan
                .rows
                .iter()
                .map(|row| {
                    scope.spawn(move || {
                        self.step(
                            StepKind::Row,
                            &row.name,
                            &row.name,
                            &row.command,
                            &row.units,
                        )
                    })
                })
                .collect();
            let rows: Vec<Option<Ran>> = rows.into_iter().map(|h| join(h).flatten()).collect();
            (join(serial), rows)
        });
        let (lint, test) = serial.unwrap_or((None, None));

        let spans: Vec<(Instant, Instant)> = lint
            .iter()
            .chain(test.iter())
            .chain(rows.iter().flatten())
            .map(|r| r.span)
            .collect();
        let mut out: Vec<StepRecord> = lint.into_iter().map(|r| r.record).collect();
        let mut reruns: Vec<(usize, &Row)> = Vec::new();
        for (row, ran) in plan.rows.iter().zip(rows) {
            let Some(ran) = ran else { continue };
            // a span always overlaps itself
            let beside = spans.iter().filter(|s| overlaps(**s, ran.span)).count() > 1;
            if !ran.record.passed && beside {
                reruns.push((out.len(), row));
            }
            out.push(ran.record);
        }
        // failed beside others: once more, alone, now that the rest have ended
        for (at, row) in reruns {
            if self.cancel.is_cancelled() {
                break;
            }
            let log = format!("{}-alone", row.name);
            if let Some(again) = self.step(StepKind::Row, &row.name, &log, &row.command, &row.units)
            {
                let mut record = again.record;
                record.flaky = record.passed;
                out[at] = record;
            }
        }
        out.extend(test.map(|r| r.record));
        out
    }

    /// Runs one command under a token. `None` when the pass was cancelled
    /// before the command got a token.
    fn step(
        &self,
        kind: StepKind,
        name: &str,
        log_name: &str,
        command: &str,
        units: &[String],
    ) -> Option<Ran> {
        let cancel = self.cancel;
        let token = self
            .tokens
            .acquire_unless(self.input.prio.clone(), &|| cancel.is_cancelled())?;
        if cancel.is_cancelled() {
            return None;
        }
        let log = self.dirs.logs.join(format!("{log_name}.log"));
        let label = format!("test {} {name}", self.input.sdd);
        let start = Instant::now();
        let ended = self.spawn_and_wait(command, &log, &label);
        let end = Instant::now();
        drop(token);
        let (exit, passed, killed, failure) = match ended {
            Ok(out) => (
                if out.killed || out.timed_out {
                    -1
                } else {
                    out.code().unwrap_or(-1)
                },
                out.success(),
                out.killed,
                None,
            ),
            Err(e) => (
                -1,
                false,
                false,
                Some(format!("cannot run `{command}`: {e}")),
            ),
        };
        let tail = match (&failure, passed) {
            (Some(failure), _) => failure.clone(),
            (None, false) => cmd::tail_file(&log),
            (None, true) => String::new(),
        };
        let record = StepRecord {
            kind,
            name: name.to_string(),
            command: command.to_string(),
            row_units: units.to_vec(),
            passed,
            exit,
            millis: (end - start).as_millis() as u64,
            log,
            tail,
            flaky: false,
        };
        // a step stopped by the cancel is no result
        if !(killed && cancel.is_cancelled()) {
            let _ = self.tx.send(Msg::Step {
                job: self.job,
                sdd: self.input.sdd.clone(),
                pass: self.input.pass,
                step: record.clone(),
            });
        }
        Some(Ran {
            record,
            span: (start, end),
        })
    }

    fn spawn_and_wait(
        &self,
        command: &str,
        log: &Path,
        label: &str,
    ) -> std::io::Result<cmd::Outcome> {
        let running = Spec::shell(command, &self.dirs.checkout, &self.dirs.scratch, log).spawn()?;
        let pgid = running.pgid();
        self.cancel.watch(running.kill_handle());
        let group = |alive| Msg::Group {
            job: self.job,
            pgid,
            label: label.to_string(),
            alive,
        };
        let _ = self.tx.send(group(true));
        let out = running.wait();
        let _ = self.tx.send(group(false));
        out
    }
}

fn overlaps(a: (Instant, Instant), b: (Instant, Instant)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

fn join<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> Option<T> {
    handle.join().ok()
}

fn millis(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

/// Runs one test pass of `input.sdd` in its test checkout, reset to the
/// pass's commit first; an error only when the checkout cannot be reset.
pub fn run_pass(
    ctx: &super::exec::RunCtx,
    input: &TestInput,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> anyhow::Result<TestResult> {
    let checkout = ctx.tests.checkout(ctx, &input.sdd, &input.commit)?;
    let specs = ctx.specs();
    let sdd = specs
        .sdd(&input.sdd)
        .ok_or_else(|| anyhow::anyhow!("no SDD named {} at the work branch's head", input.sdd))?;
    Ok(run_pass_at(
        sdd,
        &checkout,
        &ctx.run_dir,
        &ctx.tokens,
        input,
        cancel,
        tx,
        job,
    ))
}
