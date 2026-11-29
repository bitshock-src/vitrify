//! `vitrify run`: generates, tests, repairs and publishes. The start runs
//! no SDD command: it takes the run lock, reads the specs at the mainline
//! head, lints and plans them, carries the previous work branch over, and
//! hands the run to the scheduler; the end catches the primary checkout up,
//! keeps the report and exits with the run's status.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use vitrify_core::graph::Graph;
use vitrify_core::hash::GlobalRegions;
use vitrify_core::lint;
use vitrify_core::plan::{self, Context, Plan, Report as PlanReport, SddBlock};
use vitrify_core::spec::{self, SddStatus};

use crate::cli::RunArgs;
use crate::cmd::open_repo;
use crate::cmd::plan::{require_readable, wanted};
use crate::engine::events::{Event, now_utc};
use crate::engine::exec::{RealExec, RunCtx};
use crate::engine::job::{
    Guarded, Msg, Records, RunPlan, SchedCfg, SddPlan, TreeFacts, UnitPlan, UnitRef,
};
use crate::engine::lock::RunLock;
use crate::engine::pool::{self, CommandPool, SessionPool, TestCheckouts};
use crate::engine::record::{Recorder, RunInfo};
use crate::engine::report::{Figures, Outcome, Report, SddLine, Verdict};
use crate::engine::sched::{self, RunEnd, Sched};
use crate::engine::snapshot::{Phase, RunState, SddStatus as SddRow, Snapshot};
use crate::engine::{land, publish, runs, signals};
use crate::exit;
use crate::{config, git, harness, specs};

pub fn run(_args: &RunArgs) -> anyhow::Result<u8> {
    // (1) signals first, so an interrupt during the start is not lost
    signals::install();
    // publishing merges with `merge-tree --write-tree`, which needs git 2.38
    git::version()?.require()?;
    // (2) the lock
    let repo = open_repo()?;
    let root = repo.toplevel().to_path_buf();
    let _lock = RunLock::acquire(&root)?;
    // (3) settings, then mainline
    let config = config::current()?;
    let settings = &config.settings;
    let mainline = mainline(&repo, &settings.mainline)?;
    let head = repo
        .rev_parse(&format!("refs/heads/{mainline}^{{commit}}"))?
        .ok_or_else(|| {
            exit::refuse(
                format!("the mainline branch {mainline} has no commit"),
                "commit the specs on it, or set `mainline` to the branch that has them",
            )
        })?;
    // (5) the specs at the mainline head; (4) nothing uncommitted under them
    let (model, mut loader) = specs::at_commit(&repo, &head)?;
    // a primary checkout an earlier run left behind catches up first: until
    // it does, its files lag mainline and read as uncommitted edits
    let behind = catch_up(&repo, &mainline, &head, &model);
    refuse_uncommitted(&repo, &model, behind.as_deref())?;
    if let Some(behind) = &behind {
        warn(behind);
    }
    require_readable(&model)?;
    if !model
        .sdds
        .iter()
        .any(|s| s.is_supported() && s.status == Some(SddStatus::Active))
    {
        return Err(exit::refuse(
            "no SDD is Active, so there is nothing to build",
            "vitrify brief author, then vitrify new sdd <slug>",
        ));
    }
    // (6) lint: a cycle refuses the run; any other error blocks its SDD
    let graph = Graph::from_repo(&model);
    let budget = usize::try_from(settings.lint.readset_budget_bytes).unwrap_or(usize::MAX);
    let blocked = lint_blocked(&model, &graph, budget)?;
    // (7) the harness
    let harness = harness::select(settings, &config.probe, &config.profiles)?;
    // (8) a dead earlier run's survivors
    warn_dead_run(&root);
    // (9) the work branch's carry-over, the plan, and how to publish
    let prev = land::previous_work(&repo)?;
    let regions = GlobalRegions::load(&model, &mut loader).map_err(|e| anyhow::anyhow!(e.0))?;
    let core_plan = plan::plan(&model, &graph, &regions);
    let supplied = match &prev {
        Some(prev) => wanted(&core_plan, land::supplied(&model, &head, prev, &repo)?),
        None => Vec::new(),
    };
    let (push, remote) = push_mode(&repo, &mainline);
    let report = PlanReport::build(
        &model,
        &graph,
        &core_plan,
        Context {
            harness: Some(harness.kind.name().to_string()),
            workers: settings.run.workers,
            budget,
            blocked: blocked
                .iter()
                .map(|(sdd, cause)| SddBlock {
                    sdd: sdd.clone(),
                    cause: cause.clone(),
                })
                .collect(),
            supplied: supplied
                .iter()
                .map(|u| (u.sdd.clone(), u.unit.clone()))
                .collect(),
            uncommitted: Vec::new(),
        },
    );
    let mut recorder = Recorder::start(
        &root,
        RunInfo {
            base: head.clone(),
            mainline: mainline.clone(),
            remote: remote.clone(),
            harness: harness.kind.name().to_string(),
            workers: settings.run.workers as u32,
            jobs: settings.run.jobs as u32,
            sdds: start_phases(&core_plan, &model, &blocked),
        },
    )?;
    // (10) the header and the plan; nothing to do is complete at once
    say(&format!(
        "{} · mainline {mainline}{} · harness {} · {} workers · {} jobs\nWatch: vitrify status --follow\n{}",
        recorder.job(),
        remote.as_ref().map(|_| " on origin").unwrap_or(""),
        harness.kind.name(),
        settings.run.workers,
        settings.run.jobs,
        report.render().trim_end(),
    ));
    let job = recorder.job().to_string();
    let mut run_plan = run_plan(&job, &core_plan, &model, &graph, &blocked, &supplied);
    if report.is_complete() && blocked.is_empty() && supplied.is_empty() {
        let mut end = nothing_to_do(&run_plan);
        end.notes.extend(behind);
        recorder.finish(RunState::Complete, Some(end))?;
        say("Complete.");
        return Ok(exit::OK);
    }
    // (11) the run's context and the work branch
    let primary = repo.primary_checkout()?.unwrap_or_else(|| root.clone());
    let dir = pool::worktree_dir(&settings.run.worktree_dir, &config.home, &primary);
    let recorded = model
        .sdds
        .iter()
        .filter_map(|s| s.state.clone().map(|st| (s.slug.clone(), st)))
        .collect();
    let ctx = Arc::new(RunCtx {
        repo,
        job: job.clone(),
        run_dir: recorder.dir().path().to_path_buf(),
        settings: settings.clone(),
        harness,
        mainline,
        push,
        run_base: head.clone(),
        specs: RwLock::new(Arc::new(model)),
        recorded: Mutex::new(recorded),
        lock: Arc::new(Mutex::new(Guarded {
            work: head.clone(),
            seq: 0,
            tip: head.clone(),
        })),
        pool: SessionPool::new(dir.clone(), settings.run.workers),
        tests: TestCheckouts::new(dir),
        tokens: CommandPool::new(settings.run.jobs),
        started: Instant::now(),
    });
    run_plan.facts = land::carry_over(&ctx.repo_ctx(), prev.as_ref(), &supplied, Some(&core_plan))?;
    if let Err(err) = ctx.pool.fill(&ctx.repo, &ctx.lock, &run_plan.facts.head) {
        // each session makes its own slot's worktree when this could not
        warn(&format!("cannot make the session pool: {err:#}"));
    }
    // (12) the scheduler, with the signal watcher feeding it
    let end = schedule(&ctx, &mut recorder, run_plan, settings);
    // (13) the end: the primary checkout, the records, the exit status
    finish(&ctx, recorder, end)
}

/// The branch the run publishes to: the `mainline` setting, else the
/// primary checkout's branch.
fn mainline(repo: &git::Repo, setting: &str) -> anyhow::Result<String> {
    if !setting.is_empty() {
        return Ok(setting.to_string());
    }
    repo.primary_branch()?.ok_or_else(|| {
        exit::refuse(
            "the primary checkout is detached and no mainline is set",
            "check out the mainline branch, or set `mainline` in .vitrify/config.toml",
        )
    })
}

/// Refuses when a file under an SDD directory differs from `HEAD`: the run
/// builds commits and would not see it.
fn refuse_uncommitted(
    repo: &git::Repo,
    model: &spec::Repo,
    behind: Option<&str>,
) -> anyhow::Result<()> {
    let dirs: BTreeSet<&str> = model
        .sdds
        .iter()
        .map(|s| {
            if s.dir.is_empty() {
                "."
            } else {
                s.dir.as_str()
            }
        })
        .collect();
    if dirs.is_empty() {
        return Ok(());
    }
    let dirs: Vec<&str> = dirs.into_iter().collect();
    let paths = repo.uncommitted(&dirs)?;
    if paths.is_empty() {
        return Ok(());
    }
    // a primary checkout still behind shows mainline's own changes as
    // edits; what is in the way is the cause, and its fix the fix
    if let Some(behind) = behind {
        return Err(exit::Exit::new(exit::REFUSED, format!("error: {behind}")).into());
    }
    Err(exit::refuse(
        format!(
            "uncommitted changes under an SDD directory: {}",
            paths.join(", ")
        ),
        "commit the spec first (`vitrify plan` shows what they change)",
    ))
}

/// The SDDs lint blocks, with their reasons; a cycle among SDDs refuses the
/// whole run instead.
fn lint_blocked(
    model: &spec::Repo,
    graph: &Graph,
    budget: usize,
) -> anyhow::Result<BTreeMap<String, String>> {
    let findings = lint::lint(model, graph, budget);
    let cycles = lint::refuses_run(&findings);
    if !cycles.is_empty() {
        return Err(exit::refuse(
            format!("SDDs depend on each other: {}", cycles.join("; ")),
            "remove a `depends_on` entry from each cycle (`vitrify lint` shows them)",
        ));
    }
    Ok(lint::blocked_sdds(&findings, graph))
}

/// Publishing pushes when `origin` exists and fetching mainline from it
/// works now; returns that and the remote to name.
fn push_mode(repo: &git::Repo, mainline: &str) -> (bool, Option<String>) {
    match repo.origin_url() {
        Ok(Some(_)) => match repo.fetch(mainline) {
            Ok(Some(_)) => (true, Some("origin".to_string())),
            Ok(None) => {
                warn(&format!(
                    "origin has no branch {mainline}, so publishing moves the local branch only"
                ));
                (false, None)
            }
            Err(err) => {
                warn(&format!(
                    "cannot fetch {mainline} from origin ({}), so publishing moves the local branch only",
                    err.detail
                ));
                (false, None)
            }
        },
        _ => (false, None),
    }
}

/// Prints the process groups a dead earlier run left alive, each with the
/// command that ends it. The lock is held, so a record that says it is
/// running is a run that died.
fn warn_dead_run(root: &Path) {
    let Ok(Some(dir)) = runs::latest_run(root) else {
        return;
    };
    let Ok(snapshot) = Snapshot::read(&dir.snapshot()) else {
        return;
    };
    if snapshot.state != RunState::Running {
        return;
    }
    let alive: Vec<_> = snapshot
        .process_groups
        .iter()
        .filter(|g| crate::engine::snapshot::process_group_alive(g.pgid))
        .collect();
    for group in alive {
        warn(&format!(
            "{} died and left process group {} alive ({}) → kill -TERM -- -{}",
            snapshot.job, group.pgid, group.label, group.pgid
        ));
    }
}

/// Each SDD's phase as the run starts, for the first snapshot.
fn start_phases(
    plan: &Plan,
    model: &spec::Repo,
    blocked: &BTreeMap<String, String>,
) -> BTreeMap<String, SddRow> {
    plan.sdds
        .iter()
        .filter(|s| is_active(model, &s.slug))
        .map(|s| {
            let phase = if blocked.contains_key(&s.slug) {
                Phase::Blocked
            } else if s.units.iter().any(plan::UnitPlan::wants_session) {
                Phase::Generating
            } else if s.test.is_some() {
                Phase::Waiting
            } else {
                Phase::Clean
            };
            (s.slug.clone(), SddRow { phase, passes: 0 })
        })
        .collect()
}

fn is_active(model: &spec::Repo, slug: &str) -> bool {
    model
        .sdd(slug)
        .is_some_and(|s| s.is_supported() && s.status == Some(SddStatus::Active))
}

/// What the scheduler starts from: the Active SDDs in topological order,
/// each unit that needs code (unless the work branch supplies it) with its
/// reasons, and the blocks. An SDD's recorded test time counts for
/// priority only when it needs testing, as the plan's priority says.
fn run_plan(
    job: &str,
    plan: &Plan,
    model: &spec::Repo,
    graph: &Graph,
    blocked: &BTreeMap<String, String>,
    supplied: &[UnitRef],
) -> RunPlan {
    let set = |slugs: Vec<&str>| -> BTreeSet<String> {
        slugs
            .into_iter()
            .filter(|s| is_active(model, s))
            .map(str::to_string)
            .collect()
    };
    let sdds = plan
        .sdds
        .iter()
        .filter(|s| is_active(model, &s.slug))
        .map(|s| SddPlan {
            slug: s.slug.clone(),
            upstream: set(graph.upstream(&s.slug)),
            downstream: set(graph.downstream(&s.slug)),
            blocked: blocked.get(&s.slug).cloned(),
            recorded_key: s.recorded_key.clone(),
            recorded_seconds: if s.test.is_some() { s.seconds } else { 0 },
            units: s
                .units
                .iter()
                .map(|u| {
                    let carried = supplied.iter().any(|r| r.sdd == s.slug && r.unit == u.id);
                    let reasons: Vec<String> =
                        u.needs_code.iter().map(ToString::to_string).collect();
                    UnitPlan {
                        id: u.id.clone(),
                        needs_code: (u.wants_session() && !carried).then(|| reasons.join(", ")),
                        blocked: u.blocked.as_ref().map(ToString::to_string),
                    }
                })
                .collect(),
        })
        .collect();
    RunPlan {
        job: job.to_string(),
        sdds,
        facts: TreeFacts::default(),
        carried: supplied.to_vec(),
    }
}

/// The report of a run with nothing to do: every SDD clean.
fn nothing_to_do(plan: &RunPlan) -> Report {
    Report {
        verdict: Verdict::Complete,
        sdds: plan
            .sdds
            .iter()
            .map(|s| SddLine {
                slug: s.slug.clone(),
                outcome: Outcome::Clean,
            })
            .collect(),
        flaky: Vec::new(),
        notes: Vec::new(),
        figures: Figures::default(),
    }
}

/// Brings a primary checkout an earlier run left behind up to mainline, as
/// every run's end does; the warning while something is still in the way.
fn catch_up(repo: &git::Repo, mainline: &str, head: &str, model: &spec::Repo) -> Option<String> {
    let lock = Arc::new(Mutex::new(Guarded {
        work: head.to_string(),
        seq: 0,
        tip: head.to_string(),
    }));
    let specs = RwLock::new(Arc::new(model.clone()));
    let recorded = Mutex::new(BTreeMap::new());
    let ctx = land::RepoCtx {
        repo,
        lock: &lock,
        job: "",
        mainline,
        push: false,
        run_base: head,
        specs: &specs,
        recorded: &recorded,
    };
    // the work branch is not this run's, so it is left as it is
    match publish::finish(&ctx, false) {
        Ok(behind) => behind,
        Err(err) => {
            warn(&format!("{err:#}"));
            None
        }
    }
}

fn sched_cfg(settings: &config::Settings) -> SchedCfg {
    SchedCfg {
        workers: settings.run.workers,
        repair_attempts: settings.run.repair_attempts,
        repair_cycles: settings.run.repair_cycles,
    }
}

/// Runs the scheduler over the real executors until the run is over.
fn schedule(
    ctx: &Arc<RunCtx>,
    recorder: &mut Recorder,
    plan: RunPlan,
    settings: &config::Settings,
) -> RunEnd {
    let (tx, rx) = mpsc::channel();
    let _watcher = signals::Watcher::start(tx.clone(), Msg::Signal);
    let records = RunRecords {
        recorder,
        root: ctx.repo.toplevel().to_path_buf(),
        print: std::io::stdout().is_terminal(),
        error: None,
    };
    let sched = Sched::new(
        plan,
        sched_cfg(settings),
        RealExec(Arc::clone(ctx)),
        records,
        tx,
    );
    sched::run_loop(sched, rx)
}

/// Catches the primary checkout up, deletes the work branch after
/// `Complete.`, keeps the report and returns the exit status.
fn finish(ctx: &Arc<RunCtx>, recorder: Recorder, mut end: RunEnd) -> anyhow::Result<u8> {
    let complete = end.state == RunState::Complete;
    match publish::finish(&ctx.repo_ctx(), complete) {
        Ok(Some(behind)) => {
            if !end.report.notes.contains(&behind) {
                end.report.notes.push(behind);
            }
        }
        Ok(None) => {}
        Err(err) => warn(&format!("{err:#}")),
    }
    let _ = fs_err::remove_dir_all(ctx.scratch());
    let rendered = end.report.render();
    let exit = recorder.finish(end.state, Some(end.report))?;
    say(rendered.trim_end());
    for group in &end.groups {
        warn(&format!(
            "process group {} is still alive ({}) → kill -TERM -- -{}",
            group.pgid, group.label, group.pgid
        ));
    }
    match end.error {
        Some(message) => Err(exit::Exit::new(exit::ERROR, message).into()),
        None => Ok(exit),
    }
}

/// The run's records for the scheduler: each event appended (and printed in
/// a terminal), each snapshot's progress written to `run.json`, log paths
/// made relative to the repository root.
struct RunRecords<'a> {
    recorder: &'a mut Recorder,
    root: PathBuf,
    print: bool,
    /// The first record that could not be written; reported once.
    error: Option<String>,
}

impl RunRecords<'_> {
    fn relative(&self, path: &str) -> String {
        Path::new(path)
            .strip_prefix(&self.root)
            .map_or_else(|_| path.to_string(), |p| p.display().to_string())
    }

    fn failed(&mut self, err: anyhow::Error) {
        if self.error.is_none() {
            warn(&format!("cannot write the run's records: {err:#}"));
            self.error = Some(format!("{err:#}"));
        }
    }
}

impl Records for RunRecords<'_> {
    fn event(&mut self, mut event: Event) {
        if let Event::Step { log: Some(log), .. } = &mut event {
            *log = self.relative(log);
        }
        if self.print {
            let time = now_utc();
            say(&format!("{} {}", &time[11..19], event.summary()));
        }
        if let Err(err) = self.recorder.emit(event) {
            self.failed(err);
        }
    }

    fn snapshot(&mut self, snapshot: &Snapshot) {
        let mut progress = snapshot.clone();
        for f in &mut progress.failing {
            f.log = self.relative(&f.log);
        }
        if let Err(err) = self
            .recorder
            .update(|snap| sched::copy_progress(&progress, snap))
        {
            self.failed(err);
        }
    }
}

/// One line to stdout; a closed pipe is the reader's choice.
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// One line to stderr.
fn warn(text: &str) {
    let _ = writeln!(std::io::stderr(), "warning: {text}");
}
