//! The handoff bundle: everything an agent or a person needs to act on an
//! SDD that ended blocked with a failing pass, in a plain run and in
//! `vitrify run --handoff` alike.
//!
//! Written as `.vitrify/runs/<job>/handoff/<slug>.json` (`format: 1`) and
//! its rendering, `<slug>.md`. It holds the cause, the pass and the failing
//! tree's commit on `refs/vitrify/work`; each failing step with its command,
//! exit status, duration, log, output tail and a command that reproduces it
//! in the SDD's test checkout (which stays at the failing commit until the
//! SDD's next pass); the leads; the units in scope with their owned and
//! reading-set paths; every session of those units in the run, with what it
//! reported, what it landed and the diff of its landing; the kept work
//! still standing; the SDD's notes; the questions raised; and what can be
//! done next.
//!
//! The scheduler assembles what it holds and hands it to its records, which
//! add what needs the repository (the diffs, the reproducing commands, the
//! notes, the kept work) and write both files.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::job::Attempt;

/// The bundle's format.
pub const FORMAT: u32 = 1;

/// A unit in a repair's scope, as the bundle lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeUnit {
    /// `calc:U-004`.
    pub unit: String,
    pub title: String,
    /// Its `owns` globs.
    pub owns: Vec<String>,
    /// Its reading set, by path.
    pub reading: Vec<String>,
}

/// One failing step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// `build`, `lint`, `test`, or `row-<k>`.
    pub name: String,
    pub command: String,
    /// -1 when a signal ended it.
    pub exit: i32,
    pub millis: u64,
    /// Its log, relative to the repository root.
    pub log: String,
    /// Its last 200 lines, at most 16 KiB.
    pub tail: String,
    /// `cd <test checkout> && <command>`.
    #[serde(default)]
    pub reproduce: String,
}

/// The units one failing step points to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lead {
    pub step: String,
    /// Empty when nothing placed it.
    pub units: Vec<String>,
}

/// The whole bundle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    pub format: u32,
    pub sdd: String,
    pub job: String,
    /// Why the SDD is blocked.
    pub cause: String,
    /// The failing pass's number in the run.
    pub pass: u32,
    /// The failing tree's commit on `refs/vitrify/work`.
    pub commit: String,
    /// The SDD's test checkout, at the failing commit until its next pass.
    #[serde(default)]
    pub checkout: String,
    /// Build failed: Lint ran, Test and the rows did not.
    #[serde(default)]
    pub build_failed: bool,
    pub steps: Vec<Step>,
    pub leads: Vec<Lead>,
    pub scope: Vec<ScopeUnit>,
    /// Every session of the units in scope in this run, and the SDD's
    /// repairs, oldest first.
    pub sessions: Vec<Attempt>,
    /// The kept work standing for the SDD's units and repairs, as refs.
    #[serde(default)]
    pub kept: Vec<String>,
    /// The notes log of the SDD and its upstream SDDs, newest last.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The questions sessions raised.
    #[serde(default)]
    pub questions: Vec<String>,
    /// What can be done next.
    pub next: Vec<String>,
}

/// `<run_dir>/handoff/<slug>.json` and `.md`.
pub fn paths(run_dir: &Path, slug: &str) -> (PathBuf, PathBuf) {
    let dir = run_dir.join("handoff");
    (
        dir.join(format!("{slug}.json")),
        dir.join(format!("{slug}.md")),
    )
}

/// What can be done next with an SDD handed off: the commands of the
/// agent's loop.
pub fn next_steps(slug: &str) -> Vec<String> {
    vec![
        format!(
            "the code is wrong and its fix meets the spec: fix it in the edit worktree (`vitrify edit`, the fix, the SDD's own commands there to check it, then `vitrify land -m \"<why>\"`), or delegate: `vitrify repair {slug}` for the whole failure, `vitrify repair {slug}:<U-###>` for one unit, each with `--hint \"<what you found>\"`"
        ),
        "the spec is wrong: change it through `vitrify brief change`".to_string(),
        "it needs a decision, a change to a pre-written test, or the machine: the human, with what was tried".to_string(),
        "then: `vitrify run --handoff`".to_string(),
    ]
}

impl Bundle {
    /// The bundle as Markdown, for agents and people.
    pub fn render(&self) -> String {
        let mut out = format!("# Handoff: {}\n\n", self.sdd);
        out.push_str(&format!("- Cause: {}\n", self.cause));
        out.push_str(&format!(
            "- Pass {} of run {}, at commit {} on refs/vitrify/work\n",
            self.pass, self.job, self.commit
        ));
        if !self.checkout.is_empty() {
            out.push_str(&format!(
                "- Test checkout: {} (at that commit until the SDD's next pass)\n",
                self.checkout
            ));
        }
        out.push_str("\n## Failing steps\n\n");
        if self.build_failed {
            out.push_str("Build failed, so Lint ran but Test and the rows did not.\n\n");
        }
        for s in &self.steps {
            out.push_str(&format!(
                "### {} (exit {}, {} ms)\n\n- Command: `{}`\n- Log: {}\n",
                s.name, s.exit, s.millis, s.command, s.log
            ));
            if !s.reproduce.is_empty() {
                out.push_str(&format!("- Reproduce: `{}`\n", s.reproduce));
            }
            out.push_str(&format!("\n```text\n{}\n```\n\n", s.tail.trim_end()));
        }
        out.push_str("## Leads\n\n");
        if self.leads.is_empty() {
            out.push_str("None.\n");
        }
        for l in &self.leads {
            let units = if l.units.is_empty() {
                "placed on no unit".to_string()
            } else {
                l.units.join(", ")
            };
            out.push_str(&format!("- {}: {units}\n", l.step));
        }
        out.push_str("\n## Units in scope\n\n");
        for u in &self.scope {
            out.push_str(&format!(
                "- {} — {}: owns {}; reads {}\n",
                u.unit,
                u.title,
                code_list(&u.owns),
                code_list(&u.reading)
            ));
        }
        out.push_str("\n## Sessions\n\n");
        if self.sessions.is_empty() {
            out.push_str("None in this run.\n");
        }
        for a in &self.sessions {
            out.push_str(&format!(
                "### {} {} {}: {}\n\n",
                a.subject, a.role, a.n, a.outcome
            ));
            if let Some(cause) = &a.cause {
                out.push_str(&format!("- Ended: {cause}\n"));
            }
            if !a.notes.is_empty() {
                out.push_str(&format!("- Notes: {}\n", a.notes));
            }
            for d in &a.decisions {
                out.push_str(&format!("- Decision: {d}\n"));
            }
            for p in &a.problems {
                out.push_str(&format!("- Problem: {p}\n"));
            }
            if !a.landed.is_empty() {
                out.push_str(&format!("- Landed: {}\n", code_list(&a.landed)));
            }
            if let Some(k) = &a.kept {
                out.push_str(&format!("- Kept its work in commit {k}\n"));
            }
            if !a.closing.is_empty() {
                out.push_str(&format!("\n{}\n", a.closing.trim()));
            }
            if !a.diff.is_empty() {
                out.push_str(&format!("\n```diff\n{}\n```\n", a.diff.trim_end()));
            }
            out.push('\n');
        }
        if !self.kept.is_empty() {
            out.push_str("## Kept work\n\n");
            for k in &self.kept {
                out.push_str(&format!("- `{k}`\n"));
            }
            out.push('\n');
        }
        if !self.notes.is_empty() {
            out.push_str("## Notes\n\n");
            for n in &self.notes {
                out.push_str(&format!("{n}\n"));
            }
            out.push('\n');
        }
        if !self.questions.is_empty() {
            out.push_str("## Questions raised\n\n");
            for q in &self.questions {
                out.push_str(&format!("- {q}\n"));
            }
            out.push('\n');
        }
        out.push_str("## Next\n\n");
        for n in &self.next {
            out.push_str(&format!("- {n}\n"));
        }
        out
    }

    /// Writes `<slug>.json` and `<slug>.md` under `<run_dir>/handoff`.
    pub fn write(&self, run_dir: &Path) -> anyhow::Result<()> {
        let (json, md) = paths(run_dir, &self.sdd);
        if let Some(dir) = json.parent() {
            fs_err::create_dir_all(dir)?;
        }
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        fs_err::write(&json, text)?;
        fs_err::write(&md, self.render())?;
        Ok(())
    }

    /// The bundle of a run directory, when one was written.
    pub fn read(run_dir: &Path, slug: &str) -> Option<Bundle> {
        let (json, _) = paths(run_dir, slug);
        let text = fs_err::read_to_string(json).ok()?;
        serde_json::from_str::<Bundle>(&text)
            .ok()
            .filter(|b| b.format == FORMAT)
    }
}

fn code_list(items: &[String]) -> String {
    if items.is_empty() {
        return "none".to_string();
    }
    items
        .iter()
        .map(|i| format!("`{i}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Bounds a landing's diff: at most `per` bytes, cut at file boundaries,
/// with a last line naming the commit that holds the rest.
pub fn bound_diff(diff: &str, per: usize, commit: &str) -> String {
    if diff.len() <= per {
        return diff.to_string();
    }
    let mut out = String::new();
    let mut files = 0;
    for chunk in split_files(diff) {
        if out.len() + chunk.len() > per {
            break;
        }
        out.push_str(chunk);
        files += 1;
    }
    let left = split_files(diff).count() - files;
    out.push_str(&format!(
        "… {left} more file(s): `git show {commit}` holds the rest\n"
    ));
    out
}

/// A diff's per-file chunks, each from its `diff --git` line.
fn split_files(diff: &str) -> impl Iterator<Item = &str> {
    let mut starts: Vec<usize> = diff.match_indices("diff --git ").map(|(i, _)| i).collect();
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([diff.len()]).collect();
    starts
        .into_iter()
        .zip(ends)
        .map(move |(a, b)| &diff[a..b])
        .filter(|c| !c.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_diff_is_cut_at_a_file_boundary() {
        let one = format!("diff --git a/x b/x\n+{}\n", "x".repeat(100));
        let diff = format!("{one}{}", one.replace("/x", "/y"));
        assert_eq!(bound_diff(&diff, 10_000, "abc"), diff);
        let cut = bound_diff(&diff, 150, "abc");
        assert!(cut.starts_with("diff --git a/x"), "{cut}");
        assert!(!cut.contains("a/y"), "{cut}");
        assert!(cut.ends_with("1 more file(s): `git show abc` holds the rest\n"));
    }

    #[test]
    fn a_bundle_reads_back_and_renders() {
        let tmp = tempfile::tempdir().unwrap();
        let b = Bundle {
            format: FORMAT,
            sdd: "calc".into(),
            job: "run-1".into(),
            cause: "handed off: row `pytest`".into(),
            pass: 1,
            commit: "abc".into(),
            steps: vec![Step {
                name: "row-1".into(),
                command: "pytest".into(),
                exit: 1,
                tail: "AssertionError".into(),
                reproduce: "cd /wt/test-calc && pytest".into(),
                ..Step::default()
            }],
            leads: vec![Lead {
                step: "row-1".into(),
                units: vec!["calc:U-003".into()],
            }],
            next: next_steps("calc"),
            ..Bundle::default()
        };
        b.write(tmp.path()).unwrap();
        assert_eq!(Bundle::read(tmp.path(), "calc"), Some(b.clone()));
        let md = b.render();
        assert!(md.contains("- row-1: calc:U-003"), "{md}");
        assert!(md.contains("`vitrify repair calc`"), "{md}");
    }
}
