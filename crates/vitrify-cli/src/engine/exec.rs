//! The real executors behind the scheduler: the run's context and the
//! threads that run sessions, test passes and publishes.
//!
//! [`RealExec`] is the scheduler's [`Exec`]: each `spawn_*` starts one named
//! thread that does its job and sends exactly one `*Done` message back on
//! the scheduler's channel. A session thread checks its pool slot out at the
//! session's base, lays its subject's kept work over it, runs the session
//! and, when it ended `Done`, lands it (a unit's owned paths, or every path
//! of a repair's scope), else keeps its work; a test thread runs one pass;
//! a publish thread one publish. A job that cannot do its work at all replies with an
//! [`ExecError`], marked as the interrupt when a signal is pending.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use vitrify_core::hash;
use vitrify_core::prompt::PreviousAttempt;
use vitrify_core::spec;
use vitrify_core::state::State;

use super::control::{self, Control, Registered};
use super::durations::Durations;
use super::job::{
    Attribution, Cancel, Exec, ExecError, JobId, Msg, Oid, Prio, PublishInput, RepoLock,
    SessionEnd, SessionInput, SessionResult, Slug, Subject, TestInput, TestResult, UnitRef,
};
use super::notes::NotesLog;
use super::pool::{CommandPool, SessionPool, TestCheckouts};
use super::session::Launch;
use super::{handoff, land, partial, publish, repair, session, test};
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
    /// The control socket sessions reach the run through.
    pub control: Arc<Control>,
    /// The last duration of each command, written after each test step.
    pub durations: Arc<Mutex<Durations>>,
    /// The notes log of each SDD.
    pub notes: Arc<NotesLog>,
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

    /// `lint.readset_budget_bytes`.
    pub fn budget(&self) -> usize {
        usize::try_from(self.settings.lint.readset_budget_bytes).unwrap_or(usize::MAX)
    }

    /// `run.stall_seconds`: how long a session's output may stay silent.
    pub fn stall(&self) -> Duration {
        Duration::from_secs(self.settings.run.stall_seconds)
    }

    /// Runs `f` with what spawning a harness call needs; `env` is the
    /// session's own (its control token).
    pub fn with_launch<T>(
        &self,
        env: Vec<(String, String)>,
        f: impl FnOnce(&Launch<'_>) -> T,
    ) -> T {
        let (sessions, scratch) = (self.sessions_dir(), self.scratch());
        f(&Launch {
            harness: &self.harness,
            sessions: &sessions,
            scratch: &scratch,
            stall: self.stall(),
            env,
        })
    }

    /// The durations as last written.
    pub fn durations(&self) -> Durations {
        self.durations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The socket's handle on what it serves from the run.
    pub fn control_shared(self: &Arc<Self>, tx: Sender<Msg>) -> control::Shared {
        let ctx = Arc::downgrade(self);
        control::Shared {
            repo: self.repo.clone(),
            specs: Box::new(move || match ctx.upgrade() {
                Some(ctx) => ctx.specs(),
                None => Arc::new(spec::Repo::empty()),
            }),
            tokens: self.tokens.clone(),
            notes: Arc::clone(&self.notes),
            tx,
        }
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

/// One session job: the slot's worktree at the base with the subject's
/// kept work laid over it, the session, and its landing when it ended
/// `Done`; otherwise its work is kept for the subject's next session.
pub fn session_job(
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
    let name = input.subject.partial_ref();
    let kept = match partial::lay_over(&ctx.repo, &wt, &name, &input.base) {
        Ok(kept) => kept,
        Err(_) => {
            // kept work that cannot be laid over is left for later: the
            // session starts clean
            ctx.pool
                .checkout(ctx, input.slot, &input.base)
                .map_err(exec_error)?;
            None
        }
    };
    let specs = ctx.specs();
    let trace = input.subject.unit().and_then(|u| {
        session::find_unit(&specs, &u.sdd, &u.unit)
            .ok()
            .map(|(sdd, unit)| hash::trace(&specs, sdd, unit))
    });
    let previous = previous_attempt(&specs, input, kept.as_ref(), trace.as_ref());
    // the session reaches the run through its token
    let token = format!("{}-{job}", session::stem(input));
    if let Some(registered) = register(ctx, &specs, input, &wt) {
        ctx.control.register(&token, registered);
    }
    let env = ctx.control.session_env(&token);
    let mut result = session::run(ctx, &wt, input, previous, env, cancel, tx, job);
    ctx.control.unregister(&token);
    if matches!(result.end, SessionEnd::Done) {
        let landed = match &input.subject {
            Subject::Unit(u) => land::land(&ctx.repo_ctx(), u, input.role, &wt, &input.base),
            Subject::Sdd(slug) => {
                let scope = session::scope_of(&specs, slug);
                land::land_scope(&ctx.repo_ctx(), slug, &scope, &wt, &input.base)
            }
        };
        result.landed = Some(landed.map_err(exec_error)?);
    } else {
        let label = format!("{} {}", input.role.as_str(), input.n);
        let cause = session::cause_of(&result);
        result.kept = partial::keep(
            &ctx.repo,
            &wt,
            &name,
            &input.base,
            &label,
            &cause,
            trace.as_ref(),
        )
        .ok()
        .flatten();
    }
    Ok(result)
}

/// What the control socket serves a unit's session: its context, its
/// priority, the paths it may land and the SDDs whose notes it reads.
pub fn register(
    ctx: &RunCtx,
    specs: &spec::Repo,
    input: &SessionInput,
    wt: &std::path::Path,
) -> Option<Registered> {
    let slug = input.subject.sdd();
    let sdd = specs.sdd(slug).filter(|s| s.is_supported())?;
    // what the session may land: its unit's paths, or every path of the
    // repair's scope
    let scope: Vec<UnitRef> = match &input.subject {
        Subject::Unit(u) => vec![u.clone()],
        Subject::Sdd(slug) => session::scope_of(specs, slug)
            .iter()
            .filter_map(|s| specs.sdd(s))
            .flat_map(|s| s.units.iter().map(move |u| UnitRef::new(&s.slug, &u.id)))
            .collect(),
    };
    let owns: Vec<String> = scope
        .iter()
        .filter_map(|u| session::find_unit(specs, &u.sdd, &u.unit).ok())
        .flat_map(|(_, u)| u.owns.iter().map(|g| g.as_str().to_string()))
        .collect();
    Some(Registered {
        context: control::Context {
            sdd: sdd.slug.clone(),
            subject: input.subject.to_string(),
            role: input.role.as_str().to_string(),
            worktree: wt.to_path_buf(),
            owns,
            check: sdd.commands.runs("check").map(str::to_string),
            check_files: Vec::new(),
            labels: control::labels(sdd, &ctx.durations()),
            cap_seconds: ctx.settings.run.check_seconds,
            test_checkout: ctx.tests.path(&sdd.slug),
        },
        prio: input.prio.clone(),
        scope,
        notes_from: session::notes_from(specs, sdd),
    })
}

/// What a session hears of its subject's last attempt: the cause the
/// scheduler holds from this run, else the one its kept work records, and
/// the kept work laid over its worktree.
fn previous_attempt(
    specs: &spec::Repo,
    input: &SessionInput,
    kept: Option<&partial::Kept>,
    trace: Option<&vitrify_core::state::Trace>,
) -> Option<PreviousAttempt> {
    let cause = match (&input.previous, kept) {
        (Some(cause), _) => cause.clone(),
        (None, Some(k)) => format!(
            "{}
(the {} session)",
            k.cause, k.session
        ),
        (None, None) => return None,
    };
    let mut p = PreviousAttempt {
        cause,
        ..PreviousAttempt::default()
    };
    if let Some(k) = kept {
        p.kept = k.files.clone();
        if !k.skipped.is_empty() {
            p.cause.push_str(&format!(
                "
Not restored from its work, since another landing changed them since: {}",
                k.skipped.join(", ")
            ));
        }
        if let (Some(then), Some(now)) = (&k.trace, trace) {
            let keys: Vec<String> = now
                .iter()
                .filter(|(key, oid)| then.get(*key) != Some(*oid))
                .map(|(key, _)| key.clone())
                .chain(then.keys().filter(|k| !now.contains_key(*k)).cloned())
                .collect();
            if let Some(u) = input.subject.unit() {
                p.spec_changed = Some(session::trace_paths(specs, u, &keys));
            }
        }
    }
    Some(p)
}

impl Exec for RealExec {
    fn spawn_session(&self, job: JobId, input: SessionInput, cancel: Cancel, tx: Sender<Msg>) {
        let done = move |input: &SessionInput, out| Msg::SessionDone {
            job,
            subject: input.subject.clone(),
            role: input.role,
            n: input.n,
            slot: input.slot,
            out,
        };
        let fallback = done(&input, Err(no_thread()));
        let name = format!("session-{}-{}", input.subject, input.n);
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
        scope: &[Slug],
        result: &TestResult,
        changed: &BTreeSet<UnitRef>,
    ) -> Attribution {
        repair::attribute(&self.0, sdd, scope, result, changed)
    }

    fn scope_units(&self, scope: &[Slug]) -> Vec<handoff::ScopeUnit> {
        session::scope_units(&self.0.specs(), scope, self.0.budget())
            .into_iter()
            .map(|u| handoff::ScopeUnit {
                unit: u.unit,
                title: u.title,
                owns: u.owns,
                reading: u.reading,
            })
            .collect()
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}
