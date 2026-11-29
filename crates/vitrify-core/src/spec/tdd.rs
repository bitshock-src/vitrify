//! TDD files: front matter `tdd`, `title` and `status`.

use super::text::{parse_front_matter, split_front_matter};
use super::{Diagnostic, FileRef};

/// A TDD's `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum TddStatus {
    /// Being written.
    Draft,
    /// With its reviewers.
    #[serde(rename = "In Review")]
    InReview,
    /// Approved: Active SDDs may build from it.
    Approved,
}

/// A TDD.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Tdd {
    /// The TDD file.
    pub file: FileRef,
    /// `tdd`: its slug.
    pub slug: Option<String>,
    /// `title`.
    pub title: Option<String>,
    /// `status`; `None` when missing or not one of the three.
    pub status: Option<TddStatus>,
}

pub(super) fn parse(file: FileRef, text: &str, out: &mut Vec<Diagnostic>) -> Tdd {
    let path = file.path.clone();
    let mut t = Tdd {
        file,
        slug: None,
        title: None,
        status: None,
    };
    let Some(split) = split_front_matter(text) else {
        out.push(Diagnostic::new(
            &path,
            Some(1),
            "the TDD has no front matter between `---` lines",
        ));
        return t;
    };
    let (fm, problems) = parse_front_matter(split.block, split.block_line);
    out.extend(
        problems
            .into_iter()
            .map(|(l, m)| Diagnostic::new(&path, Some(l), m)),
    );
    for k in ["tdd", "title", "status"] {
        if fm.get(k).is_none() {
            out.push(Diagnostic::new(&path, None, format!("missing key `{k}`")));
        }
    }
    t.slug = fm.str("tdd").map(str::to_string);
    t.title = fm.str("title").map(str::to_string);
    t.status = match fm.str("status") {
        Some("Draft") => Some(TddStatus::Draft),
        Some("In Review") => Some(TddStatus::InReview),
        Some("Approved") => Some(TddStatus::Approved),
        Some(other) => {
            let line = fm.get("status").map(|f| f.line);
            out.push(Diagnostic::new(
                &path,
                line,
                format!("status `{other}` is not Draft, In Review or Approved"),
            ));
            None
        }
        None => None,
    };
    t
}
