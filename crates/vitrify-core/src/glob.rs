//! Path globs, as written in `owns`, `tests`, `unmanaged`, `inputs` and
//! `scope_roots`.
//!
//! A glob is a repository-relative, `/`-separated pattern:
//!
//! - `*` matches any run of characters within one path segment, `?` one
//!   character other than `/`;
//! - a segment that is exactly `**` matches zero or more whole segments;
//! - a trailing `/` makes the glob a directory: it matches every path under
//!   a directory the rest matches (`src/*/` matches `src/a/b.py`);
//! - a glob with no wildcard is a literal path: it matches itself and, as a
//!   directory, everything under it (`calc` matches `calc` and
//!   `calc/errors.py`).
//!
//! Every other character, `[` and `]` included, is literal. A glob is
//! refused when it is empty, starts with `/`, or has an empty, `.` or `..`
//! segment.
//!
//! Beside matching, [`Glob::overlaps`] decides whether two globs can match
//! one path (exclusive ownership), and [`Glob::within`] whether every path a
//! glob matches is inside one of a set of roots.

use std::fmt;

use crate::tree::{Tree, TreeEntry};

/// One segment of a glob.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    /// `**`: zero or more segments.
    Any,
    /// A segment with `*` and `?` wildcards, or none.
    Pat(Vec<char>),
}

impl Seg {
    fn is_literal(&self) -> bool {
        matches!(self, Seg::Pat(p) if !p.iter().any(|&c| c == '*' || c == '?'))
    }
}

/// A parsed glob.
#[derive(Clone, PartialEq, Eq)]
pub struct Glob {
    raw: String,
    /// The segments; a directory glob ends with [`Seg::Any`].
    segs: Vec<Seg>,
    /// The leading literal segments, joined: every match is this path or
    /// under it.
    prefix: String,
    /// Whether the glob is a literal path.
    literal: bool,
}

/// Why a glob is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("glob `{glob}` {reason}")]
pub struct GlobError {
    /// The glob as written.
    pub glob: String,
    /// What is wrong with it.
    pub reason: &'static str,
}

impl Glob {
    /// Parses a glob.
    pub fn new(raw: &str) -> Result<Glob, GlobError> {
        let fail = |reason| GlobError {
            glob: raw.to_string(),
            reason,
        };
        if raw.is_empty() {
            return Err(fail("is empty"));
        }
        if raw.starts_with('/') {
            return Err(fail(
                "starts with `/`: write it relative to the repository root",
            ));
        }
        let (body, dir) = match raw.strip_suffix('/') {
            Some(b) => (b, true),
            None => (raw, false),
        };
        let mut segs = Vec::new();
        for s in body.split('/') {
            match s {
                "" => return Err(fail("has an empty path segment")),
                "." | ".." => return Err(fail("has a `.` or `..` segment")),
                "**" => {
                    if segs.last() != Some(&Seg::Any) {
                        segs.push(Seg::Any);
                    }
                }
                _ => segs.push(Seg::Pat(s.chars().collect())),
            }
        }
        let literal = segs.iter().all(Seg::is_literal);
        let prefix = segs
            .iter()
            .take_while(|s| s.is_literal())
            .map(|s| match s {
                Seg::Pat(p) => p.iter().collect::<String>(),
                Seg::Any => String::new(),
            })
            .collect::<Vec<_>>()
            .join("/");
        if (dir || literal) && segs.last() != Some(&Seg::Any) {
            segs.push(Seg::Any);
        }
        Ok(Glob {
            raw: raw.to_string(),
            segs,
            prefix,
            literal,
        })
    }

    /// The glob as written.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Whether the glob has no wildcard.
    pub fn is_literal(&self) -> bool {
        self.literal
    }

    /// The leading segments that hold no wildcard, joined with `/`: every
    /// path the glob matches is this path or under it, so a sorted listing
    /// is narrowed to it first (see [`crate::tree::Tree::at_or_under`]).
    pub fn literal_prefix(&self) -> &str {
        &self.prefix
    }

    /// Whether the glob matches `path`.
    pub fn matches(&self, path: &str) -> bool {
        let Some(rest) = path.strip_prefix(self.prefix.as_str()) else {
            return false;
        };
        if self.literal {
            return rest.is_empty() || rest.starts_with('/');
        }
        let parts: Vec<&str> = path.split('/').collect();
        match_segs(&self.segs, &parts)
    }

    /// The entries of `tree` the glob matches, in path order. Only the
    /// listing under the literal prefix is visited.
    pub fn select<'t>(&self, tree: &'t Tree) -> impl Iterator<Item = &'t TreeEntry> {
        tree.at_or_under(&self.prefix)
            .filter(move |e| self.matches(&e.path))
    }

    /// Whether some path matches both globs.
    pub fn overlaps(&self, other: &Glob) -> bool {
        let (a, b) = (&self.prefix, &other.prefix);
        let related = a.is_empty()
            || b.is_empty()
            || a == b
            || a.starts_with(&format!("{b}/"))
            || b.starts_with(&format!("{a}/"));
        related && overlap_segs(&self.segs, &other.segs)
    }

    /// Whether every path the glob matches is matched by one of `roots`.
    /// The check is per root: a glob only the union of several roots covers
    /// is reported as outside them. A literal glob counts as inside a root
    /// that matches its path, as a file it names would be.
    pub fn within(&self, roots: &[Glob]) -> bool {
        roots
            .iter()
            .any(|r| (self.literal && r.matches(&self.prefix)) || subset_segs(&self.segs, &r.segs))
    }
}

impl fmt::Debug for Glob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Glob({:?})", self.raw)
    }
}

impl fmt::Display for Glob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl serde::Serialize for Glob {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.raw)
    }
}

/// Whether `segs` matches the path segments `parts`.
fn match_segs(segs: &[Seg], parts: &[&str]) -> bool {
    match segs.split_first() {
        None => parts.is_empty(),
        Some((Seg::Any, rest)) => (0..=parts.len()).any(|i| match_segs(rest, &parts[i..])),
        Some((Seg::Pat(p), rest)) => match parts.split_first() {
            Some((first, tail)) => {
                let s: Vec<char> = first.chars().collect();
                match_seg(p, &s) && match_segs(rest, tail)
            }
            None => false,
        },
    }
}

/// Whether one segment pattern matches the segment `s`.
fn match_seg(p: &[char], s: &[char]) -> bool {
    // iterative wildcard match with one backtrack point
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// Whether some path matches both segment lists.
fn overlap_segs(a: &[Seg], b: &[Seg]) -> bool {
    match (a.split_first(), b.split_first()) {
        (None, None) => true,
        (Some((Seg::Any, ra)), _) => {
            overlap_segs(ra, b) || (!b.is_empty() && overlap_segs(a, &b[1..]))
        }
        (_, Some((Seg::Any, rb))) => {
            overlap_segs(a, rb) || (!a.is_empty() && overlap_segs(&a[1..], b))
        }
        (Some((Seg::Pat(p), ra)), Some((Seg::Pat(q), rb))) => {
            overlap_seg(p, q) && overlap_segs(ra, rb)
        }
        _ => false,
    }
}

/// Whether some segment matches both segment patterns.
fn overlap_seg(p: &[char], q: &[char]) -> bool {
    let (n, m) = (p.len(), q.len());
    // seen[i][j]: the state (i, j) was already explored
    let mut seen = vec![false; (n + 1) * (m + 1)];
    let mut stack = vec![(0usize, 0usize)];
    while let Some((i, j)) = stack.pop() {
        if seen[i * (m + 1) + j] {
            continue;
        }
        seen[i * (m + 1) + j] = true;
        if i == n && j == m {
            return true;
        }
        let pi = p.get(i).copied();
        let qj = q.get(j).copied();
        if pi == Some('*') {
            stack.push((i + 1, j));
            if qj.is_some() && qj != Some('*') {
                stack.push((i, j + 1));
            }
        }
        if qj == Some('*') {
            stack.push((i, j + 1));
            if pi.is_some() && pi != Some('*') {
                stack.push((i + 1, j));
            }
        }
        if let (Some(x), Some(y)) = (pi, qj)
            && x != '*'
            && y != '*'
            && (x == '?' || y == '?' || x == y)
        {
            stack.push((i + 1, j + 1));
        }
    }
    false
}

/// Whether every path `g` matches is matched by `r`. Sound, and complete for
/// the shapes specs use (literal and wildcard segments under a literal or
/// directory root).
fn subset_segs(g: &[Seg], r: &[Seg]) -> bool {
    match (g.split_first(), r.split_first()) {
        (None, None) => true,
        (_, Some((Seg::Any, rr))) => {
            rr.is_empty()
                || subset_segs(g, rr)
                || match g.split_first() {
                    Some((Seg::Any, _)) => subset_segs(&g[1..], r),
                    Some(_) => subset_segs(&g[1..], r),
                    None => false,
                }
        }
        (Some((Seg::Pat(p), rg)), Some((Seg::Pat(q), rr))) => {
            subset_seg(p, q) && subset_segs(rg, rr)
        }
        _ => false,
    }
}

/// Whether every segment `p` matches is matched by `q`.
fn subset_seg(p: &[char], q: &[char]) -> bool {
    if q.iter().all(|&c| c == '*') && !q.is_empty() {
        return true;
    }
    if p == q {
        return true;
    }
    let literal = !p.iter().any(|&c| c == '*' || c == '?');
    literal && match_seg(q, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(s: &str) -> Glob {
        Glob::new(s).unwrap()
    }

    #[test]
    fn wildcards_stay_within_a_segment() {
        assert!(g("tests/*.py").matches("tests/test_a.py"));
        assert!(!g("tests/*.py").matches("tests/sub/test_a.py"));
        assert!(g("tests/test_?.py").matches("tests/test_a.py"));
        assert!(!g("tests/test_?.py").matches("tests/test_ab.py"));
        assert!(g("*").matches("README.md"));
        assert!(!g("*").matches("a/b"));
        assert!(g("a*b*c").matches("aXbYc"));
        assert!(!g("a*b*c").matches("aXbY"));
    }

    #[test]
    fn double_star_spans_segments() {
        assert!(g("src/**/*.rs").matches("src/a.rs"));
        assert!(g("src/**/*.rs").matches("src/x/y/a.rs"));
        assert!(!g("src/**/*.rs").matches("lib/a.rs"));
        assert!(g("**/__pycache__/**").matches("calc/__pycache__/x.pyc"));
        assert!(g("**").matches("anything/at/all"));
    }

    #[test]
    fn trailing_slash_and_literals_take_everything_under_them() {
        assert!(g("src/checkout/").matches("src/checkout/a/b.ts"));
        assert!(!g("src/checkout/").matches("src/checkouts/a.ts"));
        assert!(g("calc").matches("calc"));
        assert!(g("calc").matches("calc/errors.py"));
        assert!(!g("calc").matches("calculator.py"));
        assert!(g("calc/__init__.py").matches("calc/__init__.py"));
        assert!(g("src/*/").matches("src/a/b/c.py"));
        assert!(!g("src/*/").matches("lib/a/b.py"));
    }

    #[test]
    fn brackets_are_literal() {
        assert!(g("a[1].txt").matches("a[1].txt"));
        assert!(!g("a[1].txt").matches("a1.txt"));
    }

    #[test]
    fn bad_globs_are_refused() {
        for bad in ["", "/abs", "a//b", "a/../b", "./a"] {
            assert!(Glob::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn literal_prefix_narrows_the_listing() {
        assert_eq!(g("src/a/*.rs").literal_prefix(), "src/a");
        assert_eq!(g("src/**").literal_prefix(), "src");
        assert_eq!(g("*.md").literal_prefix(), "");
        assert_eq!(g("calc/errors.py").literal_prefix(), "calc/errors.py");
        assert_eq!(g("tests/").literal_prefix(), "tests");
    }

    #[test]
    fn overlap_is_decided_exactly() {
        let yes = [
            ("calc/", "calc/errors.py"),
            ("calc/*.py", "calc/errors.py"),
            ("calc/*.py", "calc/e*"),
            ("src/**/x.rs", "src/a/*"),
            ("**/*.py", "tests/x.py"),
            ("a*", "*b"),
            ("a?c", "*b*"),
            ("tests/", "tests/"),
            ("src/*/", "src/a/b.rs"),
        ];
        for (a, b) in yes {
            assert!(g(a).overlaps(&g(b)), "{a} ∩ {b}");
            assert!(g(b).overlaps(&g(a)), "{b} ∩ {a}");
        }
        let no = [
            ("calc/errors.py", "calc/tokenizer.py"),
            ("calc/*.py", "calc/*.txt"),
            ("calc/*.py", "calc/sub/x.py"),
            ("src/a/", "src/b/"),
            ("a?", "abc"),
            ("tests/*.py", "calc/"),
            ("src/*.rs", "src/**/mod.txt"),
        ];
        for (a, b) in no {
            assert!(!g(a).overlaps(&g(b)), "{a} ∩ {b}");
            assert!(!g(b).overlaps(&g(a)), "{b} ∩ {a}");
        }
    }

    #[test]
    fn within_checks_each_root() {
        let roots = [g("calc/"), g("tests/"), g("pyproject.toml")];
        for inside in [
            "calc/errors.py",
            "calc/*.py",
            "calc/**",
            "calc/",
            "tests/**/test_*.py",
            "pyproject.toml",
        ] {
            assert!(g(inside).within(&roots), "{inside}");
        }
        for outside in ["*.py", "**/*.py", "calcx/a.py", "docs/", "calc*"] {
            assert!(!g(outside).within(&roots), "{outside}");
        }
        assert!(g("src/a/b.rs").within(&[g("src/*/")]));
        assert!(g("src/a/**").within(&[g("src/*/")]));
        assert!(!g("src/**").within(&[g("src/*/")]));
        assert!(g("x/y.py").within(&[g("x/*.py")]));
        assert!(!g("x/").within(&[g("x/*.py")]));
    }
}
