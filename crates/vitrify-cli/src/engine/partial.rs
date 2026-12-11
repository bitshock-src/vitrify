//! Kept work: no session's work is thrown away.
//!
//! A session that ends without landing (stopped for silence, `blocked`,
//! crashed, without a readable report, failed on a rate limit, or cut off
//! by an interrupt) keeps everything its worktree changed, untracked files
//! included, as one commit whose parent is the session's base. Its message
//! names the session and its cause, and its `Vitrify-Trace:` trailer the
//! trace the work was written from. The commit is kept as
//! `refs/vitrify/partial/<slug>/<U-###>`, or `refs/vitrify/partial/<slug>/repair`
//! for a repair of a whole SDD (a ref may not be both a name and a
//! directory, so the SDD's own kept work sits beside its units').
//!
//! The subject's next session, in this run or the next, starts from it: its
//! worktree is checked out at its own base, and each path the kept work
//! changed is laid over it as an uncommitted change, so landing sees every
//! change as the session's. A path another landing changed since the kept
//! work's base is left as the base has it, and the session is told. A
//! partial ref is replaced by its subject's next partial, and deleted when
//! its subject lands (an SDD repair's also when its SDD publishes).

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;
use vitrify_core::state::Trace;

use super::job::{Oid, UnitRef};
use crate::git::{Change, Repo};

/// Where every kept work lives.
pub const PREFIX: &str = "refs/vitrify/partial";
/// The trailer holding the trace kept work was written from.
const TRACE_TRAILER: &str = "Vitrify-Trace";
/// The trailer naming the session that wrote it.
const SESSION_TRAILER: &str = "Vitrify-Session";

/// The ref of a unit's kept work.
pub fn unit_ref(unit: &UnitRef) -> String {
    format!("{PREFIX}/{}/{}", unit.sdd, unit.unit)
}

/// The ref of an SDD repair's kept work.
pub fn sdd_ref(slug: &str) -> String {
    format!("{PREFIX}/{slug}/repair")
}

/// What a subject's kept work holds, laid over its next session's
/// worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub commit: Oid,
    /// The session that wrote it, `generate 2`.
    pub session: String,
    /// Why that session ended.
    pub cause: String,
    /// The paths laid over the worktree.
    pub files: Vec<String>,
    /// The paths it changed that another landing changed since, left as
    /// the base has them.
    pub skipped: Vec<String>,
    /// The trace it was written from, when it was a unit's.
    pub trace: Option<Trace>,
}

/// Keeps what the worktree `wt`, checked out at `base`, changed, as the
/// commit `name` points at; returns it. A worktree that changed nothing
/// keeps nothing, and its subject's earlier kept work goes: the session
/// started from it, so it undid it.
pub fn keep(
    repo: &Repo,
    wt: &Path,
    name: &str,
    base: &str,
    session: &str,
    cause: &str,
    trace: Option<&Trace>,
) -> Result<Option<Oid>> {
    let changes: Vec<Change> = repo.worktree(wt)?.changes()?;
    if changes.is_empty() {
        repo.delete_ref(name, None)?;
        return Ok(None);
    }
    let mut b = repo.commit_builder(Some(base))?;
    b.apply(&changes);
    let subject = name.strip_prefix(&format!("{PREFIX}/")).unwrap_or(name);
    let message = format!(
        "vitrify: kept work of {subject}\n\nThe {session} session ended without landing:\n\n{}\n",
        cause.trim_end()
    );
    let trace_text = trace.map(|t| {
        t.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    });
    let mut trailers = vec![
        (super::land::BASE_TRAILER, base),
        (SESSION_TRAILER, session),
    ];
    if let Some(t) = &trace_text {
        trailers.push((TRACE_TRAILER, t.as_str()));
    }
    let commit = b.commit(&[base], &message, &trailers)?;
    repo.set_ref(name, &commit)?;
    Ok(Some(commit))
}

/// Lays the kept work `name` points at, if any, over the worktree `wt`,
/// checked out at `base`.
pub fn lay_over(repo: &Repo, wt: &Path, name: &str, base: &str) -> Result<Option<Kept>> {
    let Some(commit) = repo.rev_parse(&format!("{name}^{{commit}}"))? else {
        return Ok(None);
    };
    let message = repo.commit_message(&commit)?;
    let parent = repo
        .rev_parse(&format!("{commit}^"))?
        .unwrap_or_else(|| base.to_string());
    let changed = repo.changed_paths(&parent, &commit)?;
    let moved: BTreeSet<String> = if parent == base {
        BTreeSet::new()
    } else {
        repo.changed_paths(&parent, base)?.into_iter().collect()
    };
    let present: BTreeSet<String> = repo
        .ls_tree(&commit)?
        .into_iter()
        .map(|e| e.path)
        .filter(|p| changed.contains(p))
        .collect();
    let (mut put, mut gone, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for path in changed {
        if moved.contains(&path) {
            skipped.push(path);
        } else if present.contains(&path) {
            put.push(path);
        } else {
            gone.push(path);
        }
    }
    repo.worktree(wt)?.overlay(&commit, base, &put, &gone)?;
    let mut files = put;
    files.extend(gone);
    files.sort();
    Ok(Some(Kept {
        commit,
        session: trailer(&message, SESSION_TRAILER).unwrap_or_default(),
        cause: cause_in(&message),
        files,
        skipped,
        trace: trailer(&message, TRACE_TRAILER).map(|t| {
            t.split(' ')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        }),
    }))
}

/// Deletes every kept work under `refs/vitrify/partial/<slug>/` that
/// `keep` does not hold.
pub fn drop_sdd(repo: &Repo, slug: &str, keep: impl Fn(&str) -> bool) -> Result<()> {
    for (name, _) in repo.refs_under(&format!("{PREFIX}/{slug}/"))? {
        let last = name.rsplit('/').next().unwrap_or("");
        if !keep(last) {
            repo.delete_ref(&name, None)?;
        }
    }
    Ok(())
}

/// The value of a trailer of a commit message.
fn trailer(message: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}: ");
    message
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(|v| v.trim().to_string())
}

/// The cause a kept-work message holds: the body between its first
/// paragraph's line and its trailers.
fn cause_in(message: &str) -> String {
    let body: Vec<&str> = message
        .lines()
        .skip_while(|l| !l.ends_with("ended without landing:"))
        .skip(1)
        .take_while(|l| !l.starts_with("Vitrify-"))
        .collect();
    body.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_name_the_subject_and_messages_read_back() {
        assert_eq!(
            unit_ref(&UnitRef::new("calc", "U-003")),
            "refs/vitrify/partial/calc/U-003"
        );
        assert_eq!(sdd_ref("calc"), "refs/vitrify/partial/calc/repair");
        let message = "vitrify: kept work of calc/U-003\n\nThe generate 2 session ended without landing:\n\nstopped: output silent for 300 s\nlast line\n\nVitrify-Base: abc\nVitrify-Session: generate 2\nVitrify-Trace: sdd.md=1 unit=2\n";
        assert_eq!(
            cause_in(message),
            "stopped: output silent for 300 s\nlast line"
        );
        assert_eq!(
            trailer(message, SESSION_TRAILER).as_deref(),
            Some("generate 2")
        );
        assert_eq!(
            trailer(message, TRACE_TRAILER).as_deref(),
            Some("sdd.md=1 unit=2")
        );
    }
}
