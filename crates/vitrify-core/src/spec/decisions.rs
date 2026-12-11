//! `decisions.md`: `D-###` decisions and `Q-###` questions.
//!
//! An entry is a list item `- **D-###** (<date>) — <decision>.` or
//! `- **Q-###** (<date>, open) — <question>.`; a question is resolved by
//! writing `(<date>, resolved <date>)`.

use super::text::split_lines;
use super::unit::markers;
use super::{Diagnostic, FileRef, Marker, is_id};

/// Whether an entry is a decision or a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    /// `D-###`.
    Decision,
    /// `Q-###`.
    Question,
}

/// One entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    /// `D-###` or `Q-###`.
    pub id: String,
    /// Decision or question.
    pub kind: EntryType,
    /// For a question: whether it is open. Always `false` for a decision.
    pub open: bool,
    /// The 1-based line.
    pub line: usize,
}

/// `decisions.md`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Decisions {
    /// The file.
    pub file: FileRef,
    /// The entries, in file order.
    pub entries: Vec<Entry>,
    /// `OPEN(Q-###)` markers in the file itself.
    pub open_markers: Vec<Marker>,
    /// Whether the file ends with a newline (or is empty). Appending a
    /// question to one that does not adds it.
    pub final_newline: bool,
}

impl Decisions {
    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Whether `id` is an open question.
    pub fn is_open(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.open)
    }

    /// The open questions, in file order.
    pub fn open_questions(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.open)
    }

    /// The next free `Q-###`: one past the highest question id.
    pub fn next_question(&self) -> String {
        let n = self
            .entries
            .iter()
            .filter(|e| e.kind == EntryType::Question)
            .filter_map(|e| e.id[2..].parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        format!("Q-{:03}", n + 1)
    }
}

pub(super) fn parse(file: FileRef, text: &str, out: &mut Vec<Diagnostic>) -> Decisions {
    let path = file.path.clone();
    let mut entries: Vec<Entry> = Vec::new();
    for (i, l) in split_lines(text).into_iter().enumerate() {
        let at = i + 1;
        let Some(rest) = l.strip_prefix("- **") else {
            continue;
        };
        let id = rest.split("**").next().unwrap_or("");
        let kind = if is_id(id, "D") {
            EntryType::Decision
        } else if is_id(id, "Q") {
            EntryType::Question
        } else {
            continue;
        };
        let after = rest[id.len()..].trim_start_matches('*').trim_start();
        let paren = after
            .strip_prefix('(')
            .and_then(|p| p.split_once(')'))
            .map(|(p, _)| p);
        let mut open = false;
        match (kind, paren) {
            (_, None) => out.push(Diagnostic::new(
                &path,
                Some(at),
                format!("{id} has no `(<date>…)` after its id"),
            )),
            (EntryType::Question, Some(p)) => {
                let parts: Vec<&str> = p.split(',').map(str::trim).collect();
                if parts.iter().any(|s| s.starts_with("resolved")) {
                } else if parts.contains(&"open") {
                    open = true;
                } else {
                    out.push(Diagnostic::new(
                        &path,
                        Some(at),
                        format!("{id} is neither `open` nor `resolved <date>`; it counts as open"),
                    ));
                    open = true;
                }
            }
            (EntryType::Decision, Some(_)) => {}
        }
        if entries.iter().any(|e| e.id == id) {
            out.push(Diagnostic::new(
                &path,
                Some(at),
                format!("{id} is defined twice"),
            ));
            continue;
        }
        entries.push(Entry {
            id: id.to_string(),
            kind,
            open,
            line: at,
        });
    }
    let open_markers = markers(text, &path, out);
    Decisions {
        file,
        entries,
        open_markers,
        final_newline: text.is_empty() || text.ends_with('\n'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_decisions_and_questions() {
        let mut d = Vec::new();
        let text = concat!(
            "# Decisions\n",
            "- **D-001** (2026-10-28) — Leading zeros are one NUM. Affects U-003.\n",
            "- **Q-001** (2026-10-29, open) — Refunds? Blocks U-004.\n",
            "- **Q-002** (2026-10-29, resolved 2026-11-01) — Rounding? Blocks U-004.\n",
            "- **Q-004** (2026-10-29) — Unclear.\n",
            "- **Q-001** (2026-10-30, open) — Again.\n",
            "- **D-002** — no date\n",
        );
        let x = parse(
            FileRef {
                path: "d.md".into(),
                oid: "0".into(),
            },
            text,
            &mut d,
        );
        let got: Vec<(&str, bool)> = x.entries.iter().map(|e| (e.id.as_str(), e.open)).collect();
        assert_eq!(
            got,
            vec![
                ("D-001", false),
                ("Q-001", true),
                ("Q-002", false),
                ("Q-004", true),
                ("D-002", false)
            ]
        );
        assert!(x.is_open("Q-001") && !x.is_open("Q-002") && !x.is_open("Q-009"));
        assert_eq!(x.next_question(), "Q-005");
        let lines: Vec<Option<usize>> = d.iter().map(|x| x.line).collect();
        assert_eq!(lines, vec![Some(5), Some(6), Some(7)]);
    }
}
