//! `vitrify brief [<task>] [--part <n>]`: prints the brief index, or one brief.
//!
//! Each brief prints in the frame `vitrify_core::content` gives it: its length
//! and its end line, in parts when it is longer than one part.

use std::io::Write;

use vitrify_core::content::{self, BriefFlags, ContentError, Settings};

use crate::cli::{BriefArgs, Variant};
use crate::exit;

/// The values the briefs and schemas name as `{{<setting key>}}`, from the
/// settings in force.
pub fn settings() -> anyhow::Result<Settings> {
    Ok(settings_of(&crate::config::current()?.settings))
}

/// The settings as the `{{<setting key>}}` values a brief is filled with.
pub fn settings_of(s: &crate::config::Settings) -> Settings {
    [
        ("mainline", s.mainline.clone()),
        ("run.workers", s.run.workers.to_string()),
        ("run.jobs", s.run.jobs.to_string()),
        ("run.repair_cycles", s.run.repair_cycles.to_string()),
        ("run.stall_seconds", s.run.stall_seconds.to_string()),
        ("run.check_seconds", s.run.check_seconds.to_string()),
        ("run.worktree_dir", s.run.worktree_dir.clone()),
        (
            "lint.readset_budget_bytes",
            s.lint.readset_budget_bytes.to_string(),
        ),
        ("harness.preferred", s.harness.preferred.clone()),
        ("authoring.approval", s.authoring.approval.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

/// Writes `text` to stdout; a closed pipe ends the output quietly.
pub fn emit(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

/// A refusal that names the command that gets the reader on.
pub fn refusal(err: ContentError) -> anyhow::Error {
    exit::refuse(&err, err.fix())
}

/// The briefs that have variants: the prompts sessions get.
const VARIANTS: [&str; 2] = ["generate", "repair"];

pub fn run(args: &BriefArgs) -> anyhow::Result<u8> {
    let part = args.part.map(|p| p as usize);
    if let Some(variant) = args.variant
        && !args.task.as_deref().is_some_and(|t| VARIANTS.contains(&t))
    {
        let name = match variant {
            Variant::Lean => "lean",
            Variant::Strict => "strict",
        };
        return Err(exit::refuse(
            format!(
                "--variant {name} names a variant of a session brief, and only generate and repair have variants"
            ),
            "vitrify brief generate --variant strict",
        ));
    }
    let flags = BriefFlags::printed(args.variant == Some(Variant::Strict));
    let text = match &args.task {
        None => content::render_index(part),
        Some(task) => content::render_brief(task, part, &settings()?, &flags),
    }
    .map_err(refusal)?;
    emit(&text);
    Ok(exit::OK)
}
