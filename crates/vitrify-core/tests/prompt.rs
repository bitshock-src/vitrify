//! Filling the three session briefs, the marker line, and parsing session
//! reports and judge verdicts. The checks hold for any text of the briefs
//! within their budgets.

use vitrify_core::prompt::{
    self, Action, Failure, FileChange, JudgePrompt, JudgeUnit, Marker, Outcome, ParseError,
    ReadingPart, RepairPrompt, Role, RunnableCommand, Todo, UnitPrompt,
};

fn unit() -> UnitPrompt {
    UnitPrompt {
        slug: "calc".into(),
        unit: "U-004".into(),
        title: "Streaming record parser".into(),
        sdd_title: "Calculator Core".into(),
        owns: vec![
            "src/calc/parser.ts".into(),
            "tests/calc/parser.test.ts".into(),
        ],
        reading_set: vec![
            ReadingPart {
                path: "specs/calc/sdd.md".into(),
                text: "## Ground Rules\n\nRule one.\n".into(),
            },
            ReadingPart {
                path: "specs/calc/units/U-004-parser.md".into(),
                text: "## Requirements\n\n- **U-004.R1** — …\n".into(),
            },
            ReadingPart {
                path: "specs/calc/contracts/C-002-stream.md".into(),
                text: "# C-002 — Stream\n".into(),
            },
        ],
        tests: vec!["tests/calc/acceptance/test_cart.py".into()],
        changes: vec![],
    }
}

fn failure(step: &str, tail: &str) -> Failure {
    Failure {
        step: step.into(),
        command: "npm test -- parser.edge".into(),
        status: Some(1),
        output_tail: tail.into(),
    }
}

fn repair() -> RepairPrompt {
    RepairPrompt {
        unit: unit(),
        failures: vec![failure("row R1", "expected 3, got 4")],
        dropped: vec!["README.md".into()],
        hint: Some("look at the length check".into()),
        commands: vec![
            RunnableCommand {
                label: "Bootstrap".into(),
                command: "npm ci".into(),
            },
            RunnableCommand {
                label: "Failing".into(),
                command: "npm test -- parser.edge".into(),
            },
        ],
    }
}

fn judge() -> JudgePrompt {
    JudgePrompt {
        slug: "calc".into(),
        sdd_title: "Calculator Core".into(),
        failures: vec![failure("test", "Error: cannot find module './util'")],
        units: vec![
            JudgeUnit {
                slug: "calc".into(),
                unit: "U-004".into(),
                title: "Parser".into(),
                owns: vec!["src/calc/parser.ts".into()],
                attempts: 2,
            },
            JudgeUnit {
                slug: "api".into(),
                unit: "U-002".into(),
                title: "Handler".into(),
                owns: vec!["src/api/**".into(), "tests/api/h.test.ts".into()],
                attempts: 0,
            },
        ],
    }
}

/// The prompt up to (not including) the line `heading`.
fn before<'a>(prompt: &'a str, heading: &str) -> &'a str {
    let at = prompt
        .find(&format!("\n{heading}\n"))
        .unwrap_or_else(|| panic!("no {heading} in the prompt"));
    &prompt[..at + 1]
}

#[test]
fn the_first_line_of_every_prompt_is_its_marker() {
    let g = prompt::generate_prompt(&unit());
    assert_eq!(g.lines().next().unwrap(), "vitrify generate calc:U-004");
    let r = prompt::repair_prompt(&repair());
    assert_eq!(r.lines().next().unwrap(), "vitrify repair calc:U-004");
    let j = prompt::judge_prompt(&judge());
    assert_eq!(j.lines().next().unwrap(), "vitrify judge calc");

    assert_eq!(
        prompt::parse_marker(&g),
        Some(Marker {
            role: Role::Generate,
            slug: "calc".into(),
            unit: Some("U-004".into())
        })
    );
    assert_eq!(prompt::parse_marker(&r).unwrap().role, Role::Repair);
    assert_eq!(
        prompt::parse_marker(&j),
        Some(Marker {
            role: Role::Judge,
            slug: "calc".into(),
            unit: None
        })
    );
    for bad in [
        "",
        "hello",
        "vitrify generate calc",
        "vitrify judge calc:U-004",
        "vitrify run x",
    ] {
        assert_eq!(prompt::parse_marker(bad), None, "{bad:?}");
    }
}

#[test]
fn a_generate_prompt_holds_the_brief_the_unit_and_the_whole_reading_set_inline() {
    let p = prompt::generate_prompt(&unit());
    assert!(p.contains("# Generate one unit"));
    for needle in [
        "calc:U-004 — Streaming record parser",
        "calc — Calculator Core",
        "`src/calc/parser.ts`, `tests/calc/parser.test.ts`",
        "`tests/calc/acceptance/test_cart.py`",
    ] {
        assert!(p.contains(needle), "missing {needle}");
    }
    // each part headed by its path, in order, with its text
    let mut at = p.find("## Reading set").unwrap();
    for part in &unit().reading_set {
        let head = format!("=== {} ===\n{}", part.path, part.text);
        let found = p[at..]
            .find(&head)
            .unwrap_or_else(|| panic!("part {} out of order or cut", part.path));
        at += found + head.len();
    }
    assert!(p[at..].contains("=== end of the reading set ==="));
    // the report is named last, after the long reading set
    let last = p.trim_end().lines().last().unwrap();
    assert!(last.contains("report") && last.contains("U-004"), "{last}");
    // a first generation shows no changes; the brief is not a pair of them
    assert!(!p.contains("\n## Changes\n"));
}

#[test]
fn a_regeneration_shows_the_diff_of_each_changed_file_before_the_reading_set() {
    let mut input = unit();
    input.changes = vec![
        FileChange {
            path: "specs/calc/contracts/C-002-stream.md".into(),
            diff: "@@ -1 +1 @@\n-old\n+new with ```fence```\n".into(),
        },
        FileChange {
            path: "specs/calc/units/U-004-parser.md".into(),
            diff: "@@ -3 +3 @@\n-a\n+b\n".into(),
        },
    ];
    let p = prompt::generate_prompt(&input);
    let changes = p.find("\n## Changes\n").unwrap();
    assert!(changes < p.find("\n## Reading set\n").unwrap());
    assert!(p.contains("### `specs/calc/contracts/C-002-stream.md`"));
    assert!(p.contains("+new with ```fence```"));
    assert!(
        p.contains("````diff\n"),
        "a fence longer than the text's own"
    );
    assert!(p.contains("### `specs/calc/units/U-004-parser.md`\n\n```diff\n@@ -3 +3 @@"));
}

#[test]
fn a_generate_prompt_without_pre_written_tests_says_so() {
    let mut input = unit();
    input.tests.clear();
    assert!(prompt::generate_prompt(&input).contains("- Pre-written tests: none"));
}

#[test]
fn a_repair_prompt_adds_the_failures_the_dropped_paths_the_hint_and_the_commands() {
    let p = prompt::repair_prompt(&repair());
    assert!(p.contains("# Repair one unit"));
    assert!(p.contains("=== specs/calc/sdd.md ===\n## Ground Rules"));
    let failures = p.find("\n## Failures\n").unwrap();
    assert!(p[failures..].contains("### row R1 — exit status 1"));
    assert!(p[failures..].contains("Command: `npm test -- parser.edge`"));
    assert!(p[failures..].contains("expected 3, got 4"));
    assert!(p.contains("- `README.md`"));
    assert!(p.contains("## The judge's hint\n\nlook at the length check"));
    assert!(p.contains("- Bootstrap: `npm ci`"));
    assert!(p.contains("- Failing: `npm test -- parser.edge`"));
    assert!(failures < p.find("\n## Reading set\n").unwrap());

    let mut bare = repair();
    bare.hint = None;
    bare.dropped.clear();
    bare.failures[0].status = None;
    let p = prompt::repair_prompt(&bare);
    assert!(!p.contains("## The judge's hint"));
    assert!(p.contains("None.\n"));
    assert!(p.contains("no exit status (killed or timed out)"));
}

#[test]
fn a_judge_prompt_holds_the_sdd_the_failing_steps_and_the_changed_units() {
    let p = prompt::judge_prompt(&judge());
    assert!(p.contains("# Judge a failing SDD"));
    assert!(p.contains("- SDD: calc — Calculator Core"));
    assert!(p.contains("### test — exit status 1"));
    assert!(p.contains("cannot find module './util'"));
    assert!(p.contains(
        "- `calc:U-004` — Parser — owns `src/calc/parser.ts` — repair attempts so far: 2"
    ));
    assert!(p.contains(
        "- `api:U-002` — Handler — owns `src/api/**`, `tests/api/h.test.ts` — repair attempts so far: 0"
    ));
}

#[test]
fn output_with_code_fences_cannot_close_its_own_fence() {
    let mut input = repair();
    input.failures[0].output_tail = "before\n```\nafter".into();
    let p = prompt::repair_prompt(&input);
    assert!(p.contains("````text\nbefore\n```\nafter\n````"));
}

#[test]
fn the_fixed_text_before_the_evidence_stays_within_the_briefs_budgets() {
    let g = prompt::generate_prompt(&unit());
    let fixed = before(&g, "## Reading set").len();
    assert!(
        fixed <= 4 * 1024,
        "generate: {fixed} bytes before the reading set"
    );

    let r = prompt::repair_prompt(&repair());
    let fixed = before(&r, "## Failures").len();
    assert!(
        fixed <= 4 * 1024,
        "repair: {fixed} bytes before the evidence"
    );

    let j = prompt::judge_prompt(&judge());
    let fixed = before(&j, "## Failing steps").len();
    assert!(
        fixed <= 3 * 1024,
        "judge: {fixed} bytes before the evidence"
    );
}

#[test]
fn the_three_session_briefs_hold_no_unfilled_placeholder() {
    for p in [
        prompt::generate_prompt(&unit()),
        prompt::repair_prompt(&repair()),
        prompt::judge_prompt(&judge()),
    ] {
        assert!(!p.contains("{{"), "{}", p.lines().next().unwrap());
    }
}

// ---- session reports ----

const DONE: &str =
    r#"{"unit":"U-004","outcome":"done","question":null,"notes":"wrote the parser"}"#;

#[test]
fn a_plain_report_parses() {
    let r = prompt::parse_report(DONE).unwrap();
    assert_eq!(r.unit, "U-004");
    assert_eq!(r.outcome, Outcome::Done);
    assert_eq!(r.question, None);
    assert_eq!(r.environment, None);
    assert_eq!(r.notes, "wrote the parser");
}

#[test]
fn a_report_in_a_code_fence_or_after_prose_parses() {
    let fenced = format!("All done.\n\n```json\n{DONE}\n```\n");
    assert_eq!(prompt::parse_report(&fenced).unwrap().unit, "U-004");
    let prose = format!("I changed {{nothing}} much, see `{{x}}`.\n{DONE}\nThanks!");
    assert_eq!(prompt::parse_report(&prose).unwrap().outcome, Outcome::Done);
    let crlf = format!("text\r\n{DONE}\r\n");
    assert!(prompt::parse_report(&crlf).is_ok());
}

#[test]
fn the_last_report_wins_over_an_example_earlier_in_the_reply() {
    let blocked =
        r#"{"unit":"U-004","outcome":"blocked","question":"Is it 3 or 4?","notes":"stopped"}"#;
    let reply = format!("The format is {DONE}.\nBut here:\n{blocked}");
    let r = prompt::parse_report(&reply).unwrap();
    assert_eq!(r.outcome, Outcome::Blocked);
    assert_eq!(r.question.as_deref(), Some("Is it 3 or 4?"));
    // an object after it that is no report does not replace it
    let reply = format!("{DONE}\nsee {{}}");
    assert_eq!(prompt::parse_report(&reply).unwrap().unit, "U-004");
}

#[test]
fn a_repair_reports_an_environment_cause_as_a_blocked_outcome() {
    let r = prompt::parse_report(
        r#"{"unit":"U-004","outcome":"blocked","question":null,"environment":"python3.12 is not installed","notes":"n"}"#,
    )
    .unwrap();
    assert_eq!(r.outcome, Outcome::Blocked);
    assert_eq!(r.question, None);
    assert_eq!(
        r.environment.as_deref(),
        Some("python3.12 is not installed")
    );
}

#[test]
fn a_malformed_report_has_a_typed_error() {
    use ParseError::*;
    let err = |s: &str| prompt::parse_report(s).unwrap_err();
    assert_eq!(err("no json here"), NoObject);
    assert_eq!(err(""), NoObject);
    assert_eq!(err("{\"unit\": \"U-004\", "), NoObject);
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done","notes":"x"}"#),
        MissingField("question".into())
    );
    assert_eq!(
        err(r#"{"outcome":"done","question":null,"notes":"x"}"#),
        MissingField("unit".into())
    );
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done","question":null}"#),
        MissingField("notes".into())
    );
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done","question":null,"notes":"x","extra":1}"#),
        UnknownField("extra".into())
    );
    assert!(matches!(
        err(r#"{"unit":4,"outcome":"done","question":null,"notes":"x"}"#),
        WrongType { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"calc:U-004","outcome":"done","question":null,"notes":"x"}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"built","question":null,"notes":"x"}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"done","question":"why?","notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"blocked","question":null,"notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"blocked","question":"q","environment":"e","notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"blocked","question":"  ","notes":"x"}"#),
        InvalidValue { .. }
    ));
    // every error says what to fix
    assert!(err(r#"{"outcome":"done"}"#).to_string().contains("unit"));
}

// ---- judge verdicts ----

const VERDICT: &str = r#"{"actions":[{"unit":"calc:U-004","do":"repair","hint":"check the length"},{"unit":"api:U-002","do":"block","question":"Is a refund in the original currency?"}],"environment":null}"#;

#[test]
fn a_plain_verdict_parses() {
    let v = prompt::parse_verdict(VERDICT).unwrap();
    assert_eq!(v.environment, None);
    assert_eq!(
        v.actions,
        vec![
            Action {
                unit: "calc:U-004".into(),
                todo: Todo::Repair {
                    hint: "check the length".into()
                }
            },
            Action {
                unit: "api:U-002".into(),
                todo: Todo::Block {
                    question: "Is a refund in the original currency?".into()
                }
            },
        ]
    );
    assert_eq!(v.actions[1].parts(), ("api", "U-002"));
}

#[test]
fn a_verdict_in_a_code_fence_or_after_prose_parses() {
    let reply =
        format!("The failure names calc's parser {{see above}}.\n\n```json\n{VERDICT}\n```\n");
    assert_eq!(prompt::parse_verdict(&reply).unwrap().actions.len(), 2);
    let reply = format!("{VERDICT}\n\nLet me know.");
    assert_eq!(prompt::parse_verdict(&reply).unwrap().actions.len(), 2);
}

#[test]
fn a_verdict_may_set_an_environment_cause() {
    let v = prompt::parse_verdict(r#"{"actions":[],"environment":"the registry is unreachable"}"#)
        .unwrap();
    assert!(v.actions.is_empty());
    assert_eq!(
        v.environment.as_deref(),
        Some("the registry is unreachable")
    );
}

#[test]
fn a_malformed_verdict_has_a_typed_error() {
    use ParseError::*;
    let err = |s: &str| prompt::parse_verdict(s).unwrap_err();
    assert_eq!(err("I think calc is at fault."), NoObject);
    assert_eq!(
        err(r#"{"environment":null}"#),
        MissingField("actions".into())
    );
    assert_eq!(err(r#"{"actions":[]}"#), MissingField("environment".into()));
    assert_eq!(
        err(r#"{"actions":[],"environment":null,"why":"x"}"#),
        UnknownField("why".into())
    );
    assert!(matches!(
        err(r#"{"actions":{},"environment":null}"#),
        WrongType { .. }
    ));
    assert!(matches!(
        err(r#"{"actions":[],"environment":null}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"actions":[{"unit":"U-004","do":"repair","hint":"h"}],"environment":null}"#),
        InvalidValue { .. }
    ));
    assert_eq!(
        err(r#"{"actions":[{"unit":"calc:U-004","do":"repair"}],"environment":null}"#),
        MissingField("actions[0].hint".into())
    );
    assert_eq!(
        err(r#"{"actions":[{"unit":"calc:U-004","do":"block","hint":"h"}],"environment":null}"#),
        UnknownField("actions[0].hint".into())
    );
    assert!(matches!(
        err(r#"{"actions":[{"unit":"calc:U-004","do":"retry","hint":"h"}],"environment":null}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"actions":[{"unit":"calc:U-004","do":"block","question":""}],"environment":null}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"actions":["calc:U-004"],"environment":null}"#),
        WrongType { .. }
    ));
    assert!(matches!(
        err(
            r#"{"actions":[{"unit":"calc:U-004","do":"repair","hint":"a"},{"unit":"calc:U-004","do":"block","question":"b"}],"environment":null}"#
        ),
        Inconsistent(_)
    ));
}
