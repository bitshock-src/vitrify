//! The conformance tests: every `vitrify …` invocation in the briefs, schemas,
//! templates, help texts, docs and READMEs parses against the command tree,
//! and every brief and schema prints a frame whose first and last lines agree
//! with the real output.
//!
//! How invocations are extracted, in full:
//!
//! 1. A candidate is an inline code span, or a line inside a fenced code
//!    block, that starts with `vitrify ` (a fenced line may start with `$ `
//!    or `nohup ` first). Help texts, which have no fences, count a line that
//!    starts with `vitrify ` too.
//! 2. A candidate whose second word starts with a digit is a version line
//!    (`vitrify 0.11.0 — …`), not an invocation.
//! 3. `[…]` optional groups are dropped, nesting included, and so are `…` and
//!    `...`. The command ends at a shell operator (`|`, `||`, `>`, `>>`, `2>`,
//!    `<`, `&&`, `&`, `;`), a `#` comment or a prose marker (`·`, `→`, `—`);
//!    trailing `,` `.` `:` `)` are trimmed from its last word.
//! 4. `<a|b>` and `a|b` take the first alternative. A placeholder (`<slug>`,
//!    `<task>`, `<n>`, `<file>`, `<name>`, `<kind>`, `<job>`), `U-###`, `C-###`
//!    and `Q-###` become a valid sample value; `<command>` in the command
//!    position stands for any command, so the line is skipped. An unknown
//!    placeholder becomes `1`.
//! 5. The words are parsed with `Cli::try_parse_from`. A line that asks for
//!    help or the version parses, and so does a command named alone, without
//!    its required arguments (`vitrify stamp` in prose): what must exist is
//!    every command and flag the line names. A literal brief name must be one
//!    of the briefs.

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use clap::{CommandFactory, Parser, error::ErrorKind};
use vitrify_cli::cli::Cli;
use vitrify_core::content::{self, BRIEFS, Schema};

/// One invocation found in some text.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    line: usize,
    text: String,
}

/// Where the text of an invocation comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Markdown,
    Help,
}

fn extract(text: &str, kind: Kind) -> Vec<Found> {
    let mut found = Vec::new();
    let mut fenced = false;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        let mut push = |s: &str| {
            found.push(Found {
                line: i + 1,
                text: s.trim().to_string(),
            })
        };
        if fenced || kind == Kind::Help {
            let line = line
                .strip_prefix("$ ")
                .unwrap_or(line)
                .trim_start_matches("nohup ");
            if line.starts_with("vitrify ") {
                push(line);
            }
        }
        if !fenced {
            // odd segments between backticks are code spans
            for span in line.split('`').skip(1).step_by(2) {
                let span = span.trim();
                if span.starts_with("vitrify ") {
                    push(span);
                }
            }
        }
    }
    found
}

/// `s` without its `[…]` groups.
fn drop_optional(s: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

const STOPS: [&str; 10] = ["|", "||", ">", ">>", "2>", "<", "&&", "&", ";", "·"];

/// A valid value for the placeholder `name`.
fn sample(name: &str) -> &'static str {
    match name {
        "slug" => "calc",
        "name" => "parser",
        "task" => "author",
        "n" => "1",
        "file" => "out.txt",
        "kind" => "sdd",
        "job" => "run-20261127T101500Z-p4242",
        _ => "1",
    }
}

/// The words of an invocation with placeholders filled, or `None` when the
/// line is not an invocation (a version line, or one for "any command").
fn argv(candidate: &str) -> Option<Vec<String>> {
    let cleaned = drop_optional(candidate)
        .replace('…', " ")
        .replace("...", " ");
    let mut words: Vec<String> = Vec::new();
    // a double-quoted argument is one word, as a shell reads it
    let mut quoted: Option<String> = None;
    for word in cleaned.split_whitespace() {
        if let Some(open) = quoted.as_mut() {
            open.push(' ');
            open.push_str(word);
            if word.ends_with('"') {
                let text = quoted.take().unwrap_or_default();
                words.push(text.trim_matches('"').to_string());
            }
            continue;
        }
        if STOPS.contains(&word) || word.starts_with('#') || ["→", "—"].contains(&word) {
            break;
        }
        if word.starts_with('"') && !(word.len() > 1 && word.ends_with('"')) {
            quoted = Some(word.to_string());
            continue;
        }
        words.push(word.trim_matches('"').to_string());
    }
    if let Some(last) = words.last_mut() {
        *last = last.trim_end_matches([',', '.', ':', ')']).to_string();
    }
    if words
        .get(1)
        .is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    if words.get(1).is_some_and(|w| w == "<command>") {
        return None;
    }
    Some(words.iter().map(|w| fill(w)).collect())
}

/// One word with its alternatives and placeholders resolved.
fn fill(word: &str) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let inner = &rest[open + 1..open + close];
        match inner.split_once('|') {
            Some((first, _)) => out.push_str(first),
            None => out.push_str(sample(inner)),
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    let out = out.split('|').next().unwrap_or("").to_string();
    out.replace("U-###", "U-001")
        .replace("C-###", "C-001")
        .replace("Q-###", "Q-001")
}

/// Why `candidate` does not parse, or `None` when it does.
fn problem(candidate: &str) -> Option<String> {
    let mut words = argv(candidate)?;
    words.retain(|w| !w.is_empty());
    // a literal brief name is one of the briefs
    if words.get(1).is_some_and(|w| w == "brief")
        && let Some(task) = words.get(2)
        && !task.starts_with('-')
        && !candidate.contains("<task>")
        && content::brief(task).is_none()
    {
        return Some(format!("`{task}` is not a brief"));
    }
    match Cli::try_parse_from(&words) {
        Ok(_) => None,
        Err(e) => match e.kind() {
            ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => None,
            ErrorKind::MissingRequiredArgument if words.len() == 2 => None,
            _ => Some(e.to_string().lines().next().unwrap_or("").to_string()),
        },
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every Markdown file under `dir`, recursively.
fn markdown_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            markdown_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

/// Every text whose invocations are checked: `(name, text, kind)`.
fn sources() -> Vec<(String, String, Kind)> {
    let mut all: Vec<(String, String, Kind)> = content::assets()
        .into_iter()
        .map(|a| (a.path.to_string(), a.body.to_string(), Kind::Markdown))
        .collect();
    let root = repo_root();
    let mut files = vec![root.join("README.md")];
    markdown_under(&root.join("docs"), &mut files);
    if let Ok(crates) = std::fs::read_dir(root.join("crates")) {
        let mut crates: Vec<_> = crates.flatten().map(|e| e.path()).collect();
        crates.sort();
        files.extend(crates.into_iter().map(|c| c.join("README.md")));
    }
    for file in files {
        if let Ok(text) = std::fs::read_to_string(&file) {
            let name = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace("/../", "/");
            all.push((name, text, Kind::Markdown));
        }
    }
    let mut cmd = Cli::command();
    cmd.build();
    all.push((
        "vitrify --help".into(),
        cmd.render_help().to_string(),
        Kind::Help,
    ));
    let names: Vec<String> = cmd
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .collect();
    for name in names.into_iter().filter(|n| n != "help") {
        let help = cmd
            .find_subcommand_mut(&name)
            .map(|c| c.render_long_help().to_string())
            .unwrap_or_default();
        all.push((format!("vitrify {name} --help"), help, Kind::Help));
    }
    all
}

#[test]
fn every_vitrify_invocation_in_the_briefs_schemas_docs_and_help_parses() {
    let mut checked = 0;
    let mut failures = Vec::new();
    for (name, text, kind) in sources() {
        for found in extract(&text, kind) {
            checked += 1;
            if let Some(why) = problem(&found.text) {
                failures.push(format!("{name}:{}: `{}`: {why}", found.line, found.text));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {checked} invocations do not parse:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(checked >= 60, "only {checked} invocations were found");
}

#[test]
fn the_briefs_and_schemas_name_every_command_they_teach() {
    // the extraction must reach the commands the procedures are built on
    let mut seen = std::collections::BTreeSet::new();
    for (name, text, kind) in sources() {
        if !name.starts_with("briefs/") && !name.starts_with("schemas/") {
            continue;
        }
        for found in extract(&text, kind) {
            if let Some(words) = argv(&found.text)
                && let Some(cmd) = words.get(1)
            {
                seen.insert(cmd.clone());
            }
        }
    }
    for cmd in [
        "brief", "init", "lint", "new", "plan", "probe", "run", "schema", "stamp", "status",
    ] {
        assert!(
            seen.contains(cmd),
            "no brief or schema names `vitrify {cmd}`: {seen:?}"
        );
    }
}

#[test]
fn the_extraction_finds_spans_and_fenced_lines_and_skips_the_rest() {
    let doc = "\
Run `vitrify plan --json` first, then `vitrify status --follow`.
A version `vitrify 0.11.0 — build`, a crate `vitrify-cli`, a path `~/.vitrify/x`.

```sh
$ vitrify lint --json | jq .
nohup vitrify run &
vitrify new unit <name> --sdd <slug>   # a comment
cargo install vitrify-cli
```
vitrify run outside a block or a span is prose.
";
    let found: Vec<(usize, String)> = extract(doc, Kind::Markdown)
        .into_iter()
        .map(|f| (f.line, f.text))
        .collect();
    assert_eq!(
        found,
        [
            (1, "vitrify plan --json".to_string()),
            (1, "vitrify status --follow".to_string()),
            (2, "vitrify 0.11.0 — build".to_string()),
            (5, "vitrify lint --json | jq .".to_string()),
            (6, "vitrify run &".to_string()),
            (
                7,
                "vitrify new unit <name> --sdd <slug>   # a comment".to_string()
            ),
        ]
    );
    // help texts have no fences
    let help = "Examples:\n  vitrify plan\nProcedure (read it whole): vitrify brief run\n";
    assert_eq!(
        extract(help, Kind::Help),
        [Found {
            line: 2,
            text: "vitrify plan".into()
        }]
    );
}

#[test]
fn placeholders_become_valid_values() {
    let words = |s: &str| argv(s).unwrap();
    assert_eq!(
        words("vitrify new unit <name> --sdd <slug>"),
        ["vitrify", "new", "unit", "parser", "--sdd", "calc"]
    );
    assert_eq!(
        words("vitrify stamp <slug>:U-### <slug>:U-###…"),
        ["vitrify", "stamp", "calc:U-001", "calc:U-001"]
    );
    assert_eq!(
        words("vitrify brief <task> [--part <n>]"),
        ["vitrify", "brief", "author"]
    );
    assert_eq!(
        words("vitrify new <tdd|sdd|unit|contract> <name>"),
        ["vitrify", "new", "tdd", "parser"]
    );
    assert_eq!(
        words("vitrify brief <task> > <file>."),
        ["vitrify", "brief", "author"]
    );
    assert_eq!(
        words("vitrify schema sdd|tdd"),
        ["vitrify", "schema", "sdd"]
    );
    assert!(argv("vitrify <command> --help").is_none());
    assert!(argv("vitrify 0.11.0 — build").is_none());
}

#[test]
fn an_invocation_that_does_not_parse_is_reported() {
    for ok in [
        "vitrify brief",
        "vitrify brief author --part 2",
        "vitrify brief <task>",
        "vitrify schema tdd --part <n>",
        "vitrify new contract <name> --sdd <slug>",
        "vitrify stamp --sdd <slug>",
        "vitrify stamp <slug>:U-###",
        "vitrify stamp",
        "vitrify new",
        "vitrify status --follow --json",
        "vitrify run",
        "vitrify probe -y",
        "vitrify lint --help",
        "vitrify help run",
        "vitrify plan --json | jq .",
    ] {
        assert_eq!(problem(ok), None, "{ok}");
    }
    for bad in [
        "vitrify frobnicate",
        "vitrify plan --jsn",
        "vitrify run --sdd <slug>",
        "vitrify new widget <name>",
        "vitrify stamp <slug>:U-### --sdd <slug>",
        "vitrify brief onboard",
        "vitrify new unit <name> --sdd",
        "vitrify schema unit",
        "vitrify status --tail 1",
    ] {
        assert!(problem(bad).is_some(), "{bad} parsed");
    }
}

// ---------------------------------------------------------------- frames

/// The binary, with a home `vitrify init` has set up.
fn vitrify(home: &tempfile::TempDir) -> Command {
    std::fs::write(
        home.path().join("config.toml"),
        vitrify_cli::config::DEFAULT_CONFIG,
    )
    .unwrap();
    let mut cmd = Command::cargo_bin("vitrify").unwrap();
    cmd.env("VITRIFY_HOME", home.path());
    cmd
}

fn printed(home: &tempfile::TempDir, args: &[&str]) -> String {
    let out = vitrify(home).args(args).assert().success();
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

/// Checks the frame of every part of `command`, printed by `args`.
fn check_frames(home: &tempfile::TempDir, command: &str, args: &[&str]) {
    let first = printed(home, args);
    let total: usize = first
        .lines()
        .next()
        .and_then(|l| l.split(" — part 1 of ").nth(1))
        .map_or(1, |rest| rest.split(',').next().unwrap().parse().unwrap());
    for k in 1..=total {
        let mut part_args = args.to_vec();
        let k_text = k.to_string();
        if total > 1 {
            part_args.extend(["--part", &k_text]);
        }
        let out = printed(home, &part_args);
        let lines: Vec<&str> = out.lines().collect();
        let n = lines.len();
        let what = format!("{command} part {k} of {total}");
        assert!(out.ends_with('\n'), "{what}");
        assert!(
            out.len() <= 10 * 1024 && n <= 250,
            "{what}: {} bytes, {n} lines",
            out.len()
        );
        let first = lines[0];
        let last = lines[n - 1];
        assert!(first.starts_with(command), "{what}: {first}");
        assert!(
            first.contains(&format!("{n} lines, {} bytes;", out.len())),
            "{what}: {first} for {n} lines, {} bytes",
            out.len()
        );
        assert!(
            first.ends_with(&format!("ends with \"{last}\"")),
            "{what}: {first} / {last}"
        );
        assert!(last.contains(&format!("({n} lines)")), "{what}: {last}");
        if total == 1 {
            assert_eq!(last, format!("— end of {command} ({n} lines) —"), "{what}");
        } else {
            assert!(
                first.contains(&format!("part {k} of {total}")),
                "{what}: {first}"
            );
            let tail = if k < total {
                format!("next: {command} --part {} —", k + 1)
            } else {
                "the last part —".to_string()
            };
            assert!(last.ends_with(&tail), "{what}: {last}");
        }
    }
}

#[test]
fn every_brief_schema_and_the_index_print_consistent_first_and_last_lines() {
    let home = tempfile::tempdir().unwrap();
    check_frames(&home, "vitrify brief", &["brief"]);
    for b in &BRIEFS {
        check_frames(
            &home,
            &format!("vitrify brief {}", b.task),
            &["brief", b.task],
        );
    }
    for schema in [Schema::Sdd, Schema::Tdd] {
        check_frames(
            &home,
            &format!("vitrify schema {}", schema.name()),
            &["schema", schema.name()],
        );
    }
}
