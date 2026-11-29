//! `vitrify plan`: what a run would do now, from the working tree,
//! uncommitted edits included. The report itself is
//! [`vitrify_core::plan::Report`], which `vitrify run` prints too.

use std::collections::BTreeMap;

use vitrify_core::graph::Graph;
use vitrify_core::hash::GlobalRegions;
use vitrify_core::lint;
use vitrify_core::plan::{self, Context, Plan, Report};
use vitrify_core::spec;

use crate::cli::PlanArgs;
use crate::engine::job::UnitRef;
use crate::engine::land;
use crate::exit;
use crate::git;
use crate::{config, harness, specs};

pub fn run(args: &PlanArgs) -> anyhow::Result<u8> {
    let config = config::current()?;
    let repo = crate::cmd::open_repo()?;
    let (model, mut loader) = specs::working_tree(&repo)?;
    require_readable(&model)?;
    let graph = Graph::from_repo(&model);
    let regions = GlobalRegions::load(&model, &mut loader).map_err(|e| anyhow::anyhow!(e.0))?;
    let plan = plan::plan(&model, &graph, &regions);

    let dirs: Vec<&str> = model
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
    let uncommitted = if dirs.is_empty() {
        Vec::new()
    } else {
        repo.uncommitted(&dirs)?
    };
    let budget = usize::try_from(config.settings.lint.readset_budget_bytes).unwrap_or(usize::MAX);
    let ctx = Context {
        harness: harness::select(&config.settings, &config.probe, &config.profiles)
            .ok()
            .map(|s| s.kind.name().to_string()),
        workers: config.settings.run.workers,
        budget,
        blocked: lint_blocked(&model, &graph, budget),
        supplied: supplied(&repo, &model, &plan)?,
        uncommitted,
    };
    let report = Report::build(&model, &graph, &plan, ctx);
    if args.json {
        print!("{}", report.to_json());
    } else {
        print!("{}", report.render());
    }
    Ok(exit::OK)
}

/// The SDDs a run would not build for lint's sake: every SDD on a cycle,
/// with its path, and every SDD with a lint error, with its first. The
/// report blocks the SDDs downstream of them itself.
fn lint_blocked(model: &spec::Repo, graph: &Graph, budget: usize) -> Vec<plan::SddBlock> {
    let mut causes: BTreeMap<String, String> = plan::lint_blocked(model, graph)
        .into_iter()
        .map(|b| (b.sdd, b.cause))
        .collect();
    for finding in lint::lint(model, graph, budget) {
        if finding.is_error() && model.sdd(&finding.slug).is_some() {
            causes.entry(finding.slug.clone()).or_insert_with(|| {
                format!("[{}] {}: {}", finding.check, finding.subject, finding.cause)
            });
        }
    }
    causes
        .into_iter()
        .map(|(sdd, cause)| plan::SddBlock { sdd, cause })
        .collect()
}

/// The units the previous work branch carries over at `HEAD`, as `(slug,
/// unit id)`: those it landed whose trace still matches and whose owned
/// paths `HEAD` has not changed since its base, among the units the plan
/// would generate.
pub fn supplied(
    repo: &git::Repo,
    model: &spec::Repo,
    plan: &Plan,
) -> anyhow::Result<Vec<(String, String)>> {
    let Some(prev) = land::previous_work(repo)? else {
        return Ok(Vec::new());
    };
    let Some(head) = repo.rev_parse("HEAD^{commit}")? else {
        return Ok(Vec::new());
    };
    Ok(wanted(plan, land::supplied(model, &head, &prev, repo)?)
        .into_iter()
        .map(|u| (u.sdd, u.unit))
        .collect())
}

/// Of `units`, those the plan would give a session.
pub fn wanted(plan: &Plan, units: Vec<UnitRef>) -> Vec<UnitRef> {
    units
        .into_iter()
        .filter(|u| {
            plan.sdd(&u.sdd)
                .and_then(|s| s.unit(&u.unit))
                .is_some_and(plan::UnitPlan::wants_session)
        })
        .collect()
}

/// Refuses, exit 3, when a spec file cannot be read into the model
/// ([`plan::unreadable`]): each problem but the last goes to stderr, the
/// last is the error.
pub fn require_readable(model: &spec::Repo) -> anyhow::Result<()> {
    let mut found = plan::unreadable(model);
    let Some(last) = found.pop() else {
        return Ok(());
    };
    let line = |u: &plan::Unreadable| {
        let at = u.file.line.map(|l| format!(":{l}")).unwrap_or_default();
        (
            format!("{}{at}: {}", u.file.path, u.file.message),
            u.fix.clone(),
        )
    };
    for u in &found {
        let (cause, fix) = line(u);
        eprintln!("error: {cause} → {fix}");
    }
    let (cause, fix) = line(&last);
    Err(exit::refuse(cause, fix))
}
