//! `vitrify land`: lands the edit worktree's changes on the work branch,
//! all or nothing, as a hand fix.
//!
//! Every changed path must be owned by a unit of an Active SDD; a
//! pre-written test or a spec file goes through `vitrify brief change`, and
//! an input outside every scope root is committed on mainline. A path that
//! another landing changed on the work branch since `vitrify edit` is a
//! conflict. The landing records the current trace of each unit it touches,
//! since a hand fix meets the current spec, and commits `vitrify: hand fix
//! calc:U-003` with the `Vitrify-Base` trailer and `-m` as the body; then
//! the edit worktree is reset to the new head. The next run tests what
//! landed, and its publish names the hand fix.

use std::collections::{BTreeMap, BTreeSet};

use vitrify_core::hash;
use vitrify_core::spec::SddStatus;

use crate::cli::LandArgs;
use crate::cmd::edit::{edit_dir, work_head};
use crate::cmd::open_repo;
use crate::engine::job::UnitRef;
use crate::engine::land::{self, BASE_TRAILER, HAND_FIX, WORK_REF};
use crate::engine::lock::RunLock;
use crate::git::{RefUpdate, TreeEntry};
use crate::{exit, specs};

pub fn run(args: &LandArgs) -> anyhow::Result<u8> {
    let repo = open_repo()?;
    let _lock = RunLock::acquire(repo.toplevel())?;
    let work = work_head(&repo)?;
    let dir = edit_dir(&repo)?;
    let wt = repo.worktree(&dir).map_err(|_| {
        exit::refuse(
            format!("there is no edit worktree at {}", dir.display()),
            "vitrify edit makes it",
        )
    })?;
    let base = wt.head()?;
    let changes = wt.changes()?;
    if changes.is_empty() {
        println!("nothing to land: the edit worktree has no changes");
        return Ok(exit::OK);
    }
    let (model, _) = specs::at_commit(&repo, &work)?;
    // every path must be owned by a unit of an Active SDD
    let mut owners: BTreeMap<String, UnitRef> = BTreeMap::new();
    let mut refused: Vec<String> = Vec::new();
    for c in &changes {
        let path = c.path();
        let owner = model
            .sdds
            .iter()
            .filter(|s| s.is_supported() && s.status == Some(SddStatus::Active))
            .flat_map(|s| s.units.iter().map(move |u| (s, u)))
            .find(|(_, u)| land::landable(&model, u, path));
        match owner {
            Some((s, u)) => {
                owners.insert(path.to_string(), UnitRef::new(&s.slug, &u.id));
            }
            None => refused.push(format!("{path} ({})", belongs(&model, path))),
        }
    }
    if !refused.is_empty() {
        return Err(exit::refuse(
            format!(
                "the edit holds paths no unit may land: {}",
                refused.join("; ")
            ),
            "a pre-written test or a spec file changes through `vitrify brief change`; an input outside every scope root is committed on mainline; take them out of the edit, then vitrify land",
        ));
    }
    let moved: BTreeSet<String> = if base == work {
        BTreeSet::new()
    } else {
        repo.changed_paths(&base, &work)?.into_iter().collect()
    };
    let conflicts: Vec<&str> = owners
        .keys()
        .filter(|p| moved.contains(*p))
        .map(String::as_str)
        .collect();
    if !conflicts.is_empty() {
        return Err(exit::refuse(
            format!(
                "another landing changed {} on the work branch since vitrify edit",
                conflicts.join(", ")
            ),
            "keep the edit aside, run vitrify edit --discard to start from the new head, and make it again",
        ));
    }
    let mut units: Vec<UnitRef> = owners.values().cloned().collect();
    units.sort();
    units.dedup();
    let named: Vec<String> = units.iter().map(UnitRef::to_string).collect();
    if args.dry_run {
        for (path, u) in &owners {
            println!("would land: {path} ({u})");
        }
        println!("as: {HAND_FIX}{}", named.join(", "));
        return Ok(exit::OK);
    }

    let mut b = repo.commit_builder(Some(&work))?;
    b.apply(&changes);
    let mut by_sdd: BTreeMap<&str, Vec<&UnitRef>> = BTreeMap::new();
    for u in &units {
        by_sdd.entry(u.sdd.as_str()).or_default().push(u);
    }
    for (slug, us) in by_sdd {
        let sdd = model
            .sdd(slug)
            .ok_or_else(|| anyhow::anyhow!("no SDD {slug} at the work head"))?;
        let path = land::spec_path(&sdd.dir, "state.json");
        let mut state = land::read_state(&repo, &work, &path)?.unwrap_or_default();
        for u in us {
            let (sdd, unit) = land::find_unit(&model, u)?;
            state.set_trace(&u.unit, hash::trace(&model, sdd, unit));
            state.set_blocked(&u.unit, Vec::new());
        }
        b.put_bytes(&path, TreeEntry::FILE, state.to_json().into_bytes());
    }
    let mut message = format!("{HAND_FIX}{}", named.join(", "));
    if let Some(why) = args
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        message.push_str("\n\n");
        message.push_str(why);
    }
    let parent_base = land::base_of(&repo, &work)?;
    let head = b.commit(&[&work], &message, &[(BASE_TRAILER, &parent_base)])?;
    match repo.update_ref(WORK_REF, &head, &work)? {
        RefUpdate::Updated => {}
        RefUpdate::Moved { .. } => {
            return Err(exit::refuse(
                "the work branch moved while the hand fix was landing",
                "vitrify land again",
            ));
        }
    }
    for u in &units {
        let _ = repo.delete_ref(&crate::engine::partial::unit_ref(u), None);
    }
    repo.worktree_at(&dir, &head)?;
    for (path, u) in &owners {
        println!("landed: {path} ({u})");
    }
    println!(
        "{} on refs/vitrify/work · next: vitrify run --handoff tests it",
        head.get(..7).unwrap_or(&head)
    );
    Ok(exit::OK)
}

/// Where a path no unit may land belongs.
fn belongs(model: &vitrify_core::spec::Repo, path: &str) -> String {
    for s in &model.sdds {
        if land::in_bundle(&s.dir, path) {
            return format!("a spec file of {}", s.slug);
        }
        if s.prewritten_tests.iter().any(|t| t == path) {
            return format!("a pre-written test of {}", s.slug);
        }
        if s.unmanaged.iter().any(|g| g.matches(path)) {
            return format!("unmanaged in {}", s.slug);
        }
        if s.status != Some(SddStatus::Active) && s.units.iter().any(|u| land::owns(u, path)) {
            return format!("owned by a unit of {}, which is not Active", s.slug);
        }
    }
    if model
        .sdds
        .iter()
        .any(|s| s.scope_roots.iter().any(|r| r.matches(path)))
    {
        "under a scope root, owned by no unit".to_string()
    } else {
        "outside every scope root".to_string()
    }
}
