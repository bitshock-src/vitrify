//! Contract files: `contracts/C-###-<name>.md`.

use super::text::{Section, sections, split_lines};
use super::unit::file_id;
use super::{Diagnostic, FileRef, is_id};

/// A contract's `Producer:` line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Producer {
    /// `U-###`: the unit of this SDD that implements the surface.
    Unit(String),
    /// `external — <what>`: a surface no SDD owns, transcribed.
    External(String),
}

/// A contract.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Contract {
    /// `C-###`, from the heading; the file name's id when the heading has
    /// none.
    pub id: String,
    /// The contract file.
    pub file: FileRef,
    /// The heading's title.
    pub title: Option<String>,
    /// The `Producer:` line.
    pub producer: Option<Producer>,
    /// The `##` regions.
    pub sections: Vec<Section>,
    /// The whole file, as reading sets carry it.
    #[serde(skip)]
    pub text: String,
}

impl Contract {
    /// Whether the body has the `##` region `heading`.
    pub fn has_section(&self, heading: &str) -> bool {
        self.sections.iter().any(|s| s.heading == heading)
    }
}

/// Splits `C-### — title` at its dash (em dash, en dash or hyphen).
fn heading(h: &str) -> Option<(&str, &str)> {
    for sep in [" — ", " – ", " - "] {
        if let Some((id, title)) = h.split_once(sep) {
            return Some((id.trim(), title.trim()));
        }
    }
    None
}

/// Parses a contract file named `name` inside `contracts/`.
pub(super) fn parse(
    file: FileRef,
    name: &str,
    text: &str,
    out: &mut Vec<Diagnostic>,
) -> Option<Contract> {
    let path = file.path.clone();
    let Some(fid) = file_id(name, "C") else {
        out.push(Diagnostic::new(
            &path,
            None,
            "a contract file is named `C-###-<name>.md`",
        ));
        return None;
    };
    let lines = split_lines(text);
    let mut id = fid.to_string();
    let mut title = None;
    match lines.iter().enumerate().find(|(_, l)| l.starts_with("# ")) {
        Some((i, l)) => match heading(&l[2..]) {
            Some((hid, t)) if is_id(hid, "C") => {
                if hid != fid {
                    out.push(Diagnostic::new(
                        &path,
                        Some(i + 1),
                        format!("contract {hid} does not match its file name's {fid}"),
                    ));
                }
                id = hid.to_string();
                title = Some(t.to_string());
            }
            _ => out.push(Diagnostic::new(
                &path,
                Some(i + 1),
                "the heading is not `# C-### — <title>`",
            )),
        },
        None => out.push(Diagnostic::new(
            &path,
            None,
            "missing heading `# C-### — <title>`",
        )),
    }
    let mut producer = None;
    for (i, l) in lines.iter().enumerate() {
        let Some(v) = l.strip_prefix("- Producer:") else {
            continue;
        };
        let v = v.trim();
        let p = if is_id(v, "U") {
            Some(Producer::Unit(v.to_string()))
        } else if let Some(rest) = v.strip_prefix("external") {
            let what = rest.trim_start().trim_start_matches(['—', '–', '-']).trim();
            Some(Producer::External(what.to_string()))
        } else {
            None
        };
        match p {
            Some(_) if producer.is_some() => out.push(Diagnostic::new(
                &path,
                Some(i + 1),
                "a second `Producer:` line",
            )),
            Some(p) => producer = Some(p),
            None => out.push(Diagnostic::new(
                &path,
                Some(i + 1),
                format!("Producer `{v}` is not U-### or `external — <what>`"),
            )),
        }
    }
    if producer.is_none() && !lines.iter().any(|l| l.starts_with("- Producer:")) {
        out.push(Diagnostic::new(&path, None, "missing `- Producer:` line"));
    }
    Some(Contract {
        id,
        title,
        producer,
        sections: sections(text, 1),
        text: text.to_string(),
        file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract(name: &str, text: &str) -> (Option<Contract>, Vec<String>) {
        let mut d = Vec::new();
        let c = parse(
            FileRef {
                path: format!("s/contracts/{name}"),
                oid: "0".into(),
            },
            name,
            text,
            &mut d,
        );
        (
            c,
            d.into_iter()
                .map(|x| format!("{:?} {}", x.line, x.message))
                .collect(),
        )
    }

    #[test]
    fn parses_a_contract() {
        let (c, d) = contract(
            "C-002-handoff.md",
            "# C-002 — Cart→Payment handoff\n\n- Producer: U-004\n\n## Surface\nx\n## Semantics\ny\n",
        );
        assert_eq!(d, Vec::<String>::new());
        let c = c.unwrap();
        assert_eq!(c.id, "C-002");
        assert_eq!(c.title.as_deref(), Some("Cart→Payment handoff"));
        assert_eq!(c.producer, Some(Producer::Unit("U-004".into())));
        assert!(c.has_section("Surface") && c.has_section("Semantics"));
        let (c, _) = contract(
            "C-003-vendor.md",
            "# C-003 — Vendor\n- Producer: external — the Stripe charge API\n",
        );
        assert_eq!(
            c.unwrap().producer,
            Some(Producer::External("the Stripe charge API".into()))
        );
    }

    #[test]
    fn reports_contract_problems() {
        let (c, d) = contract("C-002-x.md", "# C-003 — X\n- Producer: someone\n");
        assert_eq!(c.unwrap().id, "C-003");
        assert_eq!(
            d,
            vec![
                "Some(1) contract C-003 does not match its file name's C-002",
                "Some(2) Producer `someone` is not U-### or `external — <what>`",
            ]
        );
        let (_, d) = contract("C-002-x.md", "no heading\n");
        assert_eq!(
            d,
            vec![
                "None missing heading `# C-### — <title>`",
                "None missing `- Producer:` line"
            ]
        );
        let (c, _) = contract("notes.md", "");
        assert!(c.is_none());
    }
}
