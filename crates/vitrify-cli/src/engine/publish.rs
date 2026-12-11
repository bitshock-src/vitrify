//! Publishing: one SDD's tested changes as one commit on the mainline tip,
//! built with a temporary index, pushed (never forced) or moved by
//! compare-and-swap; what to do when mainline moved meanwhile; the primary
//! checkout following; and the end of the run.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};

use anyhow::{Context, Result};
use vitrify_core::graph::Graph;
use vitrify_core::hash;
use vitrify_core::spec::{self, Sdd};
use vitrify_core::state::{State, TestRecord};

use super::job::{Follow, Guarded, Oid, PublishInput, PublishOut};
pub use super::land::RepoCtx;
use super::land::{
    BASE_TRAILER, WORK_REF, facts_of, in_bundle, landable, move_work, read_state, spec_path,
};
use crate::git::{CheckoutFollow, PushOutcome, RefUpdate, Repo, TreeEntry};
use crate::specs;

/// The trailer naming the run that published a commit.
pub const RUN_TRAILER: &str = "Vitrify-Run";

/// Lost races in a row after which the SDD is blocked.
pub const MAX_RACES: u32 = 5;

/// Publishes one SDD: its owned paths that differ between the run's base
/// and `input.commit`, its `state.json` and its new questions, in one
/// commit on the mainline tip. When mainline moved since this run last saw
/// it: a change to a file this SDD generated blocks it; a change to an
/// input of its test key or to its spec is merged into the work branch and
/// it is tested again ([`PublishOut::Retest`]); anything else is built on.
/// A lost race starts over; the fifth blocks the SDD.
pub fn publish(ctx: &RepoCtx, input: &PublishInput) -> Result<PublishOut> {
    let (model, _) = specs::at_commit(ctx.repo, &input.commit)?;
    let sdd = model
        .sdd(&input.sdd)
        .filter(|s| s.is_supported())
        .with_context(|| format!("no SDD `{}` at {}", input.sdd, input.commit))?;
    let graph = Graph::from_repo(&model);
    let edits = if input.code {
        owned_edits(ctx.repo, &model, sdd, ctx.run_base, &input.commit)?
    } else {
        Vec::new()
    };
    let branch = format!("refs/heads/{}", ctx.mainline);
    let mut rejections = 0;
    loop {
        if ctx.push {
            ctx.repo.fetch(ctx.mainline)?.with_context(|| {
                format!(
                    "origin has no branch {} → push it, or set `mainline`",
                    ctx.mainline
                )
            })?;
        }
        let mut g = ctx.guard();
        let tip = read_tip(ctx)?;
        if tip != g.tip {
            let moved = ctx.repo.changed_paths(&g.tip, &tip)?;
            let landed: BTreeSet<String> =
                owned_paths(ctx.repo, &model, sdd, ctx.run_base, &g.work)?
                    .into_iter()
                    .collect();
            let hit: Vec<&str> = moved
                .iter()
                .filter(|p| landed.contains(*p))
                .map(String::as_str)
                .collect();
            if !hit.is_empty() {
                return Ok(PublishOut::Blocked {
                    cause: format!("mainline changed generated files: {}", hit.join(", ")),
                });
            }
            if moved.iter().any(|p| is_input(&model, &graph, sdd, p)) {
                return merge_mainline(ctx, g, &model, &tip);
            }
            g.tip = tip.clone();
        }
        let built = build(ctx, &model, sdd, input, &edits, &tip)?;
        let won = if ctx.push {
            ctx.repo.push(&built.commit, ctx.mainline)? == PushOutcome::Pushed
        } else {
            ctx.repo.update_ref(&branch, &built.commit, &tip)? == RefUpdate::Updated
        };
        if !won {
            rejections += 1;
            if rejections >= MAX_RACES {
                return Ok(PublishOut::Blocked {
                    cause: "mainline keeps moving".into(),
                });
            }
            continue;
        }
        g.tip = built.commit.clone();
        ctx.recorded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sdd.slug.clone(), built.state);
        let follow = follow_mainline(ctx, &tip, &built.commit);
        if input.code {
            // a published SDD's repairs are done: their kept work goes
            let _ = ctx
                .repo
                .delete_ref(&super::partial::sdd_ref(&input.sdd), None);
        }
        return Ok(PublishOut::Published {
            commit: built.commit,
            follow,
            rejections,
            asked: built.asked,
        });
    }
}

/// Ends the run's hold on the work branch: deletes it after `Complete.`
/// (`complete`), keeps it otherwise, and brings a primary checkout that was
/// left behind up to mainline. `Some(warning)` when it is still behind.
pub fn finish(ctx: &RepoCtx, complete: bool) -> Result<Option<String>> {
    let g = ctx.guard();
    if complete {
        match ctx.repo.delete_ref(WORK_REF, Some(&g.work))? {
            RefUpdate::Updated | RefUpdate::Moved { current: None } => {}
            RefUpdate::Moved { current: Some(at) } => anyhow::bail!(
                "{WORK_REF} moved outside this run (it is at {at}), so it was kept → delete it with `git update-ref -d {WORK_REF}` once nothing else uses it"
            ),
        }
    }
    let Some(marker) = marker_path(ctx.repo) else {
        return Ok(None);
    };
    if !marker.exists() {
        return Ok(None);
    }
    let branch = format!("refs/heads/{}^{{commit}}", ctx.mainline);
    let Some(target) = ctx.repo.rev_parse(&branch)? else {
        return Ok(None);
    };
    Ok(match follow_primary(ctx, &target, &target) {
        Follow::Behind { warning } => Some(warning),
        Follow::Followed | Follow::NotCheckedOut => None,
    })
}

/// A publish commit, before it is pushed.
struct Built {
    commit: Oid,
    state: State,
    asked: Vec<String>,
}

fn build(
    ctx: &RepoCtx,
    model: &spec::Repo,
    sdd: &Sdd,
    input: &PublishInput,
    edits: &[(String, Option<TreeEntry>)],
    tip: &str,
) -> Result<Built> {
    let state_path = spec_path(&sdd.dir, "state.json");
    let mut b = ctx.repo.commit_builder(Some(tip))?;
    for (path, entry) in edits {
        match entry {
            Some(e) => b.put_entry(e),
            None => b.delete(path),
        };
    }
    let mut state = read_state(ctx.repo, tip, &state_path)?.unwrap_or_default();
    if input.code {
        let work = sdd.state.clone().unwrap_or_default();
        for u in &sdd.units {
            if let Some(trace) = work.unit(&u.id).and_then(|r| r.trace.clone()) {
                state.set_trace(&u.id, trace);
            }
            state.set_code(&u.id, hash::code_hash(&model.tree, u));
        }
        for id in input.generated.iter().chain(&input.repaired) {
            state.set_blocked(id, Vec::new());
        }
        if let Some((key, seconds)) = &input.pass {
            state.set_test(TestRecord {
                key: key.clone(),
                run: ctx.job.to_string(),
                seconds: *seconds,
            });
        }
    }
    let mut asked = Vec::new();
    if !input.questions.is_empty() {
        let path = spec_path(&sdd.dir, "decisions.md");
        let text = ctx
            .repo
            .blob_reader()?
            .read(&format!("{tip}:{path}"))?
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let today = super::events::now_utc();
        let (text, ids) =
            append_questions(text, &sdd.slug, ctx.job, &input.questions, &today[..10]);
        // each unit is parked on every question it asked: its list is
        // replaced, since a unit that had a session has no open one left
        let mut parked: std::collections::BTreeMap<&str, Vec<String>> =
            std::collections::BTreeMap::new();
        for ((unit, _), id) in input.questions.iter().zip(&ids) {
            parked.entry(unit.as_str()).or_default().push(id.clone());
        }
        for (unit, ids) in parked {
            if let Some(u) = sdd.unit(unit) {
                state.set_trace(unit, hash::trace(model, sdd, u));
            }
            state.set_blocked(unit, ids);
        }
        b.put_bytes(&path, TreeEntry::FILE, text.into_bytes());
        asked = ids;
    }
    state.retain_units(sdd.units.iter().map(|u| u.id.as_str()));
    b.put_bytes(&state_path, TreeEntry::FILE, state.to_json().into_bytes());
    let (generated, repaired, by_hand): (&[String], &[String], &[String]) = if input.code {
        (&input.generated, &input.repaired, &input.hand_fixed)
    } else {
        (&[], &[], &[])
    };
    let message = subject(&sdd.slug, generated, repaired, by_hand, &asked);
    let commit = b.commit(&[tip], &message, &[(RUN_TRAILER, ctx.job)])?;
    Ok(Built {
        commit,
        state,
        asked,
    })
}

/// `vitrify: publish calc — generated U-004, U-005; repaired U-004; fixed by
/// hand U-003; asked Q-012`, empty clauses left out; `— tested` when all are
/// empty.
pub fn subject(
    slug: &str,
    generated: &[String],
    repaired: &[String],
    by_hand: &[String],
    asked: &[String],
) -> String {
    let clauses: Vec<String> = [
        ("generated", generated),
        ("repaired", repaired),
        ("fixed by hand", by_hand),
        ("asked", asked),
    ]
    .into_iter()
    .filter(|(_, ids)| !ids.is_empty())
    .map(|(verb, ids)| format!("{verb} {}", ids.join(", ")))
    .collect();
    let tail = if clauses.is_empty() {
        "tested".to_string()
    } else {
        clauses.join("; ")
    };
    format!("vitrify: publish {slug} — {tail}")
}

/// `decisions.md` with each question appended as the next free `Q-###`,
/// and the ids given. Every byte of the file stays as it was: entries are
/// appended after it, after a blank line when its last line is no list
/// item. The one byte it may add before them is the final newline a file
/// lacks, since an entry cannot start on the last line's end (lint notes
/// such a file). A missing file is started.
pub fn append_questions(
    text: Option<String>,
    slug: &str,
    job: &str,
    questions: &[(String, String)],
    date: &str,
) -> (String, Vec<String>) {
    let mut text =
        text.unwrap_or_else(|| format!("# Decisions and questions — {slug}\n\n## Questions\n"));
    let mut next = text
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("- **Q-"))
        .filter_map(|r| {
            let digits: String = r.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        })
        .max()
        .unwrap_or(0);
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let last = text.lines().next_back().unwrap_or("");
    if !text.is_empty() && !last.trim().is_empty() && !last.trim_start().starts_with("- ") {
        text.push('\n');
    }
    let mut ids = Vec::new();
    for (unit, question) in questions {
        next += 1;
        let id = format!("Q-{next:03}");
        let q = question.split_whitespace().collect::<Vec<_>>().join(" ");
        let stop = if q.ends_with(['.', '?', '!']) {
            ""
        } else {
            "."
        };
        text.push_str(&format!(
            "- **{id}** ({date}, open) — reported by {job} on {unit}: {q}{stop} Blocks {unit}.\n"
        ));
        ids.push(id);
    }
    (text, ids)
}

/// The SDD's owned paths that differ between `from` and `to`.
fn owned_paths(
    repo: &Repo,
    model: &spec::Repo,
    sdd: &Sdd,
    from: &str,
    to: &str,
) -> Result<Vec<String>> {
    if from == to {
        return Ok(Vec::new());
    }
    Ok(repo
        .changed_paths(from, to)?
        .into_iter()
        .filter(|p| sdd.units.iter().any(|u| landable(model, u, p)))
        .collect())
}

/// [`owned_paths`], each with its entry at `to` (`None`: deleted there).
fn owned_edits(
    repo: &Repo,
    model: &spec::Repo,
    sdd: &Sdd,
    from: &str,
    to: &str,
) -> Result<Vec<(String, Option<TreeEntry>)>> {
    let paths = owned_paths(repo, model, sdd, from, to)?;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let entries = repo.ls_tree(to)?;
    Ok(paths
        .into_iter()
        .map(|p| {
            let entry = entries.iter().find(|e| e.path == p).cloned();
            (p, entry)
        })
        .collect())
}

/// Whether a change to `path` moves the SDD's test key or its spec: a file
/// under its directory, an upstream `sdd.md` (their commands), or an input.
/// No other SDD's `state.json` is.
fn is_input(model: &spec::Repo, graph: &Graph, sdd: &Sdd, path: &str) -> bool {
    let matches = |globs: &[vitrify_core::glob::Glob]| globs.iter().any(|g| g.matches(path));
    if in_bundle(&sdd.dir, path) {
        return true;
    }
    if model
        .sdds
        .iter()
        .any(|s| path == spec_path(&s.dir, "state.json"))
    {
        return false;
    }
    for up in graph.upstream(&sdd.slug) {
        if let Some(u) = model.sdd(up)
            && (u.file.path == path || (matches(&u.scope_roots) && !matches(&u.tests)))
        {
            return true;
        }
    }
    if matches(&sdd.scope_roots) {
        return true;
    }
    match &sdd.inputs {
        Some(globs) => matches(globs),
        None => !model
            .sdds
            .iter()
            .any(|s| s.dir.is_empty() || in_bundle(&s.dir, path) || matches(&s.scope_roots)),
    }
}

/// The mainline tip: origin's branch as last fetched when pushing, else the
/// local branch.
fn read_tip(ctx: &RepoCtx) -> Result<Oid> {
    let name = if ctx.push {
        format!("refs/remotes/origin/{}", ctx.mainline)
    } else {
        format!("refs/heads/{}", ctx.mainline)
    };
    ctx.repo
        .rev_parse(&format!("{name}^{{commit}}"))?
        .with_context(|| format!("{name} is missing → check `git branch -a`"))
}

/// Merges mainline's `tip` into the work branch (under the lock `g`),
/// refreshes the spec model, and returns the facts there for a new test
/// pass; or blocks the SDD on a conflict.
fn merge_mainline(
    ctx: &RepoCtx,
    mut g: MutexGuard<'_, Guarded>,
    model: &spec::Repo,
    tip: &Oid,
) -> Result<PublishOut> {
    let work = g.work.clone();
    let merged = match merge_into(ctx, model, &work, tip)? {
        Ok(commit) => commit,
        Err(paths) => {
            return Ok(PublishOut::Blocked {
                cause: format!(
                    "mainline conflicts with the work branch: {}",
                    paths.join(", ")
                ),
            });
        }
    };
    if merged != work {
        move_work(ctx.repo, &merged, Some(&work))?;
        g.work = merged.clone();
        g.seq += 1;
    }
    g.tip = tip.clone();
    let seq = g.seq;
    let (fresh, mut loader) = specs::at_commit(ctx.repo, &merged)?;
    let fresh = Arc::new(fresh);
    *ctx.specs.write().unwrap_or_else(|e| e.into_inner()) = fresh.clone();
    drop(g);
    let facts = facts_of(ctx, &fresh, &mut loader, &merged, seq)?;
    Ok(PublishOut::Retest { facts })
}

/// The commit that merges `tip` into `work`: `work` when it has `tip`
/// already, `tip` when `work` has nothing more, else a merge commit with
/// `Vitrify-Base: <tip>`. A `state.json` both sides changed is merged by
/// its records: mainline's, with the work branch's traces. `Err` names the
/// paths that conflict otherwise.
fn merge_into(
    ctx: &RepoCtx,
    model: &spec::Repo,
    work: &str,
    tip: &str,
) -> Result<Result<Oid, Vec<String>>> {
    let repo = ctx.repo;
    if repo.is_ancestor(tip, work)? {
        return Ok(Ok(work.to_string()));
    }
    if repo.is_ancestor(work, tip)? {
        return Ok(Ok(tip.to_string()));
    }
    let ran = repo
        .call([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            work,
            tip,
        ])
        .run()?;
    if !matches!(ran.code, Some(0 | 1)) {
        return Err(ran.error().into());
    }
    let mut fields = ran
        .stdout
        .split(|&b| b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).trim().to_string());
    let tree = fields.next().unwrap_or_default();
    let conflicted: BTreeSet<String> = fields.collect();
    let base = repo.call(["merge-base", work, tip]).text()?;
    let ours: BTreeSet<String> = repo.changed_paths(&base, work)?.into_iter().collect();
    let theirs: BTreeSet<String> = repo.changed_paths(&base, tip)?.into_iter().collect();
    let states: Vec<String> = model
        .sdds
        .iter()
        .map(|s| spec_path(&s.dir, "state.json"))
        .filter(|p| ours.contains(p) && theirs.contains(p))
        .collect();
    let rest: Vec<String> = conflicted
        .into_iter()
        .filter(|p| !states.contains(p))
        .collect();
    if !rest.is_empty() {
        return Ok(Err(rest));
    }
    let mut b = repo.commit_builder(Some(&tree))?;
    for path in &states {
        let mut merged = read_state(repo, tip, path)?.unwrap_or_default();
        for (id, rec) in read_state(repo, work, path)?.unwrap_or_default().units {
            if let Some(trace) = rec.trace {
                merged.set_trace(&id, trace);
            }
        }
        b.put_bytes(path, TreeEntry::FILE, merged.to_json().into_bytes());
    }
    let commit = b.commit(
        &[work, tip],
        &format!("vitrify: merge {}", ctx.mainline),
        &[(BASE_TRAILER, tip)],
    )?;
    Ok(Ok(commit))
}

/// After mainline moved from `from` to `to`: when pushing, the local branch
/// follows by compare-and-swap when it is an ancestor of `to`; then the
/// primary checkout follows.
fn follow_mainline(ctx: &RepoCtx, from: &str, to: &str) -> Follow {
    if !ctx.push {
        return follow_primary(ctx, from, to);
    }
    let branch = format!("refs/heads/{}", ctx.mainline);
    let local = match ctx.repo.rev_parse(&branch) {
        Ok(Some(local)) => local,
        Ok(None) => return Follow::NotCheckedOut,
        Err(e) => return behind_if_checked_out(ctx, e.to_string()),
    };
    let ahead = !matches!(ctx.repo.is_ancestor(&local, to), Ok(true));
    if ahead || ctx.repo.update_ref(&branch, to, &local).ok() != Some(RefUpdate::Updated) {
        let short = &local[..local.len().min(7)];
        return behind_if_checked_out(
            ctx,
            format!(
                "local {} stays at {short}: it has commits origin lacks → `git pull --rebase`",
                ctx.mainline
            ),
        );
    }
    follow_primary(ctx, &local, to)
}

fn behind_if_checked_out(ctx: &RepoCtx, warning: String) -> Follow {
    match ctx.repo.primary_branch() {
        Ok(Some(b)) if b == ctx.mainline => Follow::Behind { warning },
        _ => Follow::NotCheckedOut,
    }
}

/// `<primary checkout>/.vitrify/primary-behind`.
fn marker_path(repo: &Repo) -> Option<PathBuf> {
    let primary = repo.primary_checkout().ok().flatten()?;
    Some(primary.join(".vitrify").join("primary-behind"))
}

/// Brings the primary checkout from `from` (or from the commit a
/// `.vitrify/primary-behind` marker names) to `to`. When a local change is
/// in the way nothing is touched, the marker records `<from> <to>`, and the
/// warning names the paths.
fn follow_primary(ctx: &RepoCtx, from: &str, to: &str) -> Follow {
    let marker = marker_path(ctx.repo);
    let from = marker
        .as_ref()
        .and_then(|m| std::fs::read_to_string(m).ok())
        .and_then(|t| t.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| from.to_string());
    let remove = || {
        if let Some(m) = &marker {
            let _ = std::fs::remove_file(m);
        }
    };
    match ctx.repo.follow_primary(ctx.mainline, &from, to) {
        CheckoutFollow::NotCheckedOut => {
            remove();
            Follow::NotCheckedOut
        }
        CheckoutFollow::Followed => {
            remove();
            Follow::Followed
        }
        CheckoutFollow::LeftAsIs { paths, detail } => {
            if let Some(m) = &marker {
                let _ = m.parent().map(std::fs::create_dir_all);
                let _ = std::fs::write(m, format!("{from} {to}\n"));
            }
            let what = if paths.is_empty() {
                detail
            } else {
                format!("{} in the way", paths.join(", "))
            };
            let short = &from[..from.len().min(7)];
            Follow::Behind {
                warning: format!(
                    "the primary checkout still holds {short}: {what} → move them aside and run `git read-tree -m -u {from} HEAD`, or run vitrify again"
                ),
            }
        }
    }
}
