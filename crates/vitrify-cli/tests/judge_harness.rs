//! One judge call from a filled prompt, with the stub-worker as `claude`:
//! its logs, a verdict on the candidates, and the replies that are
//! unreadable.

mod setup_kit;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use vitrify_cli::engine::job::{
    Cancel, JudgeAction, JudgeInput, JudgeResult, Msg, UnitRef, Verdict,
};
use vitrify_cli::engine::judge;
use vitrify_cli::engine::session::Launch;
use vitrify_cli::harness::{HarnessProfile, Kind, Prompt, Selected};

struct Bed {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

fn bed() -> Bed {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    setup_kit::stub_bin(&root.join("bin"), &["claude"]);
    std::fs::create_dir_all(root.join("cwd")).unwrap();
    Bed { _tmp: tmp, root }
}

fn input(ask: u32) -> JudgeInput {
    JudgeInput {
        sdd: "calc".into(),
        ask,
        steps: Vec::new(),
        candidates: vec![
            (UnitRef::new("calc", "U-004"), 3),
            (UnitRef::new("calc", "U-005"), 0),
        ],
    }
}

impl Bed {
    fn ask(&self, script: &str, ask: u32) -> (JudgeResult, Vec<Msg>) {
        let mut profile = HarnessProfile::default();
        profile
            .judge
            .env
            .insert("STUB_SCRIPT".into(), script.into());
        profile.judge.env.insert(
            "STUB_STATE".into(),
            self.root.join("state").display().to_string(),
        );
        let harness = Selected {
            kind: Kind::Claude,
            headless: vec![
                self.root.join("bin/claude").display().to_string(),
                "-p".into(),
                "--output-format".into(),
                "stream-json".into(),
                "--verbose".into(),
            ],
            prompt: Prompt::Stdin,
            profile,
        };
        let sessions = self.root.join("sessions");
        let scratch = self.root.join("tmp");
        let launch = Launch {
            harness: &harness,
            sessions: &sessions,
            scratch: &scratch,
            timeout: Duration::from_secs(60),
        };
        let (tx, rx) = mpsc::channel();
        let prompt = "vitrify judge calc\n\nthe failing steps\n";
        let r = judge::call(
            &launch,
            &self.root.join("cwd"),
            &input(ask),
            prompt,
            &Cancel::new(),
            &tx,
            3,
        );
        drop(tx);
        (r, rx.into_iter().collect())
    }
}

#[test]
fn a_verdict_on_the_candidates_is_read_with_its_cost() {
    let b = bed();
    let script = r#"judge:calc#*=verdict:{"actions":[{"unit":"calc:U-004","do":"repair","hint":"off by one"},{"unit":"calc:U-005","do":"block","question":"Which rounding?"}],"environment":null}"#;
    let (r, msgs) = b.ask(script, 2);
    assert_eq!(
        r.verdict,
        Verdict::Actions {
            actions: vec![
                JudgeAction::Repair {
                    unit: UnitRef::new("calc", "U-004"),
                    hint: "off by one".into()
                },
                JudgeAction::Block {
                    unit: UnitRef::new("calc", "U-005"),
                    question: "Which rounding?".into()
                },
            ],
            environment: None
        }
    );
    assert_eq!(r.cost_usd, Some(0.01));
    for ext in ["prompt", "out", "err"] {
        assert!(
            b.root.join(format!("sessions/calc-judge-2.{ext}")).exists(),
            "{ext}"
        );
    }
    assert!(matches!(&msgs[0], Msg::Group { label, alive: true, .. } if label == "judge calc"));
    assert_eq!(msgs.len(), 2);
}

#[test]
fn an_environment_cause_comes_through() {
    let b = bed();
    let (r, _) = b.ask("", 1);
    assert_eq!(
        r.verdict,
        Verdict::Actions {
            actions: Vec::new(),
            environment: Some("stub judge has no script".into())
        }
    );
}

#[test]
fn a_unit_that_is_not_a_candidate_makes_the_reply_unreadable() {
    let b = bed();
    let script = r#"judge:calc#*=verdict:{"actions":[{"unit":"api:U-001","do":"repair","hint":"x"}],"environment":null}"#;
    let (r, _) = b.ask(script, 1);
    let Verdict::Unreadable { tail } = r.verdict else {
        panic!("{:?}", r.verdict)
    };
    assert!(tail.contains("api:U-001"), "{tail}");
}

#[test]
fn prose_and_a_crash_are_unreadable_with_their_tail() {
    let b = bed();
    let (r, _) = b.ask("judge:calc#*=unreadable", 1);
    let Verdict::Unreadable { tail } = r.verdict else {
        panic!("{:?}", r.verdict)
    };
    assert!(tail.contains("could not decide"), "{tail}");
    let (r, _) = b.ask("judge:calc#*=crash", 2);
    let Verdict::Unreadable { tail } = r.verdict else {
        panic!("{:?}", r.verdict)
    };
    assert!(
        tail.contains("exited 1") && tail.contains("stub: crashed"),
        "{tail}"
    );
}
