//! The registry of embedded assets and the paged frame: budgets, the frame's
//! first and last lines against the real output, and the split at `##`
//! headings. None of it depends on the words of an asset, only on its size and
//! shape.

use vitrify_core::content::{
    self, BRIEFS, BriefFlags, ContentError, MAX_BYTES, MAX_LINES, SETTING_KEYS, Schema, Settings,
    Template, TemplateVars,
};

fn settings() -> Settings {
    SETTING_KEYS
        .iter()
        .map(|k| (k.to_string(), format!("<{k}>")))
        .collect()
}

fn approval_settings(approval: &str) -> Settings {
    let mut settings = settings();
    settings.insert("authoring.approval".into(), approval.into());
    settings
}

/// The variant blocks (lean, every tool), the slots, then the setting
/// values, as the renderers do.
fn filled(body: &str, settings: &Settings) -> String {
    filled_as(body, settings, &BriefFlags::printed(false))
}

fn filled_as(body: &str, settings: &Settings, flags: &BriefFlags) -> String {
    let body = content::fill_blocks(body, flags);
    content::fill_settings(&content::fill_slots(&body, settings), settings)
}

/// Every printed document of the registry: `(command, filled body)`.
fn documents() -> Vec<(String, String)> {
    documents_with(&settings())
}

fn documents_with(settings: &Settings) -> Vec<(String, String)> {
    let mut docs = vec![("vitrify brief".to_string(), content::index_body())];
    for b in &BRIEFS {
        docs.push((
            format!("vitrify brief {}", b.task),
            filled(b.asset.body, settings),
        ));
        if ["generate", "repair"].contains(&b.task) {
            docs.push((
                format!("vitrify brief {} --variant strict", b.task),
                filled_as(b.asset.body, settings, &BriefFlags::printed(true)),
            ));
        }
    }
    for s in [Schema::Sdd, Schema::Tdd] {
        docs.push((
            format!("vitrify schema {}", s.name()),
            filled(s.asset().body, settings),
        ));
    }
    docs
}

fn documents_in_both_modes() -> Vec<(String, String)> {
    let mut docs = documents();
    docs.extend(documents_with(&approval_settings("agent")));
    docs
}

/// Every part of one document, as printed.
fn printed_parts(command: &str, body: &str) -> Vec<String> {
    let total = content::part_count(command, body);
    (1..=total)
        .map(|k| content::render(command, body, Some(k)).unwrap())
        .collect()
}

/// A part's own text: between the frame's header and its end line.
fn part_body(out: &str) -> &str {
    let start = out.find("\n\n").unwrap() + 2;
    let end = out.rfind("\n\n").unwrap();
    &out[start..end]
}

fn doc(sections: usize, lines_each: usize) -> String {
    let mut out = String::from("# Title\n\nIntro text.\n");
    for i in 1..=sections {
        out.push_str(&format!("\n## {i}. Section {i}\n\n"));
        for j in 0..lines_each {
            out.push_str(&format!(
                "line {j} of section {i}, padded to a fair length.\n"
            ));
        }
    }
    out
}

#[test]
fn the_registry_holds_two_schemas_five_briefs_and_five_templates() {
    let assets = content::assets();
    assert_eq!(assets.len(), 12);
    let mut paths: Vec<&str> = assets.iter().map(|a| a.path).collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), 12, "every asset has its own path");
    assert!(assets.iter().all(|a| !a.body.trim().is_empty()));
    let tasks: Vec<&str> = BRIEFS.iter().map(|b| b.task).collect();
    assert_eq!(tasks, ["author", "change", "run", "generate", "repair"]);
    for b in &BRIEFS {
        assert_eq!(content::brief(b.task).unwrap().task, b.task);
    }
    assert!(content::brief("onboard").is_none());
}

#[test]
fn briefs_and_schemas_hold_a_body_starting_with_a_title_line() {
    for b in &BRIEFS {
        assert!(b.asset.body.starts_with("# "), "{}", b.asset.path);
    }
    for s in [Schema::Sdd, Schema::Tdd] {
        assert!(s.asset().body.starts_with("# "), "{}", s.asset().path);
    }
}

#[test]
fn every_brief_and_schema_is_within_its_budget() {
    let kib = |n: usize| n * 1024;
    // a session brief precedes the evidence: each variant, with every
    // tool's text, stays small
    for task in ["generate", "repair"] {
        let body = content::brief(task).unwrap().asset.body;
        for strict in [false, true] {
            let text = filled_as(body, &settings(), &BriefFlags::printed(strict));
            assert!(
                text.len() <= kib(5),
                "{task} (strict {strict}): {} bytes, budget {}",
                text.len(),
                kib(5)
            );
        }
    }
    for (command, body) in documents_in_both_modes() {
        let parts = content::part_count(&command, &body);
        let max_parts = match command.as_str() {
            "vitrify brief author" => 2,
            "vitrify schema sdd" => 4,
            "vitrify schema tdd" => 2,
            _ => 1,
        };
        assert!(
            parts <= max_parts,
            "{command}: {parts} parts, budget {max_parts}"
        );
    }
    // 4.0 adds the unit regions, `check`, leads and handoff to 3.0's 25 KiB
    assert!(Schema::Sdd.asset().body.len() <= kib(26));
    assert!(Schema::Tdd.asset().body.len() <= kib(10));
}

#[test]
fn every_printed_part_stays_within_10_kib_and_250_lines() {
    for (command, body) in documents_in_both_modes() {
        for (i, out) in printed_parts(&command, &body).iter().enumerate() {
            assert!(
                out.len() <= MAX_BYTES,
                "{command} part {}: {} bytes",
                i + 1,
                out.len()
            );
            assert!(
                out.lines().count() <= MAX_LINES,
                "{command} part {}: {} lines",
                i + 1,
                out.lines().count()
            );
        }
    }
}

#[test]
fn the_first_line_and_the_end_line_state_the_real_length_and_last_line() {
    for (command, body) in documents_in_both_modes() {
        let parts = printed_parts(&command, &body);
        let total = parts.len();
        for (i, out) in parts.iter().enumerate() {
            let k = i + 1;
            assert!(out.ends_with('\n'));
            let lines: Vec<&str> = out.lines().collect();
            let n = lines.len();
            let first = lines[0];
            let last = lines[n - 1];
            assert!(
                first.starts_with(&command),
                "{command} part {k}: first line {first}"
            );
            assert!(
                first.contains(&format!("{n} lines, {} bytes;", out.len())),
                "{command} part {k}: {first} for {n} lines, {} bytes",
                out.len()
            );
            assert!(
                first.ends_with(&format!("ends with \"{last}\"")),
                "{command} part {k}: {first}"
            );
            assert!(last.starts_with("— end of "), "{last}");
            assert!(last.contains(&format!("({n} lines)")), "{last}");
            if total > 1 {
                assert!(first.contains(&format!("part {k} of {total}")), "{first}");
                if k < total {
                    assert!(
                        last.ends_with(&format!("next: {command} --part {} —", k + 1)),
                        "{last}"
                    );
                } else {
                    assert!(last.ends_with("the last part —"), "{last}");
                }
            }
        }
    }
}

#[test]
fn a_short_document_prints_whole_and_has_no_other_part() {
    let out = content::render("vitrify brief x", "# X\n\nBody.\n", None).unwrap();
    let n = out.lines().count();
    assert_eq!(
        out.lines().last().unwrap(),
        format!("— end of vitrify brief x ({n} lines) —")
    );
    assert!(out.contains("run `vitrify brief x > <file>`"));
    assert!(out.contains("\n\n# X\n\nBody.\n\n"));
    assert_eq!(
        out,
        content::render("vitrify brief x", "# X\n\nBody.\n", Some(1)).unwrap()
    );
    let err = content::render("vitrify brief x", "# X\n", Some(2)).unwrap_err();
    assert_eq!(
        err,
        ContentError::NoSuchPart {
            command: "vitrify brief x".into(),
            part: 2,
            total: 1
        }
    );
    assert_eq!(err.fix(), "vitrify brief x");
}

#[test]
fn the_byte_count_in_the_first_line_holds_at_every_digit_boundary() {
    for fill in 0..40 {
        let body = format!("# T\n\n{}", "x".repeat(9_970 + fill));
        let out = content::render("vitrify brief x", &body, None).unwrap();
        let first = out.lines().next().unwrap();
        assert!(
            first.contains(&format!("{} bytes;", out.len())),
            "{} bytes: {first}",
            out.len()
        );
    }
}

#[test]
fn a_long_document_prints_in_parts_cut_at_headings_that_name_the_next() {
    let body = doc(12, 30);
    let command = "vitrify schema sdd";
    let total = content::part_count(command, &body);
    assert!(total > 1);
    assert_eq!(
        content::render(command, &body, None).unwrap(),
        content::render(command, &body, Some(1)).unwrap()
    );
    let parts = printed_parts(command, &body);
    let mut joined = String::new();
    for (i, out) in parts.iter().enumerate() {
        for p in 1..=total {
            assert!(out.contains(&format!("`{command} --part {p}`")));
        }
        let text = part_body(out);
        // every part but the first starts at a `##` heading
        if i > 0 {
            assert!(text.starts_with("## "), "part {}: {}", i + 1, &text[..40]);
        }
        joined.push_str(text);
        joined.push('\n');
    }
    // nothing lost, nothing repeated, in order
    let kept = |s: &str| -> Vec<String> {
        s.lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect()
    };
    assert_eq!(kept(&joined), kept(&body));
    for k in [0, total + 1] {
        let err = content::render(command, &body, Some(k)).unwrap_err();
        assert_eq!(err.fix(), format!("{command} --part 1"));
        assert!(
            err.to_string()
                .contains(&format!("prints in {total} parts"))
        );
    }
}

#[test]
fn a_heading_inside_a_fenced_block_does_not_start_a_part() {
    let mut body = doc(8, 28);
    body = body.replace(
        "## 4. Section 4\n\n",
        "## 4. Section 4\n\n```\n## Not a heading\n```\n\n",
    );
    for out in printed_parts("vitrify schema sdd", &body).iter().skip(1) {
        assert!(part_body(out).starts_with("## "));
        assert!(!part_body(out).starts_with("## Not a heading"));
    }
}

#[test]
fn a_section_too_long_for_a_part_is_cut_at_its_subheadings_and_paragraphs() {
    let mut body = String::from("# T\n\n## Big\n\n");
    for i in 0..4 {
        body.push_str(&format!("### Sub {i}\n\n"));
        for j in 0..60 {
            body.push_str(&format!("sub {i} line {j}, padded to a fair length.\n"));
        }
        body.push('\n');
    }
    body.push_str("## Flat\n\n");
    for j in 0..400 {
        body.push_str(&format!("flat paragraph {j}, padded to a fair length.\n\n"));
    }
    let command = "vitrify brief x";
    let parts = printed_parts(command, &body);
    assert!(parts.len() > 3);
    for out in &parts {
        assert!(out.len() <= MAX_BYTES && out.lines().count() <= MAX_LINES);
    }
}

#[test]
fn the_index_names_every_brief_with_who_reads_it_and_when() {
    let index = content::render_index(None).unwrap();
    for b in &BRIEFS {
        let row = index
            .lines()
            .find(|l| l.starts_with(&format!("| `{}` |", b.task)))
            .unwrap_or_else(|| panic!("no row for {}", b.task));
        assert!(row.contains(b.reader) && row.contains(b.when), "{row}");
    }
    assert!(index.contains("vitrify schema"));
    assert!(content::render_index(Some(2)).is_err());
}

#[test]
fn the_index_names_every_document_that_prints_in_parts_with_its_count() {
    let index = content::index_body();
    let line = index
        .lines()
        .find(|l| l.starts_with("Printed in parts:"))
        .expect("the index names what prints in parts");
    for settings in [settings(), approval_settings("agent")] {
        for (command, body) in documents_with(&settings).into_iter().skip(1) {
            let n = content::part_count(&command, &body);
            let named = format!("`{command}` ({n} parts)");
            assert_eq!(line.contains(&named), n > 1, "{command}: {n} parts; {line}");
        }
    }
}

#[test]
fn render_brief_and_render_schema_fill_settings_and_name_what_is_unknown() {
    let settings = settings();
    for b in &BRIEFS {
        let out = content::render_brief(b.task, None, &settings, &BriefFlags::default()).unwrap();
        assert!(out.starts_with(&format!("vitrify brief {} —", b.task)));
    }
    for s in [Schema::Sdd, Schema::Tdd] {
        let out = content::render_schema(s, None, &settings).unwrap();
        assert!(out.starts_with(&format!("vitrify schema {} —", s.name())));
    }
    let err =
        content::render_brief("onboard", None, &settings, &BriefFlags::default()).unwrap_err();
    assert_eq!(err.fix(), "vitrify brief");
    assert!(err.to_string().contains("onboard"));
}

#[test]
fn author_change_and_tdd_render_human_and_agent_sign_off() {
    let human = approval_settings("human");
    let agent = approval_settings("agent");

    for task in ["author", "change"] {
        let command = format!("vitrify brief {task}");
        let body = content::brief(task).unwrap().asset.body;
        let h = printed_parts(&command, &filled(body, &human)).join("\n");
        let a = printed_parts(&command, &filled(body, &agent)).join("\n");
        for out in [&h, &a] {
            assert!(!out.contains("{{approval:"), "{task}: {out}");
        }
        assert!(
            h.contains("Set `status: Approved` only when the human says it is approved."),
            "{task}: {h}"
        );
        assert!(
            a.contains(
                "Set `status: Approved` yourself once the TDD meets every readiness criterion"
            ),
            "{task}: {a}"
        );
        assert!(
            !a.contains("only when the human says it is approved"),
            "{a}"
        );
        if task == "author" {
            assert!(
                h.contains("What stays with the human: approval of the TDD;"),
                "{h}"
            );
            assert!(!a.contains("approval of the TDD;"), "{a}");
            assert!(
                a.contains("What stays with the human: every design decision"),
                "{a}"
            );
        } else {
            assert!(
                h.contains("What stays with the human: the TDD's approval;"),
                "{h}"
            );
            assert!(!a.contains("the TDD's approval;"), "{a}");
        }
    }

    let body = Schema::Tdd.asset().body;
    let h = printed_parts("vitrify schema tdd", &filled(body, &human)).join("\n");
    let a = printed_parts("vitrify schema tdd", &filled(body, &agent)).join("\n");
    for out in [&h, &a] {
        assert!(!out.contains("{{approval:"), "{out}");
    }
    assert!(h.contains("revisions the human approves"), "{h}");
    assert!(
        h.contains("Only the human who owns the design sets `Approved`."),
        "{h}"
    );
    assert!(h.contains("Approved again by the human."), "{h}");
    assert!(a.contains("revisions the agent approves"), "{a}");
    assert!(
        a.contains("With `authoring.approval = \"agent\"`, the agent sets `status: Approved`"),
        "{a}"
    );
    assert!(a.contains("Approved again by the agent"), "{a}");
    assert!(!a.contains("Only the human who owns the design"), "{a}");
}

#[test]
fn every_setting_placeholder_of_an_asset_is_filled_when_it_prints() {
    let settings = settings();
    let mut all: Vec<(String, &str)> = BRIEFS
        .iter()
        .map(|b| (b.asset.path.to_string(), b.asset.body))
        .collect();
    for s in [Schema::Sdd, Schema::Tdd] {
        all.push((s.asset().path.to_string(), s.asset().body));
    }
    for (path, body) in all {
        let filled = filled(body, &settings);
        assert!(
            !filled.contains("{{approval:"),
            "{path}: slot left unfilled"
        );
        for key in SETTING_KEYS {
            assert!(!filled.contains(&format!("{{{{{key}}}}}")), "{path}: {key}");
        }
        // what is left in braces is no placeholder a setting should have filled
        for piece in filled.split("{{").skip(1) {
            let Some((name, _)) = piece.split_once("}}") else {
                continue;
            };
            let keylike = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.');
            assert!(
                !keylike || ["slug", "title", "id", "tdd_path", "date"].contains(&name),
                "{path}: unfilled placeholder {{{{{name}}}}}"
            );
        }
    }
}

#[test]
fn fill_settings_replaces_each_key_and_leaves_other_text_alone() {
    let mut settings = Settings::new();
    settings.insert("run.workers".into(), "20".into());
    settings.insert("mainline".into(), String::new());
    let out = content::fill_settings(
        "{{run.workers}} sessions, {{run.workers}} again, on `{{mainline}}`, {{run.jobs}}, {{slug}}",
        &settings,
    );
    assert_eq!(out, "20 sessions, 20 again, on ``, {{run.jobs}}, {{slug}}");
}

#[test]
fn templates_fill_their_five_placeholders() {
    let vars = TemplateVars {
        slug: "calc",
        title: "Calc",
        id: "U-004",
        tdd_path: "../../docs/tdd/calc.md",
        date: "2026-11-27",
    };
    let out = content::fill_template(
        "{{slug}}|{{title}}|{{id}}|{{tdd_path}}|{{date}}|{{slug}}",
        &vars,
    );
    assert_eq!(
        out,
        "calc|Calc|U-004|../../docs/tdd/calc.md|2026-11-27|calc"
    );
    for t in Template::ALL {
        let filled = content::fill_template(t.asset().body, &vars);
        assert!(!filled.contains("{{"), "{}: {filled}", t.asset().path);
    }
}

#[test]
fn variant_blocks_keep_the_text_of_the_flags_that_are_on() {
    let body = "a\n{{#lean}}\nlean\n{{/lean}}\n{{#strict}}\nstrict\n{{/strict}}\n{{#check}}\ncheck\n{{#agents}}\nagents\n{{/agents}}\n{{/check}}\n{{^check}}\nno check\n{{/check}}\nz\n";
    let lean = BriefFlags {
        strict: false,
        check: true,
        agents: false,
    };
    assert_eq!(content::fill_blocks(body, &lean), "a\nlean\ncheck\nz\n");
    let strict = BriefFlags {
        strict: true,
        check: false,
        agents: true,
    };
    assert_eq!(
        content::fill_blocks(body, &strict),
        "a\nstrict\nno check\nz\n",
        "a block inside a dropped one is dropped"
    );
    assert_eq!(
        content::fill_blocks(body, &BriefFlags::printed(false)),
        "a\nlean\ncheck\nagents\nz\n"
    );
    // text that only looks like a block is kept
    let other = "{{#other}}\n{{slug}}\n";
    assert_eq!(content::fill_blocks(other, &lean), other);
}

#[test]
fn every_session_brief_block_is_closed_and_none_survives_filling() {
    for task in ["generate", "repair"] {
        let body = content::brief(task).unwrap().asset.body;
        for strict in [false, true] {
            for check in [false, true] {
                for agents in [false, true] {
                    let flags = BriefFlags {
                        strict,
                        check,
                        agents,
                    };
                    let text = content::fill_blocks(body, &flags);
                    for tag in ["{{#", "{{^", "{{/"] {
                        assert!(!text.contains(tag), "{task} {flags:?}: {tag}");
                    }
                }
            }
        }
    }
}

/// `text` without its fenced blocks and code spans.
fn prose(text: &str) -> String {
    let mut out = String::new();
    let mut fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let mut in_code = false;
        for c in line.chars() {
            if c == '`' {
                in_code = !in_code;
            } else if !in_code {
                out.push(c);
            }
        }
        out.push('\n');
    }
    out
}

#[test]
fn briefs_and_schemas_carry_no_bold_and_no_shouting() {
    let mut docs: Vec<(&str, &str)> = BRIEFS.iter().map(|b| (b.task, b.asset.body)).collect();
    docs.push(("sdd schema", Schema::Sdd.asset().body));
    docs.push(("tdd schema", Schema::Tdd.asset().body));
    for (name, body) in docs {
        let text = prose(body);
        assert!(
            !text.contains("**"),
            "{name}: bold outside a fenced example"
        );
        // quoted text may cite such a word
        let unquoted: String = text.split('"').step_by(2).collect::<Vec<_>>().join(" ");
        for word in ["IMPORTANT", "MUST", "CRITICAL"] {
            assert!(
                !unquoted
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .any(|w| w == word),
                "{name}: {word}"
            );
        }
    }
}
