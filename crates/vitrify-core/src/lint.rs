//! The authoring checks, L1 to L8, and the note for `inputs` left out.
//!
//! [`lint`] reads a spec model and its graph and returns every finding,
//! sorted by slug, check and subject, so the same specs give the same list.
//! A finding is an error or a note; notes never make a spec unclean. Each
//! prints as `<slug>: [L3] <subject>: <cause> → <fix>`, a note as
//! `<slug>: [L5 note] …`, and the `inputs` note as `<slug>: [note] …`.
//!
//! | Check | Finds |
//! |---|---|
//! | L1 Format | a note for a `decisions.md` without a final newline; every problem the spec model recorded while reading the files: front matter that does not parse, a `schema_version` other than 4.0, a 4.0 unit with `## Implementation`, a missing key, a malformed or duplicate id or file name, a slug two SDDs share, a `state.json` that does not parse |
//! | L2 Scope | scope roots shared between SDDs; an SDD directory inside a scope root; `tests:` or `unmanaged:` outside the scope roots, or overlapping each other |
//! | L3 Ownership | two units' `owns` globs that can match one path; an `owns` glob outside the scope roots or overlapping `unmanaged`; a file under a scope root that is not owned, not a test and not `unmanaged` |
//! | L4 References | a `consumes` entry that does not resolve; a `Producer:` naming no unit; an Active SDD consuming a contract of, or depending on, a Draft SDD; an unknown `depends_on` slug; a cycle, in every SDD on it |
//! | L5 Reading set | a reading set over budget; a note when it is over 90% of it |
//! | L6 Coverage | a requirement no row covers; a unit without `## Requirements` or `## Verification`; a contract missing a region |
//! | L7 Questions | an `OPEN(Q-###)` naming no entry; a note for each unit an open question blocks |
//! | L8 TDD and commands | a `tdd:` naming no file; an Active SDD whose TDD is not Approved; a missing command key |
//! | note | `inputs` left out |
//!
//! An SDD at another schema version gets its L1 findings only: nothing
//! else of it is read. The run uses [`refuses_run`] and [`blocked_sdds`] to
//! act on the findings (a cycle refuses the run; any other error blocks its
//! SDD and every SDD downstream of it).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::glob::Glob;
use crate::graph::Graph;
use crate::hash;
use crate::spec::text::Value;
use crate::spec::{Commands, Diagnostic, Producer, Repo, Sdd, SddStatus, TddStatus, Unit};

/// Which check a finding comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub enum Check {
    /// Format.
    L1,
    /// Scope.
    L2,
    /// Ownership.
    L3,
    /// References.
    L4,
    /// Reading set.
    L5,
    /// Coverage.
    L6,
    /// Questions.
    L7,
    /// TDD and commands.
    L8,
    /// The note for `inputs` left out.
    #[serde(rename = "note")]
    Note,
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Check::Note => f.write_str("note"),
            other => write!(f, "{other:?}"),
        }
    }
}

/// Whether a finding makes the spec unclean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The spec is invalid until it is fixed.
    Error,
    /// Worth knowing; the spec is still clean.
    Note,
}

/// One finding. Fields are in output order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct Finding {
    /// The SDD it belongs to; the `sdd.md` path for an SDD whose slug is
    /// empty.
    pub slug: String,
    /// The check.
    pub check: Check,
    /// What it is about: a file, a unit's glob, a key.
    pub subject: String,
    /// What is wrong.
    pub cause: String,
    /// The command or edit that fixes it.
    pub fix: String,
    /// Error or note.
    pub severity: Severity,
}

impl Finding {
    /// Whether it is an error.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tag = match (self.check, self.severity) {
            (Check::Note, _) | (_, Severity::Error) => self.check.to_string(),
            (c, Severity::Note) => format!("{c} note"),
        };
        write!(
            f,
            "{}: [{tag}] {}: {} → {}",
            self.slug, self.subject, self.cause, self.fix
        )
    }
}

/// The subject prefix of a cycle finding; the rest is the cycle's path.
const CYCLE: &str = "cycle ";

/// Every finding over `repo`, with `graph` built from it and reading sets
/// measured against `budget` bytes. Sorted by slug, check and subject, then
/// cause; each finding once.
pub fn lint(repo: &Repo, graph: &Graph, budget: usize) -> Vec<Finding> {
    let mut out = Out::default();
    format(repo, &mut out);
    let supported: Vec<&Sdd> = repo.sdds.iter().filter(|s| s.is_supported()).collect();
    scope(repo, &supported, &mut out);
    ownership(repo, &supported, &mut out);
    references(repo, graph, &supported, &mut out);
    for s in &supported {
        reading_sets(repo, s, budget, &mut out);
        coverage(s, &mut out);
        questions(s, &mut out);
        tdd_and_commands(repo, s, &mut out);
        if s.inputs.is_none() {
            out.note(
                s,
                Check::Note,
                "inputs",
                "is left out: any change outside the scope roots re-tests this SDD",
                "list what the commands read outside the scope roots in `inputs:`, or write `inputs: []` for nothing",
            );
        }
    }
    let mut v = out.0;
    v.sort();
    v.dedup();
    v
}

/// The cycles that refuse a whole run, each as the path that closes it
/// (`a → b → a`), sorted, each once.
pub fn refuses_run(findings: &[Finding]) -> Vec<String> {
    let set: BTreeSet<&str> = findings
        .iter()
        .filter(|f| f.check == Check::L4 && f.is_error())
        .filter_map(|f| f.subject.strip_prefix(CYCLE))
        .collect();
    set.into_iter().map(str::to_string).collect()
}

/// The SDDs lint errors block, each with its reason: an SDD with an error
/// is blocked by its first error, and every SDD downstream of it by the
/// first upstream SDD, upstream first, that has one. Notes block nothing.
pub fn blocked_sdds(findings: &[Finding], graph: &Graph) -> BTreeMap<String, String> {
    let mut errors: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for f in findings.iter().filter(|f| f.is_error()) {
        errors.entry(f.slug.as_str()).or_default().push(f);
    }
    let mut out = BTreeMap::new();
    for (slug, fs) in &errors {
        let first = fs[0];
        let mut reason = format!("lint [{}] {}: {}", first.check, first.subject, first.cause);
        if fs.len() > 1 {
            reason.push_str(&format!(" (and {} more)", fs.len() - 1));
        }
        out.insert(slug.to_string(), reason);
    }
    let mut erring: Vec<&str> = errors.keys().copied().collect();
    erring.sort_by_key(|s| graph.rank(s).unwrap_or(usize::MAX));
    for slug in erring {
        for down in graph.downstream(slug) {
            out.entry(down.to_string())
                .or_insert_with(|| format!("depends on {slug}, which has lint errors"));
        }
    }
    out
}

#[derive(Default)]
struct Out(Vec<Finding>);

impl Out {
    fn push(
        &mut self,
        slug: &str,
        check: Check,
        sev: Severity,
        subject: &str,
        cause: &str,
        fix: &str,
    ) {
        self.0.push(Finding {
            slug: slug.to_string(),
            check,
            subject: subject.to_string(),
            cause: cause.to_string(),
            fix: fix.to_string(),
            severity: sev,
        });
    }

    fn error(&mut self, s: &Sdd, check: Check, subject: &str, cause: &str, fix: &str) {
        self.push(&name(s), check, Severity::Error, subject, cause, fix);
    }

    fn note(&mut self, s: &Sdd, check: Check, subject: &str, cause: &str, fix: &str) {
        self.push(&name(s), check, Severity::Note, subject, cause, fix);
    }
}

/// The name findings carry: the slug, or the `sdd.md` path when the slug is
/// empty.
fn name(s: &Sdd) -> String {
    if s.slug.is_empty() {
        s.file.path.clone()
    } else {
        s.slug.clone()
    }
}

// ---- L1 -------------------------------------------------------------------

fn format(repo: &Repo, out: &mut Out) {
    let l1 = |out: &mut Out, slug: &str, d: &Diagnostic| {
        let subject = match d.line {
            Some(l) => format!("{}:{l}", d.path),
            None => d.path.clone(),
        };
        out.push(
            slug,
            Check::L1,
            Severity::Error,
            &subject,
            &d.message,
            &fix_for(d),
        );
    };
    for s in &repo.sdds {
        for d in &s.diagnostics {
            l1(out, &name(s), d);
        }
    }
    // problems of no one SDD: a shared slug (on the second sdd.md), or a TDD
    // file (on every SDD naming it)
    for d in &repo.diagnostics {
        let owners: Vec<&Sdd> = repo
            .sdds
            .iter()
            .filter(|s| s.file.path == d.path || s.tdd_path.as_deref() == Some(&d.path))
            .collect();
        if owners.is_empty() {
            l1(out, &d.path, d);
        }
        for s in owners {
            l1(out, &name(s), d);
        }
    }
}

/// The edit that fixes a problem the spec model recorded.
fn fix_for(d: &Diagnostic) -> String {
    let m = d.message.as_str();
    let p = d.path.as_str();
    let has = |s: &str| m.contains(s);
    let section = if p.contains("/units/") || p.starts_with("units/") {
        "`vitrify schema sdd`, §4"
    } else if p.contains("/contracts/") || p.starts_with("contracts/") {
        "`vitrify schema sdd`, §5"
    } else if p.ends_with("decisions.md") {
        "`vitrify schema sdd`, §8"
    } else if p.ends_with("sdd.md") {
        "`vitrify schema sdd`, §2"
    } else {
        "`vitrify schema tdd`"
    };
    if m.starts_with("schema_version") {
        "rewrite the SDD in schema 4.0 and set `schema_version: 4.0` (`vitrify schema sdd`)".into()
    } else if has("splits Implementation") {
        "move each binding line (an exact surface or a prohibition, with its reason) to `## Constraints` and the rest to `## Approach` (`vitrify schema sdd`, §4)".into()
    } else if has("this vitrify reads format") {
        format!(
            "delete it (`git rm {p}`), after answering any open question a session raised, then run `vitrify stamp --sdd <slug>` if its code meets its spec (the 0.11.0 upgrade note)"
        )
    } else if m.starts_with("state.json") {
        format!("restore it from git (`git checkout -- {p}`): only vitrify writes `state.json`")
    } else if m.starts_with("slug") && has("is also the slug of") {
        "give one of the two SDDs another slug".into()
    } else if m.starts_with("slug") {
        "write the slug in lowercase letters, digits and hyphens".into()
    } else if let Some(k) = m
        .strip_prefix("missing key `")
        .and_then(|r| r.strip_suffix('`'))
    {
        format!("add `{k}:` to the front matter ({section})")
    } else if m.starts_with("unknown key") {
        format!("remove the key, or correct its spelling ({section})")
    } else if has("is named `") {
        let pattern = m.rsplit_once("is named ").map_or("", |(_, x)| x);
        format!("rename the file to {pattern}")
    } else if m.starts_with("unit `") && has("is not U-###") {
        "write `unit:` as the `U-###` of the file name".into()
    } else if has("does not match its file name") {
        "make the id in the file and the id in its name the same".into()
    } else if has("is also defined in") || has("defined twice") {
        "give one of them the next free id; ids are never reused".into()
    } else if has("is not Draft or Active") {
        "set `status: Draft` or `status: Active`".into()
    } else if has("is not Draft, In Review or Approved") {
        "set `status:` to Draft, In Review or Approved".into()
    } else if has("leaves the repository") {
        "point `tdd:` at the TDD's path from this file, inside the repository".into()
    } else if has("region `## ") {
        "give `sdd.md` one `## Overview`, `## Ground Rules` and `## Technology Decisions` region each, in that order"
            .into()
    } else if m.starts_with("`OPEN(`") {
        "write the marker as `OPEN(Q-###)`".into()
    } else if has("Verification") || m.starts_with("Covers") {
        "write each row as `| R1, R3 | `<command>` |`, Covers as R#, R#–R# or `all`".into()
    } else if m.starts_with("requirement") {
        "write each requirement as `- **U-###.R#** — …` with the unit's own id, each number once"
            .into()
    } else if m.starts_with("`consumes`") {
        "write each entry once, as `C-###` or `<slug>:C-###`".into()
    } else if has("Producer") {
        "write one line `- Producer: U-###`, or `- Producer: external — <what it transcribes>`"
            .into()
    } else if has("heading") {
        "start the file with `# C-### — <title>`".into()
    } else if has("no front matter") {
        format!("start the file with front matter between `---` lines ({section})")
    } else if has("not UTF-8") {
        "save the file as UTF-8".into()
    } else if has("no object") {
        format!("add the file again (`git add {p}`)")
    } else if has("regular file") {
        "replace it with a regular file".into()
    } else if has("command") {
        "write `commands:` as a map of bootstrap, build, lint and test, and optionally check, each a shell command or `none`"
            .into()
    } else if has("`scope_roots` is empty") {
        "list the files and directories this SDD governs in `scope_roots:`".into()
    } else if has("(<date>") || has("nor `resolved") {
        "write the entry as `- **Q-###** (<date>, open) — …` or `(<date>, resolved <date>)`".into()
    } else if has("`: glob `") {
        "write the glob relative to the repository root, without `.`, `..` or empty segments".into()
    } else {
        format!(
            "write the front matter as `key: value` lines, lists as `[a, b]` or `- item` lines ({section})"
        )
    }
}

// ---- L2 -------------------------------------------------------------------

fn scope(repo: &Repo, sdds: &[&Sdd], out: &mut Out) {
    for (i, a) in sdds.iter().enumerate() {
        for b in &sdds[i + 1..] {
            for ra in &a.scope_roots {
                for rb in b.scope_roots.iter().filter(|rb| ra.overlaps(rb)) {
                    for (x, rx, y, ry) in [(a, ra, b, rb), (b, rb, a, ra)] {
                        out.error(
                            x,
                            Check::L2,
                            &format!("scope_roots {rx}"),
                            &format!("overlaps `{ry}`, a scope root of {}", name(y)),
                            &format!(
                                "make the scope roots of {} and {} disjoint",
                                name(x),
                                name(y)
                            ),
                        );
                    }
                }
            }
        }
    }
    for s in sdds {
        for r in &s.scope_roots {
            for t in repo.sdds.iter().filter(|t| r.matches(&t.file.path)) {
                let dir = if t.dir.is_empty() {
                    "the repository root".to_string()
                } else {
                    format!("{}/", t.dir)
                };
                out.error(
                    s,
                    Check::L2,
                    &format!("scope_roots {r}"),
                    &format!("contains the SDD directory of {} ({dir})", name(t)),
                    "move the SDD directory out of every scope root, or narrow the root",
                );
            }
        }
        for (key, globs) in [("tests", &s.tests), ("unmanaged", &s.unmanaged)] {
            for g in globs.iter().filter(|g| !g.within(&s.scope_roots)) {
                out.error(
                    s,
                    Check::L2,
                    &format!("{key} {g}"),
                    "is outside the scope roots",
                    &format!("list only paths inside `scope_roots` in `{key}:`, or widen `scope_roots` to cover it"),
                );
            }
        }
        for u in &s.unmanaged {
            for t in s.tests.iter().filter(|t| t.overlaps(u)) {
                out.error(
                    s,
                    Check::L2,
                    &format!("unmanaged {u}"),
                    &format!("overlaps `{t}` of `tests:`"),
                    "a path is a test or unmanaged, never both: narrow one of the two",
                );
            }
        }
    }
}

// ---- L3 -------------------------------------------------------------------

fn ownership(repo: &Repo, sdds: &[&Sdd], out: &mut Out) {
    // every owns glob of every unit, sorted by literal prefix: two globs can
    // match one path only when one prefix is a directory prefix of the other,
    // so each glob is compared with the run of globs whose prefix starts
    // with its own
    let mut all: Vec<(&Sdd, &Unit, &Glob)> = sdds
        .iter()
        .flat_map(|s| {
            s.units
                .iter()
                .flat_map(move |u| u.owns.iter().map(move |g| (*s, u, g)))
        })
        .collect();
    all.sort_by(|a, b| a.2.literal_prefix().cmp(b.2.literal_prefix()));
    for (i, &(sa, ua, ga)) in all.iter().enumerate() {
        let prefix = ga.literal_prefix();
        for &(sb, ub, gb) in all[i + 1..]
            .iter()
            .take_while(|x| x.2.literal_prefix().starts_with(prefix))
        {
            if std::ptr::eq(ua, ub) || !ga.overlaps(gb) {
                continue;
            }
            for (s, u, g, os, ou, og) in [(sa, ua, ga, sb, ub, gb), (sb, ub, gb, sa, ua, ga)] {
                out.error(
                    s,
                    Check::L3,
                    &format!("{} owns {g}", u.id),
                    &format!(
                        "can match a path that {}:{} owns through `{og}`",
                        name(os),
                        ou.id
                    ),
                    "give every path one owner: narrow one of the two globs",
                );
            }
        }
    }
    for s in sdds {
        for u in &s.units {
            for g in &u.owns {
                let subject = format!("{} owns {g}", u.id);
                if !g.within(&s.scope_roots) {
                    out.error(
                        s,
                        Check::L3,
                        &subject,
                        "is outside the scope roots",
                        "own only paths inside `scope_roots`, or widen `scope_roots` to cover it",
                    );
                }
                for m in s.unmanaged.iter().filter(|m| g.overlaps(m)) {
                    out.error(
                        s,
                        Check::L3,
                        &subject,
                        &format!("overlaps `{m}` of `unmanaged:`"),
                        "a path is owned or unmanaged, never both: narrow one of the two",
                    );
                }
            }
        }
        let mut seen = BTreeSet::new();
        for r in &s.scope_roots {
            for e in r.select(&repo.tree) {
                let p = e.path.as_str();
                let accounted = in_sdd_dir(repo, p)
                    || s.units.iter().any(|u| u.owns.iter().any(|g| g.matches(p)))
                    || s.tests.iter().any(|g| g.matches(p))
                    || s.unmanaged.iter().any(|g| g.matches(p));
                if !accounted && seen.insert(p) {
                    out.error(
                        s,
                        Check::L3,
                        p,
                        "is under a scope root, but no unit owns it and it is neither a test nor unmanaged",
                        "add it to a unit's `owns`, to `tests:` or to `unmanaged:`, or delete it",
                    );
                }
            }
        }
    }
}

/// Whether `path` is inside an SDD directory (L2 reports those roots).
fn in_sdd_dir(repo: &Repo, path: &str) -> bool {
    repo.sdds.iter().any(|t| {
        t.dir.is_empty() && path == t.file.path
            || !t.dir.is_empty()
                && path
                    .strip_prefix(t.dir.as_str())
                    .is_some_and(|r| r.starts_with('/'))
    })
}

// ---- L4 -------------------------------------------------------------------

fn references(repo: &Repo, graph: &Graph, sdds: &[&Sdd], out: &mut Out) {
    let draft = |slug: &str| {
        repo.sdd(slug)
            .is_some_and(|d| d.status == Some(SddStatus::Draft))
    };
    for s in sdds {
        let active = s.status == Some(SddStatus::Active);
        for u in &s.units {
            for r in &u.consumes {
                let subject = format!("{} consumes {r}", u.id);
                let owner = r.sdd.as_deref().unwrap_or(&s.slug);
                if repo.sdd(owner).is_none() {
                    out.error(
                        s,
                        Check::L4,
                        &subject,
                        &format!("names no SDD `{owner}`"),
                        "correct the slug, or remove the entry",
                    );
                } else if repo.contract(s, r).is_none() {
                    out.error(
                        s,
                        Check::L4,
                        &subject,
                        &format!("{owner} has no contract {}", r.id),
                        &format!("correct the entry, or write the contract (`vitrify new contract <name> --sdd {owner}`)"),
                    );
                } else if active && owner != s.slug && draft(owner) {
                    out.error(
                        s,
                        Check::L4,
                        &subject,
                        &format!(
                            "{owner} is Draft, and an Active SDD consumes no Draft SDD's contract"
                        ),
                        &format!("set {owner} to `status: Active`, or this SDD to `status: Draft`"),
                    );
                }
            }
        }
        for c in &s.contracts {
            if let Some(Producer::Unit(id)) = &c.producer
                && s.unit(id).is_none()
            {
                out.error(
                    s,
                    Check::L4,
                    &format!("{} Producer {id}", c.id),
                    &format!("names no unit of {}", name(s)),
                    "name the unit of this SDD that implements the surface, or write `external — <what it transcribes>`",
                );
            }
        }
        if active {
            for dep in s.depends_on.iter().filter(|d| draft(d)) {
                out.error(
                    s,
                    Check::L4,
                    &format!("depends_on {dep}"),
                    &format!("{dep} is Draft, and an Active SDD depends on no Draft SDD"),
                    &format!("set {dep} to `status: Active`, or this SDD to `status: Draft`"),
                );
            }
        }
    }
    for u in graph.unknown() {
        if let Some(s) = repo.sdd(&u.sdd) {
            out.error(
                s,
                Check::L4,
                &format!("depends_on {}", u.slug),
                "names no SDD",
                "correct the slug, or remove it from `depends_on`",
            );
        }
    }
    for c in graph.cycles() {
        let (cause, fix) = if c.path.len() <= 2 {
            (
                "an SDD may not depend on itself".to_string(),
                format!("remove {} from its own `depends_on`", c.path[0]),
            )
        } else {
            (
                "SDDs may not depend on each other in a cycle".to_string(),
                "break the cycle: move the shared code into an SDD they all depend on, or read the other side through a contract only"
                    .to_string(),
            )
        };
        for m in &c.members {
            if let Some(s) = repo.sdd(m) {
                out.error(s, Check::L4, &format!("{CYCLE}{c}"), &cause, &fix);
            }
        }
    }
}

// ---- L5 to L8 -------------------------------------------------------------

fn reading_sets(repo: &Repo, s: &Sdd, budget: usize, out: &mut Out) {
    for u in &s.units {
        let rs = hash::reading_set(repo, s, u, budget);
        let subject = format!("{} reading set", u.id);
        if rs.over_budget() {
            out.error(
                s,
                Check::L5,
                &subject,
                &format!(
                    "is {} bytes, over the budget of {budget} by {}",
                    rs.bytes,
                    rs.bytes - budget
                ),
                "cut the unit's text or what it consumes, or split the unit (`lint.readset_budget_bytes` sets the budget)",
            );
        } else if rs.bytes * 10 > budget * 9 {
            out.note(
                s,
                Check::L5,
                &subject,
                &format!(
                    "is {} of {budget} bytes ({}%): {} bytes of headroom",
                    rs.bytes,
                    rs.bytes * 100 / budget.max(1),
                    rs.headroom()
                ),
                "keep the unit and its contracts within the budget, or split the unit before it outgrows it",
            );
        }
    }
}

fn coverage(s: &Sdd, out: &mut Out) {
    for u in &s.units {
        for h in ["Requirements", "Verification"] {
            if !u.has_section(h) {
                out.error(
                    s,
                    Check::L6,
                    &u.id,
                    &format!("has no `## {h}` region"),
                    "give the unit `## Requirements` and `## Verification`, with `## Constraints` and `## Approach` where it needs them (`vitrify schema sdd`, §4)",
                );
            }
        }
        for r in u.uncovered() {
            out.error(
                s,
                Check::L6,
                &r.id,
                "is covered by no Verification row",
                &format!(
                    "add R{} to a row's Covers, or add a row that covers it",
                    r.number
                ),
            );
        }
    }
    for c in &s.contracts {
        for h in ["Surface", "Semantics"] {
            if !c.has_section(h) {
                out.error(
                    s,
                    Check::L6,
                    &c.id,
                    &format!("has no `## {h}` region"),
                    "give the contract `## Surface` and `## Semantics` (`vitrify schema sdd`, §5)",
                );
            }
        }
    }
}

fn questions(s: &Sdd, out: &mut Out) {
    let decisions = match &s.decisions {
        Some(d) => d.file.path.clone(),
        None => crate::spec::join(&s.dir, "decisions.md"),
    };
    let entry = |q: &str| s.decisions.as_ref().and_then(|d| d.get(q));
    let dangling = |out: &mut Out, who: &str, q: &str| {
        out.error(
            s,
            Check::L7,
            &format!("{who} OPEN({q})"),
            &format!("names no entry of {decisions}"),
            &format!("add `- **{q}** (<date>, open) — <question>. Blocks {who}.` to {decisions}, or correct the id"),
        );
    };
    for u in &s.units {
        let mut blocked = BTreeSet::new();
        for m in &u.open {
            match entry(&m.question) {
                None => dangling(out, &u.id, &m.question),
                Some(e) if e.open => {
                    blocked.insert(m.question.as_str());
                }
                Some(_) => {}
            }
        }
        for q in &blocked {
            out.note(
                s,
                Check::L7,
                &u.id,
                &format!("is not built while {q} is open"),
                &format!("answer {q} in the text it decides, remove its `OPEN({q})` markers, and mark it `(<date>, resolved <date>)` in {decisions}"),
            );
        }
        let raised = s
            .state
            .as_ref()
            .and_then(|st| st.units.get(&u.id))
            .map(|r| r.blocked.as_slice())
            .unwrap_or_default();
        for q in raised
            .iter()
            .filter(|q| s.is_open(q) && !blocked.contains(q.as_str()))
        {
            out.note(
                s,
                Check::L7,
                &u.id,
                &format!("is not built while {q}, which a session raised, is open and its spec is unchanged"),
                &format!("answer {q} in the unit's spec, and mark it `(<date>, resolved <date>)` in {decisions}"),
            );
        }
    }
    if let Some(d) = &s.decisions {
        for m in d
            .open_markers
            .iter()
            .filter(|m| d.get(&m.question).is_none())
        {
            dangling(out, "decisions.md", &m.question);
        }
        if !d.final_newline {
            out.note(
                s,
                Check::L1,
                &d.file.path,
                "has no final newline, so the run's first appended question would add one to your last line",
                "end the file with a newline, in your own commit",
            );
        }
    }
}

fn tdd_and_commands(repo: &Repo, s: &Sdd, out: &mut Out) {
    if let (Some(written), Some(path)) = (&s.tdd, &s.tdd_path) {
        let subject = format!("tdd {written}");
        match repo.tdd(s) {
            // a tracked file that could not be read is an L1 finding already
            None if repo.tree.get(path).is_none() => out.error(
                s,
                Check::L8,
                &subject,
                &format!("names no file ({path})"),
                &format!("point `tdd:` at the TDD's path from {}, or write the TDD (`vitrify new tdd <slug>`)", s.file.path),
            ),
            Some(t) if s.status == Some(SddStatus::Active) && t.status != Some(TddStatus::Approved) => {
                let status = match t.status {
                    Some(TddStatus::Draft) => "Draft",
                    Some(TddStatus::InReview) => "In Review",
                    _ => "of no valid status",
                };
                out.error(
                    s,
                    Check::L8,
                    &subject,
                    &format!("the TDD is {status}, and an Active SDD needs an Approved TDD"),
                    &format!("set `status: Approved` in {path} once it is approved, or this SDD to `status: Draft`"),
                );
            }
            _ => {}
        }
    }
    // a missing or malformed `commands:` is an L1 finding already
    if let Some(Value::Map(m)) = s.front_matter.get("commands").map(|f| &f.value) {
        for step in Commands::STEPS {
            if !m.iter().any(|(k, _)| k == step) {
                out.error(
                    s,
                    Check::L8,
                    &format!("commands.{step}"),
                    "is missing",
                    &format!("add `{step}: <command>` under `commands:`, or `{step}: none`"),
                );
            }
        }
    }
}
