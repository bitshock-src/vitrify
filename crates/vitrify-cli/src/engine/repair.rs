//! Repair helpers: a failing pass's steps placed on units, by the rows that
//! failed and the paths their output names (`vitrify_core::attribute`).

use std::collections::BTreeSet;
use std::path::Path;

use vitrify_core::attribute::{self as core, Failed, UnitKey};
use vitrify_core::spec;

use super::job::{Attribution, Placement, StepKind, TestResult, UnitRef};

/// Places the failing steps of `result`, a pass of SDD `sdd` run in the
/// test checkout `checkout`, on units of `specs`; `changed` holds the units
/// whose code changed in this run. The run's wiring calls it with the
/// specs at the work head and the SDD's test checkout.
pub fn attribute_in(
    specs: &spec::Repo,
    checkout: &Path,
    sdd: &str,
    result: &TestResult,
    changed: &BTreeSet<UnitRef>,
) -> Attribution {
    let failed: Vec<Failed<'_>> = result
        .steps
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.passed)
        .map(|(i, s)| Failed {
            step: i,
            row_units: (s.kind == StepKind::Row).then_some(s.row_units.as_slice()),
            output: &s.tail,
        })
        .collect();
    // output names files under the checkout as given and as resolved
    // (macOS reports /var/… as /private/var/…)
    let given = checkout.to_string_lossy().to_string();
    let resolved = std::fs::canonicalize(checkout)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| given.clone());
    let changed: BTreeSet<UnitKey> = changed
        .iter()
        .map(|u| (u.sdd.clone(), u.unit.clone()))
        .collect();
    let placed = core::attribute(specs, sdd, &failed, &[&given, &resolved], &changed);
    Attribution {
        placed: placed
            .placed
            .into_iter()
            .map(|p| Placement {
                step: p.step,
                units: p
                    .units
                    .into_iter()
                    .map(|(s, u)| UnitRef::new(s, u))
                    .collect(),
                across: p.across,
            })
            .collect(),
        unplaced: placed.unplaced,
    }
}

/// Places the failing steps of `result` on units of the run's spec model,
/// reading absolute paths in its output against the SDD's test checkout.
pub fn attribute(
    ctx: &super::exec::RunCtx,
    sdd: &str,
    result: &TestResult,
    changed: &BTreeSet<UnitRef>,
) -> Attribution {
    attribute_in(&ctx.specs(), &ctx.tests.path(sdd), sdd, result, changed)
}
