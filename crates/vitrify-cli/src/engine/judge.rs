//! The judge: one call for failures no path explains, and for units over
//! their repair budget.
//!
//! The call runs the harness's `judge` role over the filled judge prompt,
//! logged to `sessions/<slug>-judge-<ask>.{prompt,out,err}`, and reads the
//! verdict line at the end of its reply. A reply that does not read as a
//! verdict, or whose actions name a unit that is not among the candidates,
//! is [`Verdict::Unreadable`], which the scheduler asks again once.

use std::path::Path;
use std::sync::mpsc::Sender;

use vitrify_core::prompt::{self as core_prompt, JudgePrompt, JudgeUnit, Todo};
use vitrify_core::spec;

use super::cmd;
use super::exec::RunCtx;
use super::job::{Cancel, JobId, JudgeAction, JudgeInput, JudgeResult, Msg, UnitRef, Verdict};
use super::session::{self, Launch, Stop};
use crate::harness;

/// Lines of an unreadable reply kept in its [`Verdict::Unreadable`].
const TAIL_LINES: usize = 20;
/// Bytes of an unreadable reply kept in its [`Verdict::Unreadable`].
const TAIL_BYTES: usize = 4096;

/// `<slug>-judge-<ask>`: the name of a judge call's prompt and logs.
pub fn stem(input: &JudgeInput) -> String {
    format!("{}-judge-{}", input.sdd, input.ask)
}

/// Asks the judge of the run: fills the judge prompt from the specs at the
/// work head and calls the harness in the run's directory (the judge reads
/// nothing but its prompt).
pub fn ask(
    ctx: &RunCtx,
    input: &JudgeInput,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> JudgeResult {
    let text = core_prompt::judge_prompt(&prompt_input(&ctx.specs(), input));
    ctx.with_launch(|launch| call(launch, &ctx.run_dir, input, &text, cancel, tx, job))
}

/// The judge's prompt input: the SDD, the failing steps, and each candidate
/// with its title, owned globs and repairs so far. A candidate the specs do
/// not hold is listed by its id alone.
pub fn prompt_input(specs: &spec::Repo, input: &JudgeInput) -> JudgePrompt {
    let units = input
        .candidates
        .iter()
        .map(|(u, attempts)| {
            let found = specs.sdd(&u.sdd).and_then(|s| s.unit(&u.unit));
            JudgeUnit {
                slug: u.sdd.clone(),
                unit: u.unit.clone(),
                title: found.and_then(|f| f.title.clone()).unwrap_or_default(),
                owns: found
                    .map(|f| f.owns.iter().map(|g| g.as_str().to_string()).collect())
                    .unwrap_or_default(),
                attempts: *attempts,
            }
        })
        .collect();
    JudgePrompt {
        slug: input.sdd.clone(),
        sdd_title: specs
            .sdd(&input.sdd)
            .and_then(|s| s.title.clone())
            .unwrap_or_default(),
        failures: session::failures(&input.steps),
        units,
    }
}

/// Runs one judge call over an already-filled `prompt`, in `cwd`.
pub fn call(
    launch: &Launch<'_>,
    cwd: &Path,
    input: &JudgeInput,
    prompt: &str,
    cancel: &Cancel,
    tx: &Sender<Msg>,
    job: JobId,
) -> JudgeResult {
    let called = session::call(
        launch,
        harness::Role::Judge,
        &stem(input),
        &format!("judge {}", input.sdd),
        cwd,
        prompt,
        cancel,
        tx,
        job,
    );
    let verdict = match called.ended {
        Err(Stop::Cancelled) => Verdict::Unreadable {
            tail: "the judge was stopped".to_string(),
        },
        Err(Stop::Failed(cause)) => Verdict::Unreadable {
            tail: join(&cause, &called.stderr_tail),
        },
        Ok(()) => read_verdict(&called.transcript.text, input),
    };
    JudgeResult {
        verdict,
        cost_usd: called.transcript.cost_usd,
        millis: called.millis,
    }
}

fn join(first: &str, second: &str) -> String {
    match (first.is_empty(), second.is_empty()) {
        (_, true) => first.to_string(),
        (true, false) => second.to_string(),
        (false, false) => format!("{first}\n{second}"),
    }
}

/// The verdict at the end of the judge's `reply`, its actions checked
/// against the candidates of `input`.
pub fn read_verdict(reply: &str, input: &JudgeInput) -> Verdict {
    let unreadable = |cause: String| Verdict::Unreadable {
        tail: join(&cause, &cmd::tail(reply, TAIL_LINES, TAIL_BYTES)),
    };
    let parsed = match core_prompt::parse_verdict(reply) {
        Ok(v) => v,
        Err(e) => return unreadable(format!("the verdict is unreadable: {e}")),
    };
    let mut actions = Vec::new();
    for action in parsed.actions {
        let (sdd, unit) = action.parts();
        let unit = UnitRef::new(sdd, unit);
        if !input.candidates.iter().any(|(c, _)| *c == unit) {
            return unreadable(format!(
                "the verdict names {unit}, which is not among the candidates"
            ));
        }
        actions.push(match action.todo {
            Todo::Repair { hint } => JudgeAction::Repair { unit, hint },
            Todo::Block { question } => JudgeAction::Block { unit, question },
        });
    }
    Verdict::Actions {
        actions,
        environment: parsed.environment,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> JudgeInput {
        JudgeInput {
            sdd: "calc".into(),
            ask: 1,
            steps: Vec::new(),
            candidates: vec![(UnitRef::new("calc", "U-004"), 1)],
        }
    }

    #[test]
    fn a_verdict_on_a_candidate_reads_as_its_actions() {
        let reply = r#"The parser is wrong.
{"actions":[{"unit":"calc:U-004","do":"repair","hint":"fix the parser"}],"environment":null}"#;
        assert_eq!(
            read_verdict(reply, &input()),
            Verdict::Actions {
                actions: vec![JudgeAction::Repair {
                    unit: UnitRef::new("calc", "U-004"),
                    hint: "fix the parser".into()
                }],
                environment: None
            }
        );
    }

    #[test]
    fn a_unit_not_among_the_candidates_makes_the_reply_unreadable() {
        let reply = r#"{"actions":[{"unit":"calc:U-009","do":"block","question":"what?"}],"environment":null}"#;
        let Verdict::Unreadable { tail } = read_verdict(reply, &input()) else {
            panic!("a stranger unit is unreadable");
        };
        assert!(tail.contains("calc:U-009"), "{tail}");
    }

    #[test]
    fn prose_is_unreadable_with_its_tail() {
        let Verdict::Unreadable { tail } = read_verdict("I cannot tell.", &input()) else {
            panic!("prose is unreadable");
        };
        assert!(tail.ends_with("I cannot tell."), "{tail}");
    }
}
