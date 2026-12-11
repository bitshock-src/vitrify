//! Unit files: `units/U-###-<name>.md`.
//!
//! A schema 4.0 unit's body has the regions `## Requirements` (binding),
//! `## Constraints` (optional, binding: exact surfaces no contract carries
//! and prohibitions, each with its reason), `## Approach` (optional,
//! advice) and `## Verification` (binding), in that order. The 3.0
//! `## Implementation` region is refused, naming the split.

use std::collections::BTreeSet;
use std::fmt;

use super::text::{
    FrontMatter, Section, parse_front_matter, sections, split_front_matter, split_lines,
};
use super::{Diagnostic, FileRef, globs, is_id};
use crate::glob::Glob;

/// A `consumes` entry: `C-###` of the unit's own SDD, or `<slug>:C-###` of
/// another.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContractRef {
    /// The other SDD's slug; `None` for the unit's own SDD.
    pub sdd: Option<String>,
    /// `C-###`.
    pub id: String,
}

impl ContractRef {
    /// Parses `C-###` or `<slug>:C-###`.
    pub fn parse(s: &str) -> Option<ContractRef> {
        let (sdd, id) = match s.split_once(':') {
            Some((slug, id)) if !slug.is_empty() => (Some(slug.to_string()), id),
            Some(_) => return None,
            None => (None, s),
        };
        is_id(id, "C").then(|| ContractRef {
            sdd,
            id: id.to_string(),
        })
    }

    /// The entry as written, which is also its trace key.
    pub fn key(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for ContractRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.sdd {
            Some(s) => write!(f, "{s}:{}", self.id),
            None => f.write_str(&self.id),
        }
    }
}

impl serde::Serialize for ContractRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// A requirement, `U-###.R#`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Requirement {
    /// `U-###.R#` as written.
    pub id: String,
    /// The number after `.R`.
    pub number: u32,
    /// The 1-based line.
    pub line: usize,
}

/// The Covers cell of a Verification row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Covers {
    /// `all`.
    All,
    /// The requirement numbers listed, ranges expanded, sorted, each once.
    Some(Vec<u32>),
}

/// A Verification row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Row {
    /// What it covers.
    pub covers: Covers,
    /// The command, without its backticks.
    pub command: String,
    /// The 1-based line.
    pub line: usize,
}

/// An `OPEN(Q-###)` marker.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Marker {
    /// `Q-###`.
    pub question: String,
    /// The 1-based line.
    pub line: usize,
}

/// A unit.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Unit {
    /// `unit`: `U-###`; the file name's id when the key is missing.
    pub id: String,
    /// The unit file.
    pub file: FileRef,
    /// `title`.
    pub title: Option<String>,
    /// `owns`.
    pub owns: Vec<Glob>,
    /// `consumes`, in file order.
    pub consumes: Vec<ContractRef>,
    /// The Requirements, in file order.
    pub requirements: Vec<Requirement>,
    /// The Verification rows, in file order.
    pub rows: Vec<Row>,
    /// Every `OPEN(Q-###)` in the file.
    pub open: Vec<Marker>,
    /// The body's `##` regions.
    pub sections: Vec<Section>,
    /// The front matter as parsed, with each key's line.
    #[serde(skip)]
    pub front_matter: FrontMatter,
    /// The whole file, as the reading set carries it.
    #[serde(skip)]
    pub text: String,
}

impl Unit {
    /// Whether the body has the `##` region `heading`.
    pub fn has_section(&self, heading: &str) -> bool {
        self.sections.iter().any(|s| s.heading == heading)
    }

    /// The requirements no Verification row covers.
    pub fn uncovered(&self) -> Vec<&Requirement> {
        if self.rows.iter().any(|r| r.covers == Covers::All) {
            return Vec::new();
        }
        let covered: BTreeSet<u32> = self
            .rows
            .iter()
            .flat_map(|r| match &r.covers {
                Covers::Some(n) => n.clone(),
                Covers::All => Vec::new(),
            })
            .collect();
        self.requirements
            .iter()
            .filter(|r| !covered.contains(&r.number))
            .collect()
    }
}

const KEYS: [&str; 4] = ["unit", "title", "owns", "consumes"];

/// `<P>-###-<name>.md` → `<P>-###`, the name made of `[A-Za-z0-9_-]`.
pub(crate) fn file_id<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    let stem = name.strip_suffix(".md")?;
    let digits = stem.get(prefix.len() + 1..)?;
    let end = prefix.len() + 1 + digits.bytes().take_while(u8::is_ascii_digit).count();
    let label = stem[end..].strip_prefix('-')?;
    let ok = !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (ok && is_id(&stem[..end], prefix)).then(|| &stem[..end])
}

/// Parses `R1`, `R1, R3`, `R1–R4` (en dash or hyphen) or `all`.
pub(crate) fn parse_covers(cell: &str) -> Result<Covers, String> {
    let cell = cell.trim();
    if cell.eq_ignore_ascii_case("all") {
        return Ok(Covers::All);
    }
    let num = |s: &str| -> Option<u32> {
        let s = s.trim();
        s.strip_prefix('R')
            .unwrap_or(s)
            .parse()
            .ok()
            .filter(|n| *n > 0)
    };
    let mut out = BTreeSet::new();
    for part in cell.split(',') {
        let part = part.trim();
        let range = part.split_once('–').or_else(|| part.split_once('-'));
        match range {
            Some((a, b)) if part.starts_with('R') => match (num(a), num(b)) {
                (Some(a), Some(b)) if a <= b => out.extend(a..=b),
                _ => return Err(format!("`{part}` is not a range like R1–R4")),
            },
            _ if part.starts_with('R') && num(part).is_some() => {
                out.extend(num(part));
            }
            _ => return Err(format!("`{part}` is not R#, a range R#–R# or `all`")),
        }
    }
    Ok(Covers::Some(out.into_iter().collect()))
}

/// Splits a table row into its Covers cell and the rest of the line.
fn split_row(line: &str) -> Option<(&str, &str)> {
    let t = line.trim().strip_prefix('|')?;
    let bytes = t.as_bytes();
    let bar = (0..bytes.len()).find(|&i| bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\'))?;
    let rest = t[bar + 1..].trim();
    let rest = rest.strip_suffix('|').unwrap_or(rest).trim();
    Some((t[..bar].trim(), rest))
}

/// Parses the Verification table rows of a region.
fn rows(sec: &Section, path: &str, out: &mut Vec<Diagnostic>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, line) in split_lines(&sec.text).into_iter().enumerate() {
        let at = sec.line + i;
        let Some((covers, rest)) = split_row(line) else {
            continue;
        };
        let is_rule =
            |s: &str| !s.is_empty() && s.chars().all(|c| matches!(c, '-' | ':' | ' ' | '|'));
        if covers.eq_ignore_ascii_case("covers") || (is_rule(covers) && is_rule(rest)) {
            continue;
        }
        let command = match (rest.find('`'), rest.rfind('`')) {
            (Some(a), Some(b)) if b > a => {
                if !rest[b + 1..].trim().is_empty() {
                    out.push(Diagnostic::new(
                        path,
                        Some(at),
                        "a Verification row has more than the Covers and Command columns",
                    ));
                }
                rest[a + 1..b].trim().to_string()
            }
            _ => {
                out.push(Diagnostic::new(
                    path,
                    Some(at),
                    "a Verification command must be in backticks",
                ));
                rest.to_string()
            }
        };
        let command = command.replace("\\|", "|");
        if command.is_empty() {
            out.push(Diagnostic::new(
                path,
                Some(at),
                "a Verification row has no command",
            ));
            continue;
        }
        let covers = match parse_covers(covers) {
            Ok(c) => c,
            Err(e) => {
                out.push(Diagnostic::new(path, Some(at), format!("Covers {e}")));
                Covers::Some(Vec::new())
            }
        };
        rows.push(Row {
            covers,
            command,
            line: at,
        });
    }
    rows
}

/// The `OPEN(Q-###)` markers of a text.
pub(crate) fn markers(text: &str, path: &str, out: &mut Vec<Diagnostic>) -> Vec<Marker> {
    let mut found = Vec::new();
    for (i, line) in split_lines(text).into_iter().enumerate() {
        let mut rest = line;
        while let Some(p) = rest.find("OPEN(") {
            let after = &rest[p + 5..];
            match after.find(')') {
                Some(close) if is_id(&after[..close], "Q") => found.push(Marker {
                    question: after[..close].to_string(),
                    line: i + 1,
                }),
                _ => out.push(Diagnostic::new(
                    path,
                    Some(i + 1),
                    "`OPEN(` must be followed by `Q-###)`",
                )),
            }
            rest = after;
        }
    }
    found
}

/// Parses a unit file named `name` inside `units/`. `None` when the file
/// is no unit (a problem says why).
pub(super) fn parse(
    file: FileRef,
    name: &str,
    text: &str,
    out: &mut Vec<Diagnostic>,
) -> Option<Unit> {
    let path = file.path.clone();
    let Some(fid) = file_id(name, "U") else {
        out.push(Diagnostic::new(
            &path,
            None,
            "a unit file is named `U-###-<name>.md`",
        ));
        return None;
    };
    let Some(split) = split_front_matter(text) else {
        out.push(Diagnostic::new(
            &path,
            Some(1),
            "the unit has no front matter between `---` lines",
        ));
        return None;
    };
    let (fm, problems) = parse_front_matter(split.block, split.block_line);
    out.extend(
        problems
            .into_iter()
            .map(|(l, m)| Diagnostic::new(&path, Some(l), m)),
    );
    let line = |k: &str| fm.get(k).map(|f| f.line);
    for f in &fm.fields {
        if !KEYS.contains(&f.key.as_str()) {
            out.push(Diagnostic::new(
                &path,
                Some(f.line),
                format!("unknown key `{}`", f.key),
            ));
        }
    }
    let id = match fm.str("unit") {
        Some(id) if is_id(id, "U") => {
            if id != fid {
                out.push(Diagnostic::new(
                    &path,
                    line("unit"),
                    format!("unit `{id}` does not match its file name's {fid}"),
                ));
            }
            id.to_string()
        }
        Some(bad) => {
            out.push(Diagnostic::new(
                &path,
                line("unit"),
                format!("unit `{bad}` is not U-###"),
            ));
            fid.to_string()
        }
        None => {
            out.push(Diagnostic::new(&path, None, "missing key `unit`"));
            fid.to_string()
        }
    };
    for k in ["title", "owns"] {
        if fm.get(k).is_none() {
            out.push(Diagnostic::new(&path, None, format!("missing key `{k}`")));
        }
    }
    let owns = globs(
        &fm.list("owns").unwrap_or_default(),
        "owns",
        &path,
        line("owns"),
        out,
    );
    let mut consumes = Vec::new();
    for c in fm.list("consumes").unwrap_or_default() {
        match ContractRef::parse(&c) {
            Some(r) if consumes.contains(&r) => {
                out.push(Diagnostic::new(
                    &path,
                    line("consumes"),
                    format!("`consumes` lists {r} twice"),
                ));
            }
            Some(r) => consumes.push(r),
            None => out.push(Diagnostic::new(
                &path,
                line("consumes"),
                format!("`consumes` entry `{c}` is not C-### or <slug>:C-###"),
            )),
        }
    }
    let secs = sections(split.body, split.body_line);
    let mut requirements: Vec<Requirement> = Vec::new();
    let mut table = Vec::new();
    for sec in &secs {
        match sec.heading.as_str() {
            "Requirements" => {
                for (i, l) in split_lines(&sec.text).into_iter().enumerate() {
                    let Some(rest) = l.strip_prefix("- **") else {
                        continue;
                    };
                    let at = sec.line + i;
                    let rid = rest.split("**").next().unwrap_or("");
                    let parsed = rid
                        .split_once(".R")
                        .filter(|(u, _)| is_id(u, "U"))
                        .and_then(|(u, n)| {
                            n.parse::<u32>().ok().filter(|n| *n > 0).map(|n| (u, n))
                        });
                    match parsed {
                        Some((u, n)) => {
                            if u != id {
                                out.push(Diagnostic::new(
                                    &path,
                                    Some(at),
                                    format!("requirement {rid} is not one of {id}"),
                                ));
                            }
                            if requirements.iter().any(|r| r.number == n) {
                                out.push(Diagnostic::new(
                                    &path,
                                    Some(at),
                                    format!("requirement R{n} is defined twice"),
                                ));
                            } else {
                                requirements.push(Requirement {
                                    id: rid.to_string(),
                                    number: n,
                                    line: at,
                                });
                            }
                        }
                        None => out.push(Diagnostic::new(
                            &path,
                            Some(at),
                            format!("requirement id `{rid}` is not U-###.R#"),
                        )),
                    }
                }
            }
            "Verification" => table.extend(rows(sec, &path, out)),
            "Implementation" => out.push(Diagnostic::new(
                &path,
                Some(sec.line),
                "schema 4.0 splits Implementation into Constraints and Approach",
            )),
            _ => {}
        }
    }
    let open = markers(text, &path, out);
    Some(Unit {
        id,
        title: fm.str("title").map(str::to_string),
        owns,
        consumes,
        requirements,
        rows: table,
        open,
        sections: secs,
        front_matter: fm,
        text: text.to_string(),
        file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_carry_the_id() {
        assert_eq!(file_id("U-012-parser.md", "U"), Some("U-012"));
        assert_eq!(file_id("U-1000-a-b_c.md", "U"), Some("U-1000"));
        assert_eq!(file_id("U-012.md", "U"), None);
        assert_eq!(file_id("U-12-x.md", "U"), None);
        assert_eq!(file_id("U-012-x.txt", "U"), None);
        assert_eq!(file_id("U-012-.md", "U"), None);
    }

    #[test]
    fn covers_lists_ranges_and_all() {
        assert_eq!(parse_covers("R1, R3"), Ok(Covers::Some(vec![1, 3])));
        assert_eq!(parse_covers("R1–R4"), Ok(Covers::Some(vec![1, 2, 3, 4])));
        assert_eq!(parse_covers("R2-R3, R1"), Ok(Covers::Some(vec![1, 2, 3])));
        assert_eq!(parse_covers("R1–4"), Ok(Covers::Some(vec![1, 2, 3, 4])));
        assert_eq!(parse_covers(" all "), Ok(Covers::All));
        assert!(parse_covers("R4–R1").is_err());
        assert!(parse_covers("1, 2").is_err());
        assert!(parse_covers("R0").is_err());
        assert!(parse_covers("").is_err());
    }

    #[test]
    fn contract_refs() {
        assert_eq!(
            ContractRef::parse("C-001").map(|r| r.key()),
            Some("C-001".into())
        );
        assert_eq!(
            ContractRef::parse("payments:C-004").map(|r| r.key()),
            Some("payments:C-004".into())
        );
        assert_eq!(ContractRef::parse(":C-004"), None);
        assert_eq!(ContractRef::parse("C-04"), None);
        assert_eq!(ContractRef::parse("U-001"), None);
    }

    fn unit(text: &str) -> (Option<Unit>, Vec<Diagnostic>) {
        let mut d = Vec::new();
        let u = parse(
            FileRef {
                path: "s/units/U-012-x.md".into(),
                oid: "0".into(),
            },
            "U-012-x.md",
            text,
            &mut d,
        );
        (u, d)
    }

    #[test]
    fn parses_a_unit() {
        let (u, d) = unit(concat!(
            "---\nunit: U-012\ntitle: Parser\nowns:\n  - src/p.ts\nconsumes: [C-001, payments:C-004]\n---\n\n",
            "## Requirements\n- **U-012.R1** — WHEN …\n  continued\n- **U-012.R2** — OPEN(Q-003) …\n- **U-012.R3** — …\n\n",
            "## Constraints\n- Export `parse` from `src/p.ts`: a pre-written test imports it.\n\n",
            "## Verification\n| Covers | Command |\n| --- | --- |\n| R1, R3 | `npm test -- parser.edge` |\n",
            "| R2 | `a \\| b` |\n",
        ));
        assert_eq!(d, vec![]);
        let u = u.unwrap();
        assert_eq!(u.id, "U-012");
        assert_eq!(
            u.consumes.iter().map(|c| c.key()).collect::<Vec<_>>(),
            vec!["C-001", "payments:C-004"]
        );
        assert_eq!(
            u.requirements
                .iter()
                .map(|r| (r.number, r.line))
                .collect::<Vec<_>>(),
            vec![(1, 10), (2, 12), (3, 13)]
        );
        assert_eq!(u.rows.len(), 2);
        assert_eq!(u.rows[0].command, "npm test -- parser.edge");
        assert_eq!(u.rows[0].line, 21);
        assert_eq!(u.rows[1].command, "a | b");
        assert_eq!(
            u.open,
            vec![Marker {
                question: "Q-003".into(),
                line: 12
            }]
        );
        assert!(u.uncovered().is_empty());
        assert!(u.has_section("Constraints"));
    }

    #[test]
    fn reports_unit_problems() {
        let (u, d) = unit(concat!(
            "---\nunit: U-013\nconsumes: [C-1, C-001, C-001]\nextra: 1\n---\n",
            "## Requirements\n- **U-013.R1** — a\n- **U-012.R1** — b\n- **U-012.Rx** — c\n",
            "## Verification\n| Covers | Command |\n|---|---|\n| R9 | npm test |\n| Rx | `x` |\n| R1 | `a` | exit 0 |\n",
            "OPEN(Q-1)\n",
        ));
        let u = u.unwrap();
        let msgs: Vec<String> = d
            .iter()
            .map(|x| format!("{:?} {}", x.line, x.message))
            .collect();
        assert_eq!(
            msgs,
            vec![
                "Some(4) unknown key `extra`",
                "Some(2) unit `U-013` does not match its file name's U-012",
                "None missing key `title`",
                "None missing key `owns`",
                "Some(3) `consumes` entry `C-1` is not C-### or <slug>:C-###",
                "Some(3) `consumes` lists C-001 twice",
                "Some(8) requirement U-012.R1 is not one of U-013",
                "Some(8) requirement R1 is defined twice",
                "Some(9) requirement id `U-012.Rx` is not U-###.R#",
                "Some(13) a Verification command must be in backticks",
                "Some(14) Covers `Rx` is not R#, a range R#–R# or `all`",
                "Some(15) a Verification row has more than the Covers and Command columns",
                "Some(16) `OPEN(` must be followed by `Q-###)`",
            ]
        );
        assert_eq!(u.uncovered().len(), 0);
        assert_eq!(u.rows.len(), 3);
    }

    #[test]
    fn refuses_the_3_0_implementation_region() {
        let (u, d) = unit(concat!(
            "---\nunit: U-012\ntitle: P\nowns: [src/p.ts]\n---\n",
            "## Requirements\n- **U-012.R1** — a\n",
            "## Implementation\n- Create it.\n",
            "## Verification\n| Covers | Command |\n|---|---|\n| R1 | `x` |\n",
        ));
        assert!(u.is_some());
        let msgs: Vec<String> = d
            .iter()
            .map(|x| format!("{:?} {}", x.line, x.message))
            .collect();
        assert_eq!(
            msgs,
            vec!["Some(8) schema 4.0 splits Implementation into Constraints and Approach"]
        );
    }
}
