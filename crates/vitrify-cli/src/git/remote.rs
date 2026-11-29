//! The `origin` remote: pushing a publish commit, never forced, and
//! fetching mainline.

use std::sync::Mutex;

use super::{GitError, Oid, Repo, Result, check_rev};

/// One fetch at a time within this process: two fetches of one branch that
/// overlap race for its remote-tracking ref, and the loser fails.
static FETCH_TURN: Mutex<()> = Mutex::new(());

/// What became of a push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// The remote branch now points at the commit.
    Pushed,
    /// The remote refused it as not a fast-forward: its branch moved.
    /// `detail` is git's line for the ref.
    Rejected { detail: String },
}

impl Repo {
    /// Pushes `commit` to `refs/heads/<branch>` on `origin`, never forced
    /// (`push --porcelain origin <commit>:refs/heads/<branch>`). A
    /// non-fast-forward refusal is [`PushOutcome::Rejected`]; a refusal by
    /// the remote's own rules (a hook, branch protection) and every other
    /// failure is an error.
    pub fn push(&self, commit: &str, branch: &str) -> Result<PushOutcome> {
        check_rev(commit)?;
        check_rev(branch)?;
        let refspec = format!("{commit}:refs/heads/{branch}");
        let ran = self
            .call(["push", "--porcelain", "origin", &refspec])
            .run()?;
        let stdout = String::from_utf8_lossy(&ran.stdout);
        let refused = stdout.lines().find(|l| l.starts_with('!'));
        if let Some(line) = refused {
            let detail = line.split('\t').skip(2).collect::<Vec<_>>().join(" ");
            if line.contains("[remote rejected]") {
                let mut err = ran.error();
                err.detail = format!("origin refused the push: {detail}");
                err.fix = Some(format!(
                    "check the hooks and branch protection of {branch} on origin"
                ));
                return Err(err);
            }
            if line.contains("[rejected]") {
                return Ok(PushOutcome::Rejected { detail });
            }
        }
        if ran.success() {
            Ok(PushOutcome::Pushed)
        } else {
            Err(ran.error())
        }
    }

    /// Fetches `refs/heads/<branch>` from `origin` into
    /// `refs/remotes/origin/<branch>` and returns its tip; `None` when
    /// origin has no such branch.
    pub fn fetch(&self, branch: &str) -> Result<Option<Oid>> {
        check_rev(branch)?;
        let tracking = format!("refs/remotes/origin/{branch}");
        let refspec = format!("+refs/heads/{branch}:{tracking}");
        let ran = {
            let _turn = FETCH_TURN.lock().unwrap_or_else(|e| e.into_inner());
            self.call(["fetch", "--no-tags", "--quiet", "origin", &refspec])
                .run()?
        };
        if !ran.success() {
            if ran.stderr.contains("couldn't find remote ref") {
                return Ok(None);
            }
            return Err(ran.error());
        }
        match self.rev_parse(&tracking)? {
            Some(tip) => Ok(Some(tip)),
            None => Err(GitError::new(
                "fetch",
                format!("{tracking} is missing after the fetch"),
                None,
            )),
        }
    }
}
