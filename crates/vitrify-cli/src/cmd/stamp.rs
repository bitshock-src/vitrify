//! `vitrify stamp`: records units as generated from their current spec, for
//! code written by hand and for edits that change no behavior.
//!
//! Each named unit's trace is taken at the working tree and written into its
//! SDD's `state.json` in the working tree, created when absent; the unit's
//! recorded `blocked` question is cleared, since its code now stands for its
//! spec. Every unit is checked before anything is written: a unit that owns
//! no file yet refuses the whole stamp. Nothing is committed.

use std::collections::BTreeMap;

use vitrify_core::hash;
use vitrify_core::spec::{self, Sdd, Unit};

use crate::cli::StampArgs;
use crate::cmd::open_repo;
use crate::cmd::plan::require_readable;
use crate::exit;
use crate::specs;

pub fn run(args: &StampArgs) -> anyhow::Result<u8> {
    let repo = open_repo()?;
    let (model, _) = specs::working_tree(&repo)?;
    require_readable(&model)?;

    // the units, by SDD, in the order named
    let mut targets: BTreeMap<&str, Vec<&Unit>> = BTreeMap::new();
    if let Some(slug) = &args.sdd {
        let sdd = find_sdd(&model, slug)?;
        targets.insert(&sdd.slug, sdd.units.iter().collect());
    }
    for name in &args.units {
        let (slug, id) = name.split_once(':').ok_or_else(|| {
            exit::refuse(
                format!("`{name}` is not <slug>:U-###"),
                "name each unit as <slug>:U-###, or stamp a whole SDD with --sdd <slug>",
            )
        })?;
        let sdd = find_sdd(&model, slug)?;
        let unit = sdd.unit(id).ok_or_else(|| {
            exit::refuse(
                format!("SDD {slug} has no unit {id}"),
                "vitrify plan lists the SDDs; each unit's file is under its SDD's units/",
            )
        })?;
        let list = targets.entry(&sdd.slug).or_default();
        if !list.iter().any(|u| u.id == unit.id) {
            list.push(unit);
        }
    }

    let empty: Vec<String> = targets
        .iter()
        .flat_map(|(slug, units)| {
            units
                .iter()
                .filter(|u| hash::matched(&model.tree, &u.owns).is_empty())
                .map(move |u| format!("{slug}:{}", u.id))
        })
        .collect();
    if !empty.is_empty() {
        return Err(exit::fail(
            exit::FINDINGS,
            format!(
                "{} {} no file yet, so nothing was stamped",
                empty.join(", "),
                if empty.len() == 1 { "owns" } else { "own" }
            ),
            "write the code its owns name first, or leave it to vitrify run",
        ));
    }

    let mut written = Vec::new();
    for (slug, units) in &targets {
        let Some(sdd) = model.sdd(slug) else { continue };
        let mut state = sdd.state.clone().unwrap_or_default();
        for u in units {
            state.set_trace(&u.id, hash::trace(&model, sdd, u));
            state.set_blocked(&u.id, Vec::new());
        }
        let path = state_path(sdd);
        fs_err::write(repo.toplevel().join(&path), state.to_json())?;
        let ids: Vec<&str> = units.iter().map(|u| u.id.as_str()).collect();
        println!("stamped {slug} {} in {path}", ids.join(", "));
        written.push(path);
    }
    println!(
        "next: commit {} with the edits it records; vitrify plan shows what is left",
        written.join(" ")
    );
    Ok(exit::OK)
}

fn find_sdd<'a>(model: &'a spec::Repo, slug: &str) -> anyhow::Result<&'a Sdd> {
    model.sdd(slug).filter(|s| s.is_supported()).ok_or_else(|| {
        exit::refuse(
            format!("no SDD {slug} in the working tree"),
            "vitrify plan lists the SDDs",
        )
    })
}

fn state_path(sdd: &Sdd) -> String {
    if sdd.dir.is_empty() {
        "state.json".into()
    } else {
        format!("{}/state.json", sdd.dir)
    }
}
