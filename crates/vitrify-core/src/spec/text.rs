//! Text primitives shared by every spec file: universal-newline line
//! splitting, the front matter subset, and `##` sections.
//!
//! The front matter grammar is a deliberate subset of YAML, the one these
//! files use: `key: value` scalars, inline `[a, b]` and block `- a` lists, and
//! one level of nested `key: value` maps (`commands:`). A value is cut at a
//! `#` preceded by whitespace (a comment), and a value wrapped in one pair of
//! matching quotes loses them. Anything else is a problem reported with its
//! line, never a failure of the whole file.

/// Splits `text` into lines; `\n`, `\r\n` and a lone `\r` each end one. A
/// final terminator does not produce an empty last line.
pub fn split_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                i += 1;
                if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// A front matter value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// `key: value`, or `key:` with nothing under it (the empty string).
    Str(String),
    /// `key: [a, b]`, or `key:` followed by `- a` lines.
    List(Vec<String>),
    /// `key:` followed by indented `sub: value` lines, in file order.
    Map(Vec<(String, String)>),
}

/// One top-level key of a front matter block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The key.
    pub key: String,
    /// Its value.
    pub value: Value,
    /// The 1-based line of the key in the file.
    pub line: usize,
}

/// A parsed front matter block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatter {
    /// The keys in file order; a repeated key keeps its first position and
    /// its last value.
    pub fields: Vec<Field>,
}

impl FrontMatter {
    /// The field named `key`.
    pub fn get(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }

    /// The scalar at `key`, trimmed; `None` when absent, empty or not a
    /// scalar.
    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key).map(|f| &f.value) {
            Some(Value::Str(s)) if !s.is_empty() => Some(s),
            _ => None,
        }
    }

    /// The list at `key`; `None` when absent. A `key:` with nothing under it
    /// is the empty list.
    pub fn list(&self, key: &str) -> Option<Vec<String>> {
        match self.get(key).map(|f| &f.value) {
            None => None,
            Some(Value::List(l)) => Some(l.clone()),
            Some(Value::Str(s)) if s.is_empty() => Some(Vec::new()),
            Some(Value::Str(s)) => Some(vec![s.clone()]),
            Some(Value::Map(_)) => None,
        }
    }
}

/// A file split at its front matter fences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split<'a> {
    /// The lines between the fences.
    pub block: &'a str,
    /// The 1-based line of the first line of `block`.
    pub block_line: usize,
    /// Everything after the closing fence.
    pub body: &'a str,
    /// The 1-based line of the first line of `body`.
    pub body_line: usize,
}

/// Splits a document at a `---` line that opens it and the next `---` line.
/// `None` when the document does not start with a fence or never closes it.
pub fn split_front_matter(doc: &str) -> Option<Split<'_>> {
    let doc = doc.strip_prefix('\u{feff}').unwrap_or(doc);
    let after = doc
        .strip_prefix("---\n")
        .or_else(|| doc.strip_prefix("---\r\n"))?;
    let mut line = 2;
    let mut pos = 0;
    loop {
        let rest = &after[pos..];
        let (this, next) = match rest.find('\n') {
            Some(i) => (&rest[..i], pos + i + 1),
            None => (rest, after.len()),
        };
        if this.trim_end_matches('\r') == "---" {
            return Some(Split {
                block: &after[..pos],
                block_line: 2,
                body: &after[next..],
                body_line: line + 1,
            });
        }
        if next >= after.len() {
            return None;
        }
        pos = next;
        line += 1;
    }
}

/// Cuts a value at the first `#` preceded by whitespace, then trims it.
fn strip_comment(v: &str) -> &str {
    let bytes = v.as_bytes();
    let cut = (1..bytes.len())
        .find(|&i| bytes[i] == b'#' && bytes[i - 1].is_ascii_whitespace())
        .unwrap_or(bytes.len());
    v[..cut].trim()
}

/// Drops one pair of matching quotes around a value.
fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `key: rest` at column 0, the key made of `[A-Za-z0-9_-]`.
fn key_line(line: &str) -> Option<(&str, &str)> {
    let colon = line.find(':')?;
    let key = &line[..colon];
    if key.is_empty() || !key.chars().all(is_key_char) {
        return None;
    }
    let rest = &line[colon + 1..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((key, rest.trim_start()))
}

/// An indented `- item` line: the item.
fn block_item(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.len() == line.len() {
        return None;
    }
    let rest = t.strip_prefix('-')?;
    if rest.is_empty() {
        return Some("");
    }
    rest.starts_with([' ', '\t']).then(|| rest.trim_start())
}

/// An indented `sub: value` line.
fn sub_entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.len() == line.len() {
        return None;
    }
    key_line(t)
}

/// Parses a front matter block. `first_line` is the 1-based line of the
/// block's first line in its file; each problem is `(line, message)`.
pub fn parse_front_matter(block: &str, first_line: usize) -> (FrontMatter, Vec<(usize, String)>) {
    let lines = split_lines(block);
    let mut fm = FrontMatter::default();
    let mut problems = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let at = first_line + i;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            i += 1;
            continue;
        }
        if line.starts_with([' ', '\t']) {
            problems.push((
                at,
                format!("indented line belongs to no key: `{}`", line.trim()),
            ));
            i += 1;
            continue;
        }
        let Some((key, rest)) = key_line(line) else {
            problems.push((at, format!("not a `key: value` line: `{line}`")));
            i += 1;
            continue;
        };
        let raw = strip_comment(rest);
        let value;
        if raw.is_empty() {
            let mut items = Vec::new();
            let mut sub: Vec<(String, String)> = Vec::new();
            let mut j = i + 1;
            while j < lines.len() {
                let l = lines[j];
                if l.trim().is_empty() || l.trim_start().starts_with('#') {
                    j += 1;
                    continue;
                }
                if let Some(item) = block_item(l) {
                    if !sub.is_empty() {
                        problems
                            .push((first_line + j, format!("`{key}` mixes list items and keys")));
                    }
                    items.push(unquote(strip_comment(item)).to_string());
                } else if let Some((sk, sv)) = sub_entry(l) {
                    if !items.is_empty() {
                        problems
                            .push((first_line + j, format!("`{key}` mixes list items and keys")));
                    }
                    let sv = unquote(strip_comment(sv)).to_string();
                    match sub.iter_mut().find(|(k, _)| k == sk) {
                        Some(slot) => {
                            problems.push((first_line + j, format!("`{key}.{sk}` is set twice")));
                            slot.1 = sv;
                        }
                        None => sub.push((sk.to_string(), sv)),
                    }
                } else if l.starts_with([' ', '\t']) {
                    problems.push((
                        first_line + j,
                        format!("not a list item or key under `{key}`: `{}`", l.trim()),
                    ));
                } else {
                    break;
                }
                j += 1;
            }
            value = if !items.is_empty() {
                Value::List(items)
            } else if !sub.is_empty() {
                Value::Map(sub)
            } else {
                Value::Str(String::new())
            };
            i = j;
        } else if let Some(inner) = raw.strip_prefix('[') {
            match inner.strip_suffix(']') {
                Some(inner) => {
                    value = Value::List(
                        inner
                            .split(',')
                            .map(|x| unquote(x).to_string())
                            .filter(|x| !x.is_empty())
                            .collect(),
                    );
                }
                None => {
                    problems.push((at, format!("`{key}`: an inline list has no closing `]`")));
                    value = Value::List(Vec::new());
                }
            }
            i += 1;
        } else {
            value = Value::Str(unquote(raw).to_string());
            i += 1;
        }
        match fm.fields.iter_mut().find(|f| f.key == key) {
            Some(f) => {
                problems.push((at, format!("`{key}` is set twice")));
                f.value = value;
            }
            None => fm.fields.push(Field {
                key: key.to_string(),
                value,
                line: at,
            }),
        }
    }
    (fm, problems)
}

/// A `## ` section of a Markdown body.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Section {
    /// The heading text after `## `, trimmed.
    pub heading: String,
    /// The 1-based line of the heading.
    pub line: usize,
    /// The heading line and every line up to the next `## ` heading, with
    /// trailing blank lines dropped, each line ending in `\n`.
    #[serde(skip)]
    pub text: String,
}

/// The `## ` sections of a body whose first line is line `first_line`.
/// Headings inside fenced code blocks do not count.
pub fn sections(body: &str, first_line: usize) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    let flush = |out: &mut Vec<Section>, lines: &mut Vec<&str>| {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if let Some(s) = out.last_mut() {
            for l in lines.iter() {
                s.text.push_str(l);
                s.text.push('\n');
            }
        }
        lines.clear();
    };
    for (i, line) in split_lines(body).into_iter().enumerate() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
        } else if t.starts_with("```") {
            fence = Some("```");
        } else if t.starts_with("~~~") {
            fence = Some("~~~");
        } else if let Some(h) = line.strip_prefix("## ") {
            flush(&mut out, &mut lines);
            out.push(Section {
                heading: h.trim().to_string(),
                line: first_line + i,
                text: String::new(),
            });
        }
        if !out.is_empty() {
            lines.push(line);
        }
    }
    flush(&mut out, &mut lines);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_universal_newlines() {
        assert_eq!(split_lines(""), Vec::<&str>::new());
        assert_eq!(split_lines("a\n"), vec!["a"]);
        assert_eq!(split_lines("a\r\nb\rc\nd"), vec!["a", "b", "c", "d"]);
        assert_eq!(split_lines("\n\n"), vec!["", ""]);
        assert_eq!(split_lines("a\r\r\nb"), vec!["a", "", "b"]);
    }

    #[test]
    fn splits_at_fences() {
        let s = split_front_matter("---\na: 1\nb: 2\n---\nbody\n").unwrap();
        assert_eq!(s.block, "a: 1\nb: 2\n");
        assert_eq!(s.body, "body\n");
        assert_eq!(s.body_line, 5);
        let s = split_front_matter("---\r\na: 1\r\n---\r\n").unwrap();
        assert_eq!(s.block, "a: 1\r\n");
        assert_eq!(s.body, "");
        let s = split_front_matter("---\n---\nx").unwrap();
        assert_eq!(s.block, "");
        assert_eq!(s.body_line, 3);
        assert!(split_front_matter("a: 1\n---\n").is_none());
        assert!(split_front_matter("---\na: 1\n").is_none());
        assert!(split_front_matter("---\na: 1\n----\n").is_none());
    }

    fn fm(block: &str) -> (FrontMatter, Vec<(usize, String)>) {
        parse_front_matter(block, 2)
    }

    #[test]
    fn parses_scalars_lists_and_maps() {
        let (f, p) = fm(concat!(
            "sdd: checkout-core   # the slug\n",
            "title: \"Checkout: core\"\n",
            "schema_version: 3.0\n",
            "scope_roots: [src/checkout/, 'tests/checkout/']\n",
            "depends_on: []\n",
            "owns:\n",
            "  - src/a.ts\n",
            "\n",
            "  - src/b.ts  # comment\n",
            "commands:\n",
            "  bootstrap: uv sync --frozen\n",
            "  build: none\n",
            "  test: python3 -c \"import sys; print(1)\"\n",
            "unmanaged:\n",
            "inputs: [a#b]\n",
        ));
        assert_eq!(p, vec![]);
        assert_eq!(f.str("sdd"), Some("checkout-core"));
        assert_eq!(f.str("title"), Some("Checkout: core"));
        assert_eq!(f.str("schema_version"), Some("3.0"));
        assert_eq!(
            f.list("scope_roots").unwrap(),
            vec!["src/checkout/", "tests/checkout/"]
        );
        assert_eq!(f.list("depends_on").unwrap(), Vec::<String>::new());
        assert_eq!(f.list("owns").unwrap(), vec!["src/a.ts", "src/b.ts"]);
        assert_eq!(f.list("unmanaged").unwrap(), Vec::<String>::new());
        assert_eq!(f.list("inputs").unwrap(), vec!["a#b"]);
        assert_eq!(f.list("missing"), None);
        assert_eq!(f.get("owns").unwrap().line, 7);
        let Value::Map(m) = &f.get("commands").unwrap().value else {
            panic!("not a map")
        };
        assert_eq!(m[0], ("bootstrap".into(), "uv sync --frozen".into()));
        assert_eq!(m[2].1, "python3 -c \"import sys; print(1)\"");
    }

    #[test]
    fn reports_problems_with_lines() {
        let (f, p) = fm("a: 1\nnot a key line\n  stray\nb: [x, y\na: 2\nc:\n  - x\n  k: v\n");
        assert_eq!(f.str("a"), Some("2"));
        let lines: Vec<usize> = p.iter().map(|(l, _)| *l).collect();
        assert_eq!(lines, vec![3, 4, 5, 6, 9]);
        assert!(p[3].1.contains("set twice"));
        assert!(p[4].1.contains("mixes"));
    }

    #[test]
    fn a_url_value_keeps_its_colon() {
        let (f, p) = fm("link: https://example.com/x\nkey:value\n");
        assert_eq!(f.str("link"), Some("https://example.com/x"));
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn sections_skip_code_fences_and_trailing_blanks() {
        let body = "intro\n## One\na\n\n```\n## not a heading\n```\n\n\n## Two\nb\n### sub\n";
        let s = sections(body, 10);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].heading, "One");
        assert_eq!(s[0].line, 11);
        assert_eq!(s[0].text, "## One\na\n\n```\n## not a heading\n```\n");
        assert_eq!(s[1].text, "## Two\nb\n### sub\n");
        assert_eq!(s[1].line, 19);
    }
}
