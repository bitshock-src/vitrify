//! `vitrify lint [--json]`: the authoring checks over every SDD in the
//! working tree, uncommitted edits and untracked files that are not ignored
//! included.
//!
//! Text: one line per finding, `<slug>: [L3] <subject>: <cause> → <fix>`,
//! notes tagged `[L5 note]` or `[note]`; with no error, the last line is
//! `lint clean: <n> SDDs`. JSON: one object, `clean`, `sdds`, `errors`,
//! `notes` and `findings`, in that order. Exit 0 with no error (notes alone
//! are clean), 2 with an error.

use vitrify_core::graph::Graph;
use vitrify_core::lint::{self, Finding};

use crate::cli::LintArgs;
use crate::cmd::brief::emit;
use crate::exit;
use crate::specs;

/// What `--json` prints.
#[derive(serde::Serialize)]
struct Report<'a> {
    /// No finding is an error.
    clean: bool,
    /// How many SDDs were read.
    sdds: usize,
    /// How many findings are errors.
    errors: usize,
    /// How many findings are notes.
    notes: usize,
    /// Every finding, sorted by slug, check and subject.
    findings: &'a [Finding],
}

pub fn run(args: &LintArgs) -> anyhow::Result<u8> {
    let budget = usize::try_from(crate::config::current()?.settings.lint.readset_budget_bytes)
        .unwrap_or(usize::MAX);
    let repo = crate::cmd::open_repo()?;
    let (model, _) = specs::working_tree(&repo)?;
    let graph = Graph::from_repo(&model);
    let findings = lint::lint(&model, &graph, budget);
    let errors = findings.iter().filter(|f| f.is_error()).count();
    let n = model.sdds.len();
    if args.json {
        let report = Report {
            clean: errors == 0,
            sdds: n,
            errors,
            notes: findings.len() - errors,
            findings: &findings,
        };
        emit(&format!("{}\n", serde_json::to_string_pretty(&report)?));
    } else {
        let mut text: String = findings.iter().map(|f| format!("{f}\n")).collect();
        if errors == 0 {
            let plural = if n == 1 { "" } else { "s" };
            text.push_str(&format!("lint clean: {n} SDD{plural}\n"));
        }
        emit(&text);
    }
    Ok(if errors == 0 {
        exit::OK
    } else {
        exit::FINDINGS
    })
}
