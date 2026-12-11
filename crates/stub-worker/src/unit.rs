//! A unit as the stub sees it in its worktree: the SDD whose `sdd.md` front
//! matter names the slug, the unit file under its `units/`, and the globs
//! its `owns:` lists; and the files of a reference tree those globs match.

use std::path::{Path, PathBuf};

/// Directories never searched for an `sdd.md` or listed as reference files.
const SKIP: [&str; 4] = [".git", "node_modules", "target", ".vitrify"];

/// The front matter of a markdown file: the lines between its opening
/// `---` and the next `---`.
fn front_matter(text: &str) -> Vec<&str> {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Vec::new();
    }
    lines.take_while(|l| l.trim_end() != "---").collect()
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
}

/// The value of a scalar key of the front matter.
fn scalar(front: &[&str], key: &str) -> Option<String> {
    front.iter().find_map(|l| {
        let rest = l.strip_prefix(key)?.strip_prefix(':')?;
        Some(unquote(rest))
    })
}

/// A list key of the front matter, as a flow list (`[a, b]`) or a block
/// list (`- a` lines under it).
fn list(front: &[&str], key: &str) -> Vec<String> {
    let Some(at) = front
        .iter()
        .position(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))
    else {
        return Vec::new();
    };
    let rest = front[at][key.len() + 1..].trim();
    if let Some(inner) = rest.strip_prefix('[') {
        return inner
            .trim_end_matches(']')
            .split(',')
            .map(unquote)
            .filter(|s| !s.is_empty())
            .collect();
    }
    front[at + 1..]
        .iter()
        .map_while(|l| l.trim_start().strip_prefix("- ").map(unquote))
        .collect()
}

/// Every file under `root`, as `/`-separated paths relative to it, sorted.
pub fn files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if SKIP.iter().any(|s| name == *s) {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(rel) = path.strip_prefix(root) {
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push(parts.join("/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// The directory of the SDD `slug` under `root`: the one whose `sdd.md`
/// says `sdd: <slug>`.
pub fn sdd_dir(root: &Path, slug: &str) -> Option<PathBuf> {
    files(root)
        .into_iter()
        .filter(|p| p == "sdd.md" || p.ends_with("/sdd.md"))
        .map(|p| root.join(p))
        .find(|p| {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            scalar(&front_matter(&text), "sdd").as_deref() == Some(slug)
        })
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// The globs unit `unit` of SDD `slug` owns, from `units/<unit>-*.md`.
pub fn owns(root: &Path, slug: &str, unit: &str) -> Result<Vec<String>, String> {
    let dir = sdd_dir(root, slug).ok_or_else(|| format!("no sdd.md says `sdd: {slug}`"))?;
    let units = dir.join("units");
    let mut names: Vec<String> = std::fs::read_dir(&units)
        .map_err(|e| format!("{}: {e}", units.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            n.ends_with(".md") && (n.starts_with(&format!("{unit}-")) || *n == format!("{unit}.md"))
        })
        .collect();
    names.sort();
    let name = names
        .first()
        .ok_or_else(|| format!("no unit file for {unit} in {}", units.display()))?;
    let text = std::fs::read_to_string(units.join(name)).map_err(|e| e.to_string())?;
    Ok(list(&front_matter(&text), "owns"))
}

/// The units of the SDD `slug`, as `U-###` ids sorted, from its `units/`.
pub fn units(root: &Path, slug: &str) -> Vec<String> {
    let Some(dir) = sdd_dir(root, slug) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = std::fs::read_dir(dir.join("units"))
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("U-") && n.ends_with(".md"))
                .filter_map(|n| n.get(..5).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids.dedup();
    ids
}

/// The SDD `slug` and the SDDs it depends on, transitively, upstream
/// first: a repair's scope.
pub fn scope(root: &Path, slug: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut todo = vec![slug.to_string()];
    while let Some(s) = todo.pop() {
        if out.contains(&s) {
            continue;
        }
        let text = sdd_dir(root, &s)
            .and_then(|d| std::fs::read_to_string(d.join("sdd.md")).ok())
            .unwrap_or_default();
        todo.extend(list(&front_matter(&text), "depends_on"));
        out.insert(0, s);
    }
    out
}

/// Whether `path` matches `glob`: `*` matches within one path segment,
/// `**` any number of whole segments, and a glob ending in `/` everything
/// under that directory.
pub fn matches(glob: &str, path: &str) -> bool {
    let glob = match glob.strip_suffix('/') {
        Some(dir) => format!("{dir}/**"),
        None => glob.to_string(),
    };
    let pattern: Vec<&str> = glob.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    match_segments(&pattern, &path)
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| match_segments(rest, &path[skip..])),
        Some((first, rest)) => path.split_first().is_some_and(|(p, tail)| {
            match_segment(first.as_bytes(), p.as_bytes()) && match_segments(rest, tail)
        }),
    }
}

fn match_segment(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|skip| match_segment(rest, &text[skip..])),
        Some((c, rest)) => text
            .split_first()
            .is_some_and(|(t, tail)| t == c && match_segment(rest, tail)),
    }
}

/// The files under `root` some glob of `owns` matches.
pub fn owned_files(root: &Path, owns: &[String]) -> Vec<String> {
    files(root)
        .into_iter()
        .filter(|p| owns.iter().any(|g| matches(g, p)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_within_and_across_segments() {
        assert!(matches("src/calc/*.py", "src/calc/cli.py"));
        assert!(!matches("src/calc/*.py", "src/calc/sub/cli.py"));
        assert!(matches("src/**/*.py", "src/calc/sub/cli.py"));
        assert!(matches("src/**/*.py", "src/cli.py"));
        assert!(matches("src/calc/", "src/calc/a/b.txt"));
        assert!(matches("src/calc/**", "src/calc/a.txt"));
        assert!(matches("tests/test_cli.py", "tests/test_cli.py"));
        assert!(!matches("tests/test_cli.py", "tests/test_cli.pyc"));
        assert!(matches("src/test_*_x.py", "src/test_a_x.py"));
    }

    #[test]
    fn owns_reads_flow_and_block_lists() {
        let flow = "---\nunit: U-001\nowns: [src/a.py, \"src/b.py\"]\nconsumes: []\n---\nbody";
        assert_eq!(list(&front_matter(flow), "owns"), ["src/a.py", "src/b.py"]);
        let block = "---\nunit: U-001\nowns:\n  - src/a.py\n  - 'src/b/**'\nconsumes: []\n---\n";
        assert_eq!(list(&front_matter(block), "owns"), ["src/a.py", "src/b/**"]);
        assert_eq!(
            scalar(&front_matter(block), "unit").as_deref(),
            Some("U-001")
        );
    }
}
