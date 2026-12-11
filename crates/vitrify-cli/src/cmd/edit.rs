//! `vitrify edit`: makes or resets the edit worktree, `<run.worktree_dir>/edit`,
//! at the work branch's head, and prints its path. An agent fixes code that
//! exists only on the work branch there, checks it with the SDD's own
//! commands, and lands it with `vitrify land`.
//!
//! It is refused while a run is in progress, when there is no work branch,
//! and when the edit worktree holds changes that did not land (`--discard`
//! drops them).

use std::path::PathBuf;

use crate::cli::EditArgs;
use crate::cmd::open_repo;
use crate::engine::land::WORK_REF;
use crate::engine::lock::RunLock;
use crate::engine::pool;
use crate::{config, exit, git};

/// `<run.worktree_dir>/edit`: where the session pool lives, beside it.
pub fn edit_dir(repo: &git::Repo) -> anyhow::Result<PathBuf> {
    let config = config::current()?;
    let primary = repo
        .primary_checkout()?
        .unwrap_or_else(|| repo.toplevel().to_path_buf());
    Ok(pool::worktree_dir(&config.settings.run.worktree_dir, &config.home, &primary).join("edit"))
}

/// The work branch's head; refused when there is none.
pub fn work_head(repo: &git::Repo) -> anyhow::Result<String> {
    repo.rev_parse(&format!("{WORK_REF}^{{commit}}"))?
        .ok_or_else(|| {
            exit::refuse(
                "there is no work branch (refs/vitrify/work): no run left code to fix",
                "vitrify run --handoff",
            )
        })
}

pub fn run(args: &EditArgs) -> anyhow::Result<u8> {
    let repo = open_repo()?;
    let _lock = RunLock::acquire(repo.toplevel())?;
    let head = work_head(&repo)?;
    let dir = edit_dir(&repo)?;
    if let Ok(wt) = repo.worktree(&dir) {
        let changes = wt.changes()?;
        if !changes.is_empty() && !args.discard {
            let paths: Vec<&str> = changes.iter().map(|c| c.path()).collect();
            return Err(exit::refuse(
                format!(
                    "the edit worktree {} holds changes that did not land: {}",
                    dir.display(),
                    paths.join(", ")
                ),
                "vitrify land lands them, or vitrify edit --discard drops them",
            ));
        }
    }
    repo.worktree_at(&dir, &head)?;
    println!("{}", dir.display());
    Ok(exit::OK)
}
