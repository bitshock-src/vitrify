//! Filling the session briefs, the marker line, and parsing session
//! reports. The checks hold for any text of the briefs within their budgets.

use vitrify_core::prompt::{
    self, BriefFill, Checks, Earlier, Failure, FileChange, Lead, Marker, Outcome, ParseError,
    PreviousAttempt, Question, ReadingPart, RepairPrompt, Role, ScopeUnit, SddRepairPrompt,
    Subject, UnitPrompt,
};

fn unit() -> UnitPrompt {
    UnitPrompt {
        slug: "calc".into(),
        unit: "U-004".into(),
        title: "Streaming record parser".into(),
        sdd_title: "Calculator Core".into(),
        tdd: Some("docs/tdd/calc.md".into()),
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
        previous: None,
        checks: None,
        notes: vec![],
        brief: BriefFill::default(),
    }
}

fn failure(step: &str, tail: &str) -> Failure {
    Failure {
        step: step.into(),
        command: "npm test -- parser.edge".into(),
        status: Some(1),
        duration: Some("2s".into()),
        output_tail: tail.into(),
    }
}

fn repair() -> RepairPrompt {
    RepairPrompt {
        unit: unit(),
        failures: vec![failure("row R1", "expected 3, got 4")],
        hint: Some("look at the length check".into()),
    }
}

fn sdd_repair() -> SddRepairPrompt {
    SddRepairPrompt {
        slug: "calc".into(),
        sdd_title: "Calculator Core".into(),
        tdd: Some("docs/tdd/calc.md".into()),
        failures: vec![failure("test", "Error: cannot find module './util'")],
        build_failed: false,
        leads: vec![
            Lead {
                step: "test".into(),
                units: vec!["calc:U-004".into()],
            },
            Lead {
                step: "row-2".into(),
                units: vec![],
            },
        ],
        scope: vec![
            ScopeUnit {
                unit: "lib:U-001".into(),
                title: "Util".into(),
                owns: vec!["src/lib/util.ts".into()],
                reading: vec!["specs/lib/sdd.md".into()],
            },
            ScopeUnit {
                unit: "calc:U-004".into(),
                title: "Parser".into(),
                owns: vec!["src/calc/parser.ts".into()],
                reading: vec![
                    "specs/calc/sdd.md".into(),
                    "specs/calc/units/U-004-parser.md".into(),
                ],
            },
        ],
        cycle: 2,
        cycles: 5,
        earlier: vec![Earlier {
            session: "calc:U-004 generate 1".into(),
            outcome: "done".into(),
            notes: "wrote the parser".into(),
            decisions: vec!["one pass".into()],
            problems: vec![],
            landed: vec!["src/calc/parser.ts".into()],
            diff: "diff --git a/src/calc/parser.ts b/src/calc/parser.ts\n+x\n".into(),
        }],
        hint: Some("util moved to lib".into()),
        ..SddRepairPrompt::default()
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
    let j = prompt::sdd_repair_prompt(&sdd_repair());
    assert_eq!(j.lines().next().unwrap(), "vitrify repair calc");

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
            role: Role::Repair,
            slug: "calc".into(),
            unit: None
        })
    );
    for bad in [
        "",
        "hello",
        "vitrify generate calc",
        "vitrify judge calc",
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
        "- TDD: `docs/tdd/calc.md`, which holds the reasons the spec cites",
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
fn a_unit_repair_prompt_adds_the_failures_and_the_agents_hint() {
    let p = prompt::repair_prompt(&repair());
    assert!(p.contains("=== specs/calc/sdd.md ===\n## Ground Rules"));
    let failures = p.find("\n## Failures\n").unwrap();
    assert!(p[failures..].contains("### row R1 — exit status 1, took 2s"));
    assert!(p[failures..].contains("Command: `npm test -- parser.edge`"));
    assert!(p[failures..].contains("expected 3, got 4"));
    assert!(p.contains("## The agent's hint\n\nThe agent that delegated this repair says:\n\nlook at the length check"));
    assert!(failures < p.find("\n## Reading set\n").unwrap());
    // 0.10.0's list of the only commands a repair may run is gone
    assert!(!p.contains("never run the whole Test command"));

    let mut bare = repair();
    bare.hint = None;
    bare.failures[0].status = None;
    let p = prompt::repair_prompt(&bare);
    assert!(!p.contains("## The agent's hint"));
    assert!(p.contains("no exit status (killed or stopped)"));
}

#[test]
fn an_sdd_repair_prompt_holds_the_whole_failure_the_leads_the_scope_and_the_budget() {
    let p = prompt::sdd_repair_prompt(&sdd_repair());
    assert!(p.contains("- SDD: calc — Calculator Core"));
    assert!(p.contains("- TDD: `docs/tdd/calc.md`, which holds the reasons the spec cites"));
    assert!(p.contains("### test — exit status 1, took 2s"));
    assert!(p.contains("cannot find module './util'"));
    assert!(p.contains("- test: calc:U-004"));
    assert!(p.contains("- row-2: placed on no unit"));
    assert!(
        p.contains("- `lib:U-001` — Util: owns `src/lib/util.ts`; reading set `specs/lib/sdd.md`")
    );
    assert!(p.contains("This is repair session 2 of 5 for this SDD in this run"));
    assert!(p.contains("### calc:U-004 generate 1: done"));
    assert!(p.contains("- Decision: one pass"));
    assert!(p.contains("```diff\ndiff --git a/src/calc/parser.ts"));
    assert!(p.contains("util moved to lib"));
    assert!(p.trim_end().ends_with(
        "with \"sdd\":\"calc\"; each question names the unit it parks, as {\"unit\":\"<slug>:U-###\",\"question\":\"…\"}."
    ));
    // the leads come before the scope, the budget after it
    let at = |h: &str| p.find(h).unwrap();
    assert!(at("## Leads") < at("## Scope") && at("## Scope") < at("## Budget"));
    // outside a run (`vitrify repair`) there is no budget
    let mut outside = sdd_repair();
    outside.cycles = 0;
    assert!(!prompt::sdd_repair_prompt(&outside).contains("## Budget"));
    // a failing Build says Test and the rows did not run
    let mut build = sdd_repair();
    build.build_failed = true;
    assert!(
        prompt::sdd_repair_prompt(&build)
            .contains("Build failed, so Lint ran and Test and the rows did not.")
    );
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
        fixed <= 6 * 1024,
        "generate: {fixed} bytes before the reading set"
    );

    let r = prompt::repair_prompt(&repair());
    let fixed = before(&r, "## Failures").len();
    assert!(
        fixed <= 6 * 1024,
        "repair: {fixed} bytes before the evidence"
    );

    let j = prompt::sdd_repair_prompt(&sdd_repair());
    let fixed = before(&j, "## The failing SDD").len();
    assert!(
        fixed <= 6 * 1024,
        "repair of an SDD: {fixed} bytes before the evidence"
    );
}

#[test]
fn a_prompt_holds_the_brief_filled_for_its_variant_its_tools_and_its_settings() {
    let mut input = unit();
    input.brief = BriefFill {
        strict: false,
        agents: false,
        stall_seconds: 123,
        check_seconds: 45,
        repair_cycles: 7,
    };
    let lean = prompt::generate_prompt(&input);
    assert!(lean.contains("silent for 123 seconds"), "{lean}");
    assert!(lean.contains("Everything inside the unit. The Approach is advice"));
    assert!(!lean.contains("and no others"), "no strict text");
    // no check tool: the session runs nothing, and hears of no subagents
    assert!(lean.contains("Run nothing"));
    assert!(!lean.contains("run `vitrify check` and fix what it finds"));
    assert!(!lean.contains("subagents"));

    input.brief.strict = true;
    input.brief.agents = true;
    input.checks = Some(Checks {
        check: None,
        labels: vec![],
        cap: "45s".into(),
        producers: vec![],
    });
    let strict = prompt::generate_prompt(&input);
    assert!(
        strict.contains(
            "Write the tests the rows run and the tests the Approach names, and no others."
        )
    );
    assert!(strict.contains("a gap in the spec would change observable behavior"));
    assert!(strict.contains("run `vitrify check` and fix what it finds"));
    assert!(strict.contains("subagents"));
    assert!(!strict.contains("Run nothing"));
    for p in [&lean, &strict] {
        for tag in ["{{#", "{{^", "{{/", "{{run."] {
            assert!(!p.contains(tag), "{tag} left in the prompt");
        }
    }
}

#[test]
fn the_session_prompts_hold_no_unfilled_placeholder() {
    for p in [
        prompt::generate_prompt(&unit()),
        prompt::repair_prompt(&repair()),
        prompt::sdd_repair_prompt(&sdd_repair()),
    ] {
        assert!(!p.contains("{{"), "{}", p.lines().next().unwrap());
    }
}

// ---- session reports ----

const DONE: &str = r#"{"unit":"U-004","outcome":"done","questions":[],"environment":null,"elsewhere":null,"decisions":["keeps tokens in a list: the evaluator indexes them"],"problems":[],"notes":"wrote the parser"}"#;

#[test]
fn a_plain_report_parses() {
    let r = prompt::parse_report(DONE).unwrap();
    assert_eq!(r.unit(), Some("U-004"));
    assert_eq!(r.subject, Subject::Unit("U-004".into()));
    assert_eq!(r.outcome, Outcome::Done);
    assert!(r.questions.is_empty());
    assert_eq!(r.environment, None);
    assert_eq!(r.elsewhere, None);
    assert_eq!(
        r.decisions,
        ["keeps tokens in a list: the evaluator indexes them"]
    );
    assert_eq!(r.notes, "wrote the parser");
    // the lists and the kinds may be left out when empty
    let short = prompt::parse_report(r#"{"unit":"U-004","outcome":"done","notes":"n"}"#).unwrap();
    assert!(short.decisions.is_empty() && short.problems.is_empty());
}

#[test]
fn a_report_in_a_code_fence_or_after_prose_parses() {
    let fenced = format!("All done.\n\n```json\n{DONE}\n```\n");
    assert_eq!(prompt::parse_report(&fenced).unwrap().unit(), Some("U-004"));
    let prose = format!("I changed {{nothing}} much, see `{{x}}`.\n{DONE}\nThanks!");
    assert_eq!(prompt::parse_report(&prose).unwrap().outcome, Outcome::Done);
    let crlf = format!("text\r\n{DONE}\r\n");
    assert!(prompt::parse_report(&crlf).is_ok());
}

#[test]
fn the_last_report_wins_over_an_example_earlier_in_the_reply() {
    let blocked = r#"{"unit":"U-004","outcome":"blocked","questions":["Is it 3 or 4?","Signed or not?"],"notes":"stopped"}"#;
    let reply = format!("The format is {DONE}.\nBut here:\n{blocked}");
    let r = prompt::parse_report(&reply).unwrap();
    assert_eq!(r.outcome, Outcome::Blocked);
    assert_eq!(
        r.questions,
        [
            Question {
                unit: None,
                question: "Is it 3 or 4?".into()
            },
            Question {
                unit: None,
                question: "Signed or not?".into()
            }
        ]
    );
    // an object after it that is no report does not replace it
    let reply = format!("{DONE}\nsee {{}}");
    assert_eq!(prompt::parse_report(&reply).unwrap().unit(), Some("U-004"));
}

#[test]
fn a_blocked_report_carries_one_kind_and_problems_come_with_any_outcome() {
    let r = prompt::parse_report(
        r#"{"unit":"U-004","outcome":"blocked","environment":"python3.12 is not installed","problems":["uv is missing too"],"notes":"n"}"#,
    )
    .unwrap();
    assert_eq!(r.outcome, Outcome::Blocked);
    assert_eq!(
        r.environment.as_deref(),
        Some("python3.12 is not installed")
    );
    assert_eq!(r.problems, ["uv is missing too"]);
    let r = prompt::parse_report(
        r#"{"unit":"U-004","outcome":"blocked","elsewhere":"calc/errors.py: CODES lacks EXPR_EMPTY (U-001)","notes":"n"}"#,
    )
    .unwrap();
    assert!(r.elsewhere.unwrap().starts_with("calc/errors.py"));
    let r = prompt::parse_report(
        r#"{"unit":"U-004","outcome":"done","problems":["tests/test_cli.py imports calc.cli, which no unit owns"],"notes":"n"}"#,
    )
    .unwrap();
    assert_eq!(r.problems.len(), 1);
}

#[test]
fn an_sdd_repair_reports_its_sdd_and_names_the_unit_of_each_question() {
    let r = prompt::parse_report(
        r#"{"sdd":"calc","outcome":"blocked","questions":[{"unit":"calc:U-003","question":"Round half up?"},{"unit":"payments:U-001","question":"Which currency?"}],"notes":"n"}"#,
    )
    .unwrap();
    assert_eq!(r.subject, Subject::Sdd("calc".into()));
    assert_eq!(r.unit(), None);
    assert_eq!(r.questions[1].unit.as_deref(), Some("payments:U-001"));
    use ParseError::*;
    let err = |s: &str| prompt::parse_report(s).unwrap_err();
    assert!(matches!(
        err(r#"{"sdd":"calc","outcome":"blocked","questions":["bare"],"notes":"n"}"#),
        WrongType { .. }
    ));
    assert!(matches!(
        err(
            r#"{"sdd":"calc","outcome":"blocked","questions":[{"unit":"U-003","question":"q"}],"notes":"n"}"#
        ),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(
            r#"{"unit":"U-004","outcome":"blocked","questions":[{"unit":"calc:U-003","question":"q"}],"notes":"n"}"#
        ),
        WrongType { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","sdd":"calc","outcome":"done","notes":"n"}"#),
        Inconsistent(_)
    ));
}

#[test]
fn a_malformed_report_has_a_typed_error() {
    use ParseError::*;
    let err = |s: &str| prompt::parse_report(s).unwrap_err();
    assert_eq!(err("no json here"), NoObject);
    assert_eq!(err(""), NoObject);
    assert_eq!(err("{\"unit\": \"U-004\", "), NoObject);
    assert_eq!(
        err(r#"{"outcome":"done","notes":"x"}"#),
        MissingField("unit".into())
    );
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done"}"#),
        MissingField("notes".into())
    );
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done","notes":"x","extra":1}"#),
        UnknownField("extra".into())
    );
    // 0.10.0's `question` is no field of this report
    assert_eq!(
        err(r#"{"unit":"U-004","outcome":"done","question":null,"notes":"x"}"#),
        UnknownField("question".into())
    );
    assert!(matches!(
        err(r#"{"unit":4,"outcome":"done","notes":"x"}"#),
        WrongType { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"calc:U-004","outcome":"done","notes":"x"}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"built","notes":"x"}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"done","questions":["why?"],"notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"done","elsewhere":"x","notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"blocked","questions":[],"notes":"x"}"#),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(
            r#"{"unit":"U-004","outcome":"blocked","questions":["q"],"environment":"e","notes":"x"}"#
        ),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(
            r#"{"unit":"U-004","outcome":"blocked","environment":"e","elsewhere":"f","notes":"x"}"#
        ),
        Inconsistent(_)
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"blocked","questions":["  "],"notes":"x"}"#),
        InvalidValue { .. }
    ));
    assert!(matches!(
        err(r#"{"unit":"U-004","outcome":"done","problems":"one","notes":"x"}"#),
        WrongType { .. }
    ));
    // every error says what to fix
    assert!(err(r#"{"outcome":"done"}"#).to_string().contains("unit"));
}

#[test]
fn the_closing_text_is_the_last_text_before_the_report() {
    let reply = format!("I wrote the parser.\nAll rows pass under vitrify check.\n{DONE}");
    assert_eq!(
        prompt::closing_text(&reply),
        "I wrote the parser.\nAll rows pass under vitrify check."
    );
    assert_eq!(prompt::closing_text(DONE), "");
    let long = format!("{}\n{DONE}", "x".repeat(5000));
    assert_eq!(prompt::closing_text(&long).len(), prompt::CLOSING_BYTES);
}

#[test]
fn a_retry_hears_its_previous_attempt_and_what_was_kept() {
    let mut u = unit();
    u.previous = Some(PreviousAttempt {
        cause: "stopped: output silent for 300 s\nits last output:\nrunning pytest".into(),
        kept: vec!["src/calc/parser.ts".into()],
        spec_changed: Some(vec!["specs/calc/units/U-004-parser.md".into()]),
    });
    let p = prompt::generate_prompt(&u);
    assert!(p.contains("## Your previous attempt"), "{p}");
    assert!(p.contains("stopped: output silent for 300 s"), "{p}");
    assert!(p.contains("- `src/calc/parser.ts`"), "{p}");
    assert!(
        p.contains(
            "The spec changed since that work was written, in `specs/calc/units/U-004-parser.md`"
        ),
        "{p}"
    );
    // the section comes before the reading set
    assert!(p.find("## Your previous attempt") < p.find("## Reading set"));
    assert!(!prompt::generate_prompt(&unit()).contains("## Your previous attempt"));
}
