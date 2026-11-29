//! The real executors behind the scheduler: the run's context and the
//! threads that run sessions, test passes, judge calls and publishes.
//!
//! [`RealExec`] is the scheduler's [`Exec`]: each `spawn_*` starts one named
//! thread that does its job and sends exactly one `*Done` message back on
//! the scheduler's channel. A session thread checks its pool slot out at the
//! session's base, runs the session and, when it ended `Done`, lands it; a
//! test thread runs one pass; a judge thread one call; a publish thread one
//! publish. A job that cannot do its work at all replies with an
//! [`ExecError`], marked as the interrupt when a signal is pending.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use vitrify_core::spec;
use vitrify_core::state::State;

use super::job::{
    Attribution, Cancel, Exec, ExecError, JobId, JudgeInput, Msg, Oid, Prio, PublishInput,
    RepoLock, SessionEnd, SessionInput, SessionResult, Slug, TestInput, TestResult, UnitRef,
};
use super::pool::{CommandPool, SessionPool, TestCheckouts};
use super::session::Launch;
use super::{judge, land, publish, repair, session, test};
use crate::config::Settings;
use crate::git;
use crate::harness::Selected;

/// Everything a run's job threads share.
pub struct RunCtx {
    pub repo: git::Repo,
    /// The run's job id, `run-<UTC>-p<pid>`.
    pub job: String,
    /// `.vitrify/runs/<job>`.
    pub run_dir: PathBuf,
    pub settings: Settings,
    pub harness: Selected,
    pub mainline: String,
    /// Publishing pushes to `origin`: it exists and fetching mainline
    /// worked at the start.
    pub push: bool,
    /// The mainline commit the run started from.
    pub run_base: Oid,
    /// The specs at the work branch's head; replaced on a merge of mainline.
    pub specs: RwLock<Arc<spec::Repo>>,
    /// Mainline's `state.json` per SDD; updated at each publish.
    pub recorded: Mutex<BTreeMap<Slug, State>>,
    pub lock: RepoLock,
    pub pool: SessionPool,
    pub tests: TestCheckouts,
    /// The tokens of the SDDs' commands (`run.jobs`).
    pub tokens: CommandPool<Prio>,
    /// When the run started, for [`Exec::now_ms`].
    pub started: Instant,
}

impl RunCtx {
    /// The fields landing and publishing borrow.
    pub fn repo_ctx(&self) -> land::RepoCtx<'_> {
        land::RepoCtx {
            repo: &self.repo,
            lock: &self.lock,
            job: &self.job,
            mainline: &self.mainline,
            push: self.push,
            run_base: &self.run_base,
            specs: &self.specs,
            recorded: &self.recorded,
        }
    }

    /// `.vitrify/runs/<job>/sessions`.
    pub fn sessions_dir(&self) -> PathBuf {
        self.run_dir.join("sessions")
    }

    /// The directory each child's private `TMPDIR` is made under: short,
    /// since socket paths under it are length-limited, and one per run.
    pub fn scratch(&self) -> PathBuf {
        std::env::temp_dir().join(format!("vitrify-{}", std::process::id()))
    }

    /// The specs at the work branch's head, as last refreshed.
    pub fn specs(&self) -> Arc<spec::Repo> {
        match self.specs.read() {
            Ok(specs) => Arc::clone(&specs),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// `run.session_timeout_minutes`.
    pub fn session_timeout(&self) -> Duration {
        Duration::from_secs(self.settings.run.session_timeout_minutes.saturating_mul(60))
    }

    /// Runs `f` with what spawning a harness call needs.
    pub fn with_launch<T>(&self, f: impl FnOnce(&Launch<'_>) -> T) -> T {
        let (sessions, scratch) = (self.sessions_dir(), self.scratch());
        f(&Launch {
            harness: &self.harness,
            sessions: &sessions,
            scratch: &scratch,
            timeout: self.session_timeout(),
        })
    }
}

/// The scheduler's executors over a run's context.
#[derive(Clone)]
pub struct RealExec(pub Arc<RunCtx>);

fn exec_error(e: anyhow::Error) -> ExecError {
    ExecError::new(format!("{e:#}"))
}

impl RealExec {
    /// Starts a named thread for one job. When no thread can be started,
    /// `fallback` (the job's reply, as an error) is sent at once, so the
    /// scheduler is never left waiting for it.
    fn thread(
        &self,
        name: String,
        tx: &Sender<Msg>,
        fallback: Msg,
        body: impl FnOnce(&RunCtx) + Send + 'static,
    ) {
        let ctx = Arc::clone(&self.0);
        if std::thread::Builder::new()
            .name(name)
            .spawn(move || body(&ctx))
            .is_err()
        {
            let _ = tx.send(fallback);
        }
    }
}

fn no_thread() -> ExecError {
    ExecError::new("cannot start a thread for the job")
}

/// One session job: the slot's worktree at the base, the session, and its
/// landing when it ended `Done`.
fn session_job(
    ctx: &RunCtx,
    input: &SessionInput,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> Result<SessionResult, ExecError> {
    let wt = ctx
        .pool
        .checkout(ctx, input.slot, &input.base)
        .map_err(exec_error)?;
    let mut result = session::run(ctx, &wt, input, cancel, tx, job);
    if matches!(result.end, SessionEnd::Done { .. }) {
        result.landed = Some(
            land::land(&ctx.repo_ctx(), &input.unit, input.role, &wt, &input.base)
                .map_err(exec_error)?,
        );
    }
    Ok(result)
}

impl Exec for RealExec {
    fn spawn_session(&self, job: JobId, input: SessionInput, cancel: Cancel, tx: Sender<Msg>) {
        let done = move |input: &SessionInput, out| Msg::SessionDone {
            job,
            unit: input.unit.clone(),
            role: input.role,
            n: input.n,
            slot: input.slot,
            out,
        };
        let fallback = done(&input, Err(no_thread()));
        let name = format!("session-{}-{}", input.unit, input.n);
        let reply = tx.clone();
        self.thread(name, &tx, fallback, move |ctx| {
            let out = session_job(ctx, &input, &cancel, &reply, job);
            let _ = reply.send(done(&input, out));
        });
    }

    fn spawn_test(&self, job: JobId, input: TestInput, cancel: Cancel, tx: Sender<Msg>) {
        let (sdd, pass) = (input.sdd.clone(), input.pass);
        let fallback = Msg::TestDone {
            job,
            sdd: sdd.clone(),
            pass,
            out: Err(no_thread()),
        };
        let reply = tx.clone();
        self.thread(format!("test-{sdd}-{pass}"), &tx, fallback, move |ctx| {
            let out = test::run_pass(ctx, &input, &cancel, &reply, job).map_err(exec_error);
            let _ = reply.send(Msg::TestDone {
                job,
                sdd,
                pass,
                out,
            });
        });
    }

    fn spawn_judge(&self, job: JobId, input: JudgeInput, cancel: Cancel, tx: Sender<Msg>) {
        let (sdd, ask) = (input.sdd.clone(), input.ask);
        let fallback = Msg::Judged {
            job,
            sdd: sdd.clone(),
            ask,
            out: Err(no_thread()),
        };
        let reply = tx.clone();
        self.thread(format!("judge-{sdd}-{ask}"), &tx, fallback, move |ctx| {
            let out = judge::ask(ctx, &input, &cancel, &reply, job);
            let _ = reply.send(Msg::Judged {
                job,
                sdd,
                ask,
                out: Ok(out),
            });
        });
    }

    fn spawn_publish(&self, job: JobId, input: PublishInput, tx: Sender<Msg>) {
        let sdd = input.sdd.clone();
        let fallback = Msg::Published {
            job,
            sdd: sdd.clone(),
            out: Err(no_thread()),
        };
        let reply = tx.clone();
        self.thread(format!("publish-{sdd}"), &tx, fallback, move |ctx| {
            let out = publish::publish(&ctx.repo_ctx(), &input).map_err(exec_error);
            let _ = reply.send(Msg::Published { job, sdd, out });
        });
    }

    fn attribute(
        &self,
        sdd: &str,
        result: &TestResult,
        changed: &BTreeSet<UnitRef>,
    ) -> Attribution {
        repair::attribute(&self.0, sdd, result, changed)
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}
