//! Landing: a finished session's owned files written onto the work branch
//! in one commit, without a checkout; what the scheduler needs to know about
//! the work branch at a head; and the previous run's work branch carried
//! over into this one.
//!
//! Every work-branch commit records the mainline commit it was built on with
//! the trailer `Vitrify-Base: <oid>`; a commit without one is its own base.
//! A landing copies its parent's base, a merge of mainline names the merged
//! tip, and a carry-over names the mainline head it starts from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use anyhow::{Context, Result, anyhow, bail};
use vitrify_core::graph::Graph;
use vitrify_core::hash::{self, DefaultInputs, GlobalRegions, SDD_KEY, UNIT_KEY};
use vitrify_core::plan;
use vitrify_core::spec::{self, Sdd, Unit};
use vitrify_core::state::{State, Trace};
use vitrify_core::tree::ObjectLoader;

use super::job::{Guarded, LandOutput, Oid, RepoLock, Role, SddFacts, Slug, TreeFacts, UnitRef};
use crate::git::{Change, RefUpdate, Repo, TreeEntry};
use crate::specs::{self, GitLoader};

/// The work branch.
pub const WORK_REF: &str = "refs/vitrify/work";

/// The trailer naming a work-branch commit's mainline base.
pub const BASE_TRAILER: &str = "Vitrify-Base";

/// What landing and publishing read from the run: the fields of the run's
/// context they need, borrowed, so the run passes its own straight in.
#[derive(Clone, Copy)]
pub struct RepoCtx<'a> {
    pub repo: &'a Repo,
    /// Guards the work branch and mainline.
    pub lock: &'a RepoLock,
    /// The run's job id, for `Vitrify-Run:` and the test record.
    pub job: &'a str,
    /// The mainline branch's short name.
    pub mainline: &'a str,
    /// Publish by pushing to `origin` (else by moving the local branch).
    pub push: bool,
    /// The mainline head the run started from.
    pub run_base: &'a str,
    /// The spec model at the work head; replaced when mainline is merged in.
    pub specs: &'a RwLock<Arc<spec::Repo>>,
    /// Mainline's `state.json` per SDD, as last read or published.
    pub recorded: &'a Mutex<BTreeMap<Slug, State>>,
}

impl RepoCtx<'_> {
    /// The lock, taken; a thread that panicked holding it leaves the refs
    /// consistent, since each move is one compare-and-swap.
    pub fn guard(&self) -> MutexGuard<'_, Guarded> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The current spec model.
    pub fn model(&self) -> Arc<spec::Repo> {
        self.specs.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Lands what a `Done` session changed in its worktree `wt`, checked out
/// at `base`: the paths the unit owns, plus the unit's trace in its SDD's
/// `state.json`, in one commit on the work branch (`vitrify: generate
/// calc:U-004`, or `repair`). The other changed paths are returned as
/// `dropped`. A session that changed nothing still lands its trace.
pub fn land(
    ctx: &RepoCtx,
    unit: &UnitRef,
    role: Role,
    wt: &Path,
    base: &Oid,
) -> Result<LandOutput> {
    let model = ctx.model();
    let (sdd, u) = find_unit(&model, unit)?;
    let worktree = ctx.repo.worktree(wt)?;
    // two independent reads, side by side
    let (changes, trace) = std::thread::scope(|s| {
        let trace = s.spawn(|| trace_at(ctx.repo, &model, sdd, u, base));
        let changes = worktree.changes();
        (changes, trace.join())
    });
    let trace = trace.map_err(|_| anyhow!("reading the trace of {unit} panicked"))??;
    let (kept, dropped): (Vec<Change>, Vec<Change>) = changes?
        .into_iter()
        .partition(|c| landable(&model, u, c.path()));
    let state_path = spec_path(&sdd.dir, "state.json");

    let (head, seq, specs) = {
        let mut g = ctx.guard();
        let work = g.work.clone();
        let (parent_base, state) = read_head(ctx.repo, &work, &state_path)?;
        let mut state = state.unwrap_or_default();
        state.set_trace(&unit.unit, trace);
        // the landing answers for the unit, so the resolved question it was
        // parked on stops counting as a reason it needs code
        state.set_blocked(&unit.unit, Vec::new());
        let mut b = ctx.repo.commit_builder(Some(&work))?;
        b.apply(&kept);
        b.put_bytes(&state_path, TreeEntry::FILE, state.to_json().into_bytes());
        let head = b.commit(
            &[&work],
            &format!("vitrify: {} {unit}", role.as_str()),
            &[(BASE_TRAILER, &parent_base)],
        )?;
        move_work(ctx.repo, &head, Some(&work))?;
        g.work = head.clone();
        g.seq += 1;
        // the unit's work is on the work branch now, so its kept work goes
        let _ = ctx.repo.delete_ref(&super::partial::unit_ref(unit), None);
        // a merge of mainline replaces the model under this lock, so the
        // model now is the one whose spec files `head` has
        (head, g.seq, ctx.model())
    };
    let facts = facts_after(ctx, &specs, &head, seq)?;
    let files: Vec<String> = kept.iter().map(|c| c.path().to_string()).collect();
    Ok(LandOutput {
        head,
        seq,
        changed: !files.is_empty(),
        units: if files.is_empty() {
            Vec::new()
        } else {
            vec![unit.clone()]
        },
        files,
        dropped: dropped.iter().map(|c| c.path().to_string()).collect(),
        conflicts: Vec::new(),
        facts,
    })
}

/// Lands what a repair of the whole SDD `slug` changed in its worktree
/// `wt`, checked out at `base`: each changed path a unit of `scope` (the SDD
/// and its upstream SDDs) owns lands, and each unit whose paths landed has
/// its current trace recorded, since a repair meets the current spec. Every
/// other changed path is dropped. A path another landing changed on the
/// work branch since `base` is a conflict and does not land either, so one
/// landing never overwrites another. One commit, `vitrify: repair calc
/// (U-003, payments:U-001)`; none when nothing lands.
pub fn land_scope(
    ctx: &RepoCtx,
    slug: &str,
    scope: &[String],
    wt: &Path,
    base: &Oid,
) -> Result<LandOutput> {
    let model = ctx.model();
    let changes = ctx.repo.worktree(wt)?.changes()?;
    let in_scope: Vec<(&Sdd, &Unit)> = scope
        .iter()
        .filter_map(|s| model.sdd(s).filter(|s| s.is_supported()))
        .flat_map(|s| s.units.iter().map(move |u| (s, u)))
        .collect();
    let mut kept: Vec<(Change, UnitRef)> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    for c in changes {
        match in_scope.iter().find(|(_, u)| landable(&model, u, c.path())) {
            Some((s, u)) => {
                let owner = UnitRef::new(&s.slug, &u.id);
                kept.push((c, owner));
            }
            None => dropped.push(c.path().to_string()),
        }
    }
    let mut g = ctx.guard();
    let work = g.work.clone();
    let moved: BTreeSet<String> = if work == *base {
        BTreeSet::new()
    } else {
        ctx.repo.changed_paths(base, &work)?.into_iter().collect()
    };
    let (conflicted, kept): (Vec<_>, Vec<_>) = kept
        .into_iter()
        .partition(|(c, _)| moved.contains(c.path()));
    let conflicts: Vec<String> = conflicted
        .iter()
        .map(|(c, _)| c.path().to_string())
        .collect();
    let mut units: Vec<UnitRef> = kept.iter().map(|(_, u)| u.clone()).collect();
    units.sort();
    units.dedup();
    if kept.is_empty() {
        let seq = g.seq;
        drop(g);
        // the session is done: nothing of its work is kept for the next
        let _ = ctx.repo.delete_ref(&super::partial::sdd_ref(slug), None);
        return Ok(LandOutput {
            head: work,
            seq,
            files: Vec::new(),
            dropped,
            conflicts,
            units,
            changed: false,
            facts: TreeFacts::default(),
        });
    }
    let mut b = ctx.repo.commit_builder(Some(&work))?;
    let changes: Vec<Change> = kept.iter().map(|(c, _)| c.clone()).collect();
    b.apply(&changes);
    let mut parent_base = work.clone();
    let mut by_sdd: BTreeMap<&str, Vec<&UnitRef>> = BTreeMap::new();
    for u in &units {
        by_sdd.entry(u.sdd.as_str()).or_default().push(u);
    }
    for (i, (s, us)) in by_sdd.iter().enumerate() {
        let sdd = model.sdd(s).context("an SDD in scope went missing")?;
        let path = spec_path(&sdd.dir, "state.json");
        let (b0, state) = read_head(ctx.repo, &work, &path)?;
        if i == 0 {
            parent_base = b0;
        }
        let mut state = state.unwrap_or_default();
        for u in us {
            let (sdd, unit) = find_unit(&model, u)?;
            state.set_trace(&u.unit, hash::trace(&model, sdd, unit));
            state.set_blocked(&u.unit, Vec::new());
        }
        b.put_bytes(&path, TreeEntry::FILE, state.to_json().into_bytes());
    }
    let named: Vec<String> = units
        .iter()
        .map(|u| {
            if u.sdd == slug {
                u.unit.clone()
            } else {
                u.to_string()
            }
        })
        .collect();
    let head = b.commit(
        &[&work],
        &format!("vitrify: repair {slug} ({})", named.join(", ")),
        &[(BASE_TRAILER, &parent_base)],
    )?;
    move_work(ctx.repo, &head, Some(&work))?;
    g.work = head.clone();
    g.seq += 1;
    let seq = g.seq;
    let _ = ctx.repo.delete_ref(&super::partial::sdd_ref(slug), None);
    let specs = ctx.model();
    drop(g);
    let facts = facts_after(ctx, &specs, &head, seq)?;
    Ok(LandOutput {
        head,
        seq,
        files: changes.iter().map(|c| c.path().to_string()).collect(),
        dropped,
        conflicts,
        units,
        changed: true,
        facts,
    })
}

/// The facts of the work branch at `head`, the move numbered `seq`: per
/// SDD, its test key there, the units whose rows run in its next pass
/// (dirty against mainline's recorded state), and the units that need code
/// (their trace in the work branch's `state.json` does not match their
/// spec) and are not blocked.
pub fn facts_at(ctx: &RepoCtx, head: &Oid, seq: u64) -> Result<TreeFacts> {
    let (model, mut loader) = specs::at_commit(ctx.repo, head)?;
    facts_of(ctx, &model, &mut loader, head, seq)
}

/// The facts at `head`, as [`facts_at`] gives them, for a commit whose spec
/// files are those of `model`: a landing and a carry-over change only owned
/// files and the work branch's `state.json`. So only the tree listing and
/// the `state.json` files that differ from the model's are read; the rest
/// of the model is kept.
pub fn facts_after(ctx: &RepoCtx, model: &spec::Repo, head: &Oid, seq: u64) -> Result<TreeFacts> {
    let mut model = model.clone();
    model.tree = specs::tree_of(ctx.repo.ls_tree(head)?);
    let mut loader = GitLoader(ctx.repo.blob_reader()?);
    let mut moved: Vec<(usize, spec::FileRef)> = Vec::new();
    for (i, sdd) in model.sdds.iter_mut().enumerate() {
        if !sdd.is_supported() {
            continue;
        }
        let path = spec_path(&sdd.dir, "state.json");
        let now = model
            .tree
            .get(&path)
            .filter(|e| e.kind == vitrify_core::tree::EntryKind::Blob)
            .map(|e| spec::FileRef {
                path: path.clone(),
                oid: e.oid.clone(),
            });
        if now.as_ref().map(|f| &f.oid) == sdd.state_file.as_ref().map(|f| &f.oid) {
            continue;
        }
        sdd.state = None;
        sdd.state_file = now.clone();
        if let Some(file) = now {
            moved.push((i, file));
        }
    }
    let oids: Vec<String> = moved.iter().map(|(_, f)| f.oid.clone()).collect();
    if !oids.is_empty() {
        let blobs = loader.load(&oids).map_err(|e| anyhow!(e.0))?;
        for ((i, _), blob) in moved.into_iter().zip(blobs) {
            let text = blob.and_then(|b| String::from_utf8(b).ok());
            model.sdds[i].state = text.and_then(|t| State::parse(&t).ok());
        }
    }
    facts_of(ctx, &model, &mut loader, head, seq)
}

/// The facts at the run's base, from the plan the start made there: the
/// work branch's `state.json` is then mainline's, so a unit is dirty
/// exactly when it runs rows in that plan.
pub fn facts_of_plan(head: &Oid, plan: &plan::Plan) -> TreeFacts {
    let ids = |s: &plan::SddPlan, f: fn(&plan::UnitPlan) -> bool| -> BTreeSet<String> {
        s.units
            .iter()
            .filter(|u| f(u))
            .map(|u| u.id.clone())
            .collect()
    };
    TreeFacts {
        head: head.clone(),
        seq: 0,
        sdds: plan
            .sdds
            .iter()
            .map(|s| {
                let facts = SddFacts {
                    key: s.test_key.clone(),
                    dirty: ids(s, plan::UnitPlan::runs_rows),
                    needs_code: ids(s, plan::UnitPlan::wants_session),
                };
                (s.slug.clone(), facts)
            })
            .collect(),
    }
}

pub(crate) fn facts_of(
    ctx: &RepoCtx,
    model: &spec::Repo,
    loader: &mut GitLoader,
    head: &Oid,
    seq: u64,
) -> Result<TreeFacts> {
    let recorded = ctx
        .recorded
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let graph = Graph::from_repo(model);
    let defaults = DefaultInputs::new(model);
    let mut regions = GlobalRegions::load(model, loader).map_err(|e| anyhow!(e.0))?;
    load_regions(
        &mut regions,
        loader,
        model.sdds.iter().filter_map(|s| {
            recorded
                .get(&s.slug)
                .map(|st| (s.file.oid.as_str(), traces(st)))
        }),
    )?;
    let mut sdds = BTreeMap::new();
    for sdd in model.sdds.iter().filter(|s| s.is_supported()) {
        let mut mainline = sdd.clone();
        mainline.state = recorded.get(&sdd.slug).cloned();
        let mut facts = SddFacts {
            key: hash::test_key(model, &graph, sdd, &defaults),
            ..SddFacts::default()
        };
        for u in &sdd.units {
            if plan::unit_plan(model, sdd, u, &regions).wants_session() {
                facts.needs_code.insert(u.id.clone());
            }
            if plan::unit_plan(model, &mainline, u, &regions).runs_rows() {
                facts.dirty.insert(u.id.clone());
            }
        }
        sdds.insert(sdd.slug.clone(), facts);
    }
    Ok(TreeFacts {
        head: head.clone(),
        seq,
        sdds,
    })
}

/// The previous run's work branch, left after a `Blocked.` or interrupted
/// run, or moved by `vitrify repair` and `vitrify land`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrevWork {
    pub head: Oid,
    /// The mainline commit it was built on.
    pub base: Oid,
    /// The work it holds: units whose trace in its `state.json` differs
    /// from the one at its base, and units whose owned files differ from
    /// their base's (a repair or a hand fix of a unit whose trace did not
    /// change), each with its trace on the branch.
    pub traces: BTreeMap<UnitRef, Trace>,
    /// Of those, units a person fixed by hand (`vitrify land`).
    pub hand_fixed: BTreeSet<UnitRef>,
}

/// The subject prefix of a hand fix's commit.
pub const HAND_FIX: &str = "vitrify: hand fix ";

/// The work branch an earlier run left, when there is one.
pub fn previous_work(repo: &Repo) -> Result<Option<PrevWork>> {
    let Some(head) = repo.rev_parse(&format!("{WORK_REF}^{{commit}}"))? else {
        return Ok(None);
    };
    let base = base_of(repo, &head)?;
    let (model, _) = specs::at_commit(repo, &head)?;
    let sdds: Vec<&Sdd> = model.sdds.iter().filter(|s| s.is_supported()).collect();
    let names: Vec<String> = sdds
        .iter()
        .map(|s| format!("{base}:{}", spec_path(&s.dir, "state.json")))
        .collect();
    let at_base = repo.blob_reader()?.read_many(&names)?;
    // code that changed with no change of trace: a repair, a hand fix
    let moved: Vec<String> = if base == head {
        Vec::new()
    } else {
        repo.changed_paths(&base, &head)?
    };
    let mut traces = BTreeMap::new();
    for (sdd, bytes) in sdds.into_iter().zip(at_base) {
        let before = bytes
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| State::parse(&t).ok())
            .unwrap_or_default();
        for (id, rec) in sdd.state.iter().flat_map(|s| s.units.iter()) {
            let Some(trace) = &rec.trace else { continue };
            let retraced = before.unit(id).and_then(|r| r.trace.as_ref()) != Some(trace);
            let recoded = sdd
                .unit(id)
                .is_some_and(|u| moved.iter().any(|p| owns(u, p)));
            if retraced || recoded {
                traces.insert(UnitRef::new(&sdd.slug, id), trace.clone());
            }
        }
    }
    let hand_fixed = hand_fixes(repo, &base, &head)?
        .into_iter()
        .filter(|u| traces.contains_key(u))
        .collect();
    Ok(Some(PrevWork {
        head,
        base,
        traces,
        hand_fixed,
    }))
}

/// The units the hand fixes between `base` and `head` name in their
/// subjects (`vitrify: hand fix calc:U-003, lib:U-001`).
fn hand_fixes(repo: &Repo, base: &str, head: &str) -> Result<BTreeSet<UnitRef>> {
    if base == head {
        return Ok(BTreeSet::new());
    }
    let range = format!("{base}..{head}");
    let out = repo.call(["log", "--format=%s", range.as_str()]).ok()?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| l.strip_prefix(HAND_FIX))
        .flat_map(|l| l.split(", "))
        .filter_map(|u| UnitRef::parse(u.trim()))
        .collect())
}

/// The units the previous work branch supplies at mainline commit `head`,
/// whose model is `specs`: those whose landed trace matches their spec at
/// `head`, and none of whose owned paths changed between the branch's base
/// and `head`.
pub fn supplied(
    specs: &spec::Repo,
    head: &Oid,
    prev: &PrevWork,
    repo: &Repo,
) -> Result<Vec<UnitRef>> {
    let moved: Vec<String> = if prev.base == *head {
        Vec::new()
    } else {
        repo.changed_paths(&prev.base, head)?
    };
    let mut regions = GlobalRegions::default();
    let mut loader = GitLoader(repo.blob_reader()?);
    load_regions(
        &mut regions,
        &mut loader,
        prev.traces.iter().filter_map(|(u, t)| {
            let sdd = specs.sdd(&u.sdd)?;
            Some((sdd.file.oid.as_str(), vec![t]))
        }),
    )?;
    let mut out = Vec::new();
    for (unit, trace) in &prev.traces {
        let Some(sdd) = specs.sdd(&unit.sdd).filter(|s| s.is_supported()) else {
            continue;
        };
        let Some(u) = sdd.unit(&unit.unit) else {
            continue;
        };
        let now = hash::trace(specs, sdd, u);
        if !hash::trace_changes(trace, &now, &sdd.global_region, &regions).is_empty() {
            continue;
        }
        if moved.iter().any(|p| owns(u, p)) {
            continue;
        }
        out.push(unit.clone());
    }
    Ok(out)
}

/// Starts the run's work branch at the run's base: that commit itself when
/// nothing is supplied, else one commit on it holding the supplied units'
/// owned files and traces from the previous work branch (`vitrify: carry
/// over calc:U-004, …`). The ref moves by compare-and-swap from `prev`'s
/// head, or is created. Returns the facts at the new head, `seq` 0: from
/// `base`, the plan at the run's base, when the caller has one and nothing
/// is supplied.
pub fn carry_over(
    ctx: &RepoCtx,
    prev: Option<&PrevWork>,
    units: &[UnitRef],
    base: Option<&plan::Plan>,
) -> Result<TreeFacts> {
    let head: Oid = ctx.run_base.to_string();
    let model = ctx.model();
    let mut g = ctx.guard();
    let new = match prev {
        Some(prev) if !units.is_empty() => {
            let entries = ctx.repo.ls_tree(&prev.head)?;
            let by_path: BTreeMap<&str, &TreeEntry> =
                entries.iter().map(|e| (e.path.as_str(), e)).collect();
            let old = specs::tree_of(entries.clone());
            let mut b = ctx.repo.commit_builder(Some(&head))?;
            let mut states: BTreeMap<&str, (String, State)> = BTreeMap::new();
            for unit in units {
                let (sdd, u) = find_unit(&model, unit)?;
                for e in hash::matched(&old, &u.owns) {
                    if let Some(entry) = by_path.get(e.path.as_str()) {
                        b.put_entry(entry);
                    }
                }
                for e in hash::matched(&model.tree, &u.owns) {
                    if old.get(&e.path).is_none() {
                        b.delete(&e.path);
                    }
                }
                let trace = prev.traces.get(unit).with_context(|| {
                    format!("{unit} landed no trace on the previous work branch")
                })?;
                let (_, state) = states.entry(sdd.slug.as_str()).or_insert_with(|| {
                    (
                        spec_path(&sdd.dir, "state.json"),
                        sdd.state.clone().unwrap_or_default(),
                    )
                });
                state.set_trace(&unit.unit, trace.clone());
            }
            for (path, state) in states.values() {
                b.put_bytes(path, TreeEntry::FILE, state.to_json().into_bytes());
            }
            let names: Vec<String> = units.iter().map(UnitRef::to_string).collect();
            b.commit(
                &[&head],
                &format!("vitrify: carry over {}", names.join(", ")),
                &[(BASE_TRAILER, &head)],
            )?
        }
        _ => head.clone(),
    };
    move_work(ctx.repo, &new, prev.map(|p| p.head.as_str()))?;
    g.work = new.clone();
    g.tip = head;
    drop(g);
    match base {
        Some(plan) if new == ctx.run_base => Ok(facts_of_plan(&new, plan)),
        _ => facts_after(ctx, &model, &new, 0),
    }
}

/// Moves the work branch to `new` from `old` by compare-and-swap, or
/// creates it when `old` is `None`.
pub(crate) fn move_work(repo: &Repo, new: &str, old: Option<&str>) -> Result<()> {
    let update = match old {
        Some(old) => repo.update_ref(WORK_REF, new, old)?,
        None => repo.create_ref(WORK_REF, new)?,
    };
    match update {
        RefUpdate::Updated => Ok(()),
        RefUpdate::Moved { current } => bail!(
            "{WORK_REF} moved outside this run (it is at {}) → stop the other run or command that moves it, then run again",
            current.as_deref().unwrap_or("nothing")
        ),
    }
}

/// The mainline commit a work-branch commit was built on: its
/// `Vitrify-Base:` trailer, or the commit itself.
pub fn base_of(repo: &Repo, commit: &str) -> Result<Oid> {
    let raw = repo.call(["cat-file", "commit", commit]).ok()?;
    Ok(base_in(&raw, commit))
}

/// The base a raw commit object names.
fn base_in(raw: &[u8], commit: &str) -> Oid {
    let text = String::from_utf8_lossy(raw);
    let message = text.split_once("\n\n").map_or("", |(_, m)| m);
    let prefix = format!("{BASE_TRAILER}: ");
    message
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(|b| b.trim().to_string())
        .unwrap_or_else(|| commit.to_string())
}

/// The base of work-branch commit `work` and the `state.json` at `path`
/// in it, read in one `cat-file --batch` call.
fn read_head(repo: &Repo, work: &str, path: &str) -> Result<(Oid, Option<State>)> {
    let request = format!("{work}\n{work}:{path}\n");
    let out = repo
        .call(["cat-file", "--batch"])
        .stdin(request.as_bytes())
        .ok()?;
    let mut objects = Vec::new();
    let mut rest = out.as_slice();
    while let Some(nl) = rest.iter().position(|&b| b == b'\n') {
        let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        let size = match header.split(' ').collect::<Vec<_>>().as_slice() {
            [_, _, size] => size.parse::<usize>().ok(),
            _ => None,
        };
        match size {
            Some(size) if size <= rest.len() => {
                objects.push(Some(rest[..size].to_vec()));
                rest = rest.get(size + 1..).unwrap_or_default();
            }
            _ => objects.push(None),
        }
    }
    let mut objects = objects.into_iter();
    let commit = objects
        .next()
        .flatten()
        .with_context(|| format!("{WORK_REF} names {work}, which is missing"))?;
    let state = match objects.next().flatten() {
        None => None,
        Some(bytes) => {
            let text = String::from_utf8(bytes).with_context(|| format!("{path} is not UTF-8"))?;
            Some(State::parse(&text).map_err(|e| {
                anyhow!("{path} at {work} does not parse: {e} → fix it and run `vitrify lint`")
            })?)
        }
    };
    Ok((base_in(&commit, work), state))
}

/// The unit `unit` names in `model`, with its SDD.
pub(crate) fn find_unit<'m>(model: &'m spec::Repo, unit: &UnitRef) -> Result<(&'m Sdd, &'m Unit)> {
    let sdd = model
        .sdd(&unit.sdd)
        .filter(|s| s.is_supported())
        .with_context(|| format!("no SDD `{}` at the work head", unit.sdd))?;
    let u = sdd
        .unit(&unit.unit)
        .with_context(|| format!("no unit {unit} at the work head"))?;
    Ok((sdd, u))
}

/// Whether `unit`'s `owns` globs match `path`.
pub(crate) fn owns(unit: &Unit, path: &str) -> bool {
    unit.owns.iter().any(|g| g.matches(path))
}

/// Whether `path` is a spec file of the SDD at `dir`: anything under its
/// directory, or, for an SDD at the repository root, its bundle files.
pub(crate) fn in_bundle(dir: &str, path: &str) -> bool {
    if dir.is_empty() {
        matches!(path, "sdd.md" | "decisions.md" | "state.json")
            || path.starts_with("units/")
            || path.starts_with("contracts/")
    } else {
        path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
    }
}

/// Whether a session of `unit` may land `path`: the unit owns it, and it is
/// no SDD's spec file or `state.json`, no pre-written test and no
/// `unmanaged` path.
pub(crate) fn landable(model: &spec::Repo, unit: &Unit, path: &str) -> bool {
    owns(unit, path)
        && !model.sdds.iter().any(|s| {
            in_bundle(&s.dir, path)
                || s.prewritten_tests.iter().any(|t| t == path)
                || s.unmanaged.iter().any(|g| g.matches(path))
        })
}

/// Why a session whose scope is `scope` may not land `path`; `None` when
/// a unit of the scope may.
pub fn why_dropped(model: &spec::Repo, scope: &[UnitRef], path: &str) -> Option<String> {
    for s in &model.sdds {
        if in_bundle(&s.dir, path) {
            return Some(format!(
                "a spec file of {}: it changes through `vitrify brief change`",
                s.slug
            ));
        }
        if s.prewritten_tests.iter().any(|t| t == path) {
            return Some(format!(
                "a pre-written test of {}: no session changes it; one that disagrees with the spec is a question",
                s.slug
            ));
        }
        if s.unmanaged.iter().any(|g| g.matches(path)) {
            return Some(format!("unmanaged in {}: no unit owns it", s.slug));
        }
    }
    let in_scope = scope
        .iter()
        .any(|r| find_unit(model, r).is_ok_and(|(_, u)| owns(u, path)));
    if in_scope {
        return None;
    }
    let owner = model.sdds.iter().find_map(|s| {
        s.units
            .iter()
            .find(|u| owns(u, path))
            .map(|u| format!("{}:{}", s.slug, u.id))
    });
    Some(match owner {
        Some(o) => format!("owned by {o}, outside what this session may change"),
        None => "owned by no unit".to_string(),
    })
}

/// `dir/name`, or `name` at the repository root.
pub(crate) fn spec_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// The `state.json` at `path` in `commit`; `None` when there is none. One
/// that does not parse is an error naming the file.
pub(crate) fn read_state(repo: &Repo, commit: &str, path: &str) -> Result<Option<State>> {
    let Some(bytes) = repo.blob_reader()?.read(&format!("{commit}:{path}"))? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).with_context(|| format!("{path} is not UTF-8"))?;
    State::parse(&text).map(Some).map_err(|e| {
        anyhow!("{path} at {commit} does not parse: {e} → fix it and run `vitrify lint`")
    })
}

/// The unit's trace with the blob ids the session read: the trace keys of
/// the current model, each looked up at `base`, so code generated from an
/// older spec records the older blobs and is generated again.
fn trace_at(repo: &Repo, model: &spec::Repo, sdd: &Sdd, unit: &Unit, base: &str) -> Result<Trace> {
    let now = hash::trace(model, sdd, unit);
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    for key in now.keys() {
        let path = match key.as_str() {
            SDD_KEY => sdd.file.path.clone(),
            UNIT_KEY => unit.file.path.clone(),
            _ => match unit
                .consumes
                .iter()
                .find(|r| r.key() == *key)
                .and_then(|r| model.contract(sdd, r))
            {
                Some(c) => c.file.path.clone(),
                None => key.clone(),
            },
        };
        paths.insert(path, key.clone());
    }
    let mut args = vec![
        "--literal-pathspecs",
        "ls-tree",
        "-z",
        "--full-tree",
        base,
        "--",
    ];
    args.extend(paths.keys().map(String::as_str));
    let out = repo.call(args).ok()?;
    let mut trace = Trace::new();
    for field in out.split(|&b| b == 0).filter(|f| !f.is_empty()) {
        let field = String::from_utf8_lossy(field);
        let Some((meta, path)) = field.split_once('\t') else {
            continue;
        };
        if let (Some(key), Some(oid)) = (paths.get(path), meta.split(' ').nth(2)) {
            trace.insert(key.clone(), oid.to_string());
        }
    }
    Ok(trace)
}

/// Every trace of a state.
fn traces(state: &State) -> Vec<&Trace> {
    state
        .units
        .values()
        .filter_map(|r| r.trace.as_ref())
        .collect()
}

/// Adds to `regions` the global regions of the recorded `sdd.md` blobs the
/// traces name, where they differ from the current `sdd.md` blob.
fn load_regions<'t>(
    regions: &mut GlobalRegions,
    loader: &mut GitLoader,
    sources: impl Iterator<Item = (&'t str, Vec<&'t Trace>)>,
) -> Result<()> {
    let mut oids = BTreeSet::new();
    for (current, traces) in sources {
        for t in traces {
            if let Some(oid) = t.get(SDD_KEY)
                && oid != current
                && regions.get(oid).is_none()
            {
                oids.insert(oid.clone());
            }
        }
    }
    let oids: Vec<String> = oids.into_iter().collect();
    if oids.is_empty() {
        return Ok(());
    }
    let blobs = loader.load(&oids).map_err(|e| anyhow!(e.0))?;
    for (oid, blob) in oids.into_iter().zip(blobs) {
        if let Some(text) = blob.and_then(|b| String::from_utf8(b).ok()) {
            regions.insert(oid, &text);
        }
    }
    Ok(())
}
