//! One session from a filled prompt, with the stub-worker as `claude`:
//! how each way a session can end reads, its logs, its process group and
//! the commands it ran.

mod setup_kit;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use vitrify_cli::engine::job::{Cancel, Msg, Role, SessionEnd, SessionInput, Subject, UnitRef};
use vitrify_cli::engine::session::{self, Launch};
use vitrify_cli::engine::signals;
use vitrify_cli::harness::{HarnessProfile, Kind, Prompt, Selected, Tool};

pub struct Bed {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub wt: PathBuf,
    pub sessions: PathBuf,
    pub scratch: PathBuf,
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn bed() -> Bed {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    setup_kit::stub_bin(&root.join("bin"), &["claude"]);
    let wt = root.join("wt");
    write(&wt, "specs/calc/sdd.md", "---\nsdd: calc\n---\n");
    write(
        &wt,
        "specs/calc/units/U-004-parse.md",
        "---\nunit: U-004\nowns: [src/parse.py]\n---\n",
    );
    write(&root, "reference/src/parse.py", "def parse(): pass\n");
    Bed {
        wt,
        sessions: root.join("run/sessions"),
        scratch: root.join("tmp"),
        root,
        _tmp: tmp,
    }
}

impl Bed {
    /// The stub as the recorded claude, `STUB_*` set through the generate
    /// role's variables.
    fn harness(&self, script: &str, prompt: Prompt) -> Selected {
        let mut profile = HarnessProfile::default();
        for (k, v) in [
            ("STUB_SCRIPT", script.to_string()),
            (
                "STUB_REFERENCE",
                self.root.join("reference").display().to_string(),
            ),
            ("STUB_STATE", self.root.join("state").display().to_string()),
            ("STUB_LOG", self.root.join("stub.log").display().to_string()),
        ] {
            profile.generate.env.insert(k.to_string(), v);
        }
        profile.generate.args = vec!["--model".into(), "opus".into()];
        profile.generate.tools = vec![Tool::Files, Tool::Shell];
        Selected {
            kind: Kind::Claude,
            headless: vec![
                self.root.join("bin/claude").display().to_string(),
                "-p".into(),
                "--output-format".into(),
                "stream-json".into(),
                "--verbose".into(),
            ],
            prompt,
            profile,
            check: Vec::new(),
        }
    }

    fn run(
        &self,
        script: &str,
        timeout: Duration,
        cancel: &Cancel,
    ) -> (vitrify_cli::engine::job::SessionResult, Vec<Msg>) {
        self.run_with(&self.harness(script, Prompt::Stdin), timeout, cancel)
    }

    fn run_with(
        &self,
        harness: &Selected,
        timeout: Duration,
        cancel: &Cancel,
    ) -> (vitrify_cli::engine::job::SessionResult, Vec<Msg>) {
        let launch = Launch {
            harness,
            sessions: &self.sessions,
            scratch: &self.scratch,
            stall: timeout,
            env: Vec::new(),
        };
        let (tx, rx) = mpsc::channel();
        let r = session::spawn(&launch, &self.wt, &input(), PROMPT, cancel, &tx, 7);
        drop(tx);
        (r, rx.into_iter().collect())
    }
}

const PROMPT: &str = "vitrify generate calc:U-004\n\nthe brief and the reading set\n";

fn input() -> SessionInput {
    SessionInput {
        subject: Subject::Unit(UnitRef::new("calc", "U-004")),
        role: Role::Generate,
        n: 2,
        slot: 0,
        base: "0".repeat(40),
        repair: None,
        previous: None,
        unlanded: Default::default(),
        prio: Default::default(),
    }
}

const MINUTE: Duration = Duration::from_secs(60);

fn no_report(end: &SessionEnd) -> &str {
    match end {
        SessionEnd::NoReport { cause } => cause,
        other => panic!("expected NoReport, got {other:?}"),
    }
}

#[test]
fn a_done_session_writes_its_files_logs_and_groups() {
    let b = bed();
    let (r, msgs) = b.run("", MINUTE, &Cancel::new());
    assert!(matches!(r.end, SessionEnd::Done), "{:?}", r.end);
    assert_eq!(r.cost_usd, Some(0.01));
    assert!(r.commands.is_empty());
    assert!(r.landed.is_none());
    assert!(b.wt.join("src/parse.py").exists());
    // the prompt and both logs, named by unit and n
    assert_eq!(
        std::fs::read_to_string(b.sessions.join("calc-U-004-2.prompt")).unwrap(),
        PROMPT
    );
    assert_eq!(r.log, b.sessions.join("calc-U-004-2.out"));
    assert!(
        std::fs::read_to_string(&r.log)
            .unwrap()
            .contains("\"result\"")
    );
    assert!(b.sessions.join("calc-U-004-2.err").exists());
    // the group was announced as it started and as it ended
    let groups: Vec<(u64, String, bool)> = msgs
        .iter()
        .map(|m| match m {
            Msg::Group {
                job, label, alive, ..
            } => (*job, label.clone(), *alive),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        groups,
        [
            (7, "generate calc:U-004".to_string(), true),
            (7, "generate calc:U-004".to_string(), false)
        ]
    );
    // the role's args reached the harness, and its TMPDIR was its own
    let Msg::Group { pgid, .. } = msgs[0] else {
        unreachable!()
    };
    assert!(pgid > 0 && !signals::group_alive(pgid));
    assert_eq!(
        std::fs::read_dir(&b.scratch).unwrap().count(),
        0,
        "TMPDIR removed"
    );
}

#[test]
fn a_question_and_an_environment_cause_are_read_from_the_report() {
    let b = bed();
    let (r, _) = b.run(
        "calc:U-004#*=question:Which base?+problem:the row is slow",
        MINUTE,
        &Cancel::new(),
    );
    assert_eq!(
        r.end,
        SessionEnd::Questions {
            questions: vec![(UnitRef::new("calc", "U-004"), "Which base?".into())]
        }
    );
    // problems come with any outcome
    assert_eq!(r.report.unwrap().problems, ["the row is slow"]);
    let (r, _) = b.run("calc:U-004#*=environment:no python", MINUTE, &Cancel::new());
    assert_eq!(
        r.end,
        SessionEnd::Environment {
            cause: "no python".into()
        }
    );
}

#[test]
fn a_silent_session_has_no_report_line() {
    let b = bed();
    let (r, _) = b.run("calc:U-004#*=copy+silent", MINUTE, &Cancel::new());
    assert!(no_report(&r.end).starts_with("no report line"));
}

#[test]
fn a_crash_is_no_report_with_its_exit_and_stderr() {
    let b = bed();
    let (r, _) = b.run("calc:U-004#*=crash", MINUTE, &Cancel::new());
    assert_eq!(no_report(&r.end), "exited 1");
    assert_eq!(r.stderr_tail, "stub: crashed");
}

#[test]
fn a_session_whose_output_stays_silent_is_stopped_and_named_so() {
    // the stall backstop: no output for the window stops the group
    let b = bed();
    let (r, msgs) = b.run(
        "calc:U-004#*=copy+stall:20000",
        Duration::from_millis(500),
        &Cancel::new(),
    );
    assert_eq!(no_report(&r.end), "stopped: output silent for 500 ms");
    assert!(r.stalled);
    assert!(r.millis < 10_000, "{}", r.millis);
    let Msg::Group { pgid, .. } = msgs[0] else {
        unreachable!()
    };
    assert!(!signals::group_alive(pgid));
    // its last output is kept for the cause the retry hears
    assert!(r.output_tail.contains("Write") || !r.output_tail.is_empty());
}

#[test]
fn a_session_that_keeps_writing_has_no_time_limit() {
    // three seconds of output every 200 ms outlasts a 500 ms window
    let b = bed();
    let (r, _) = b.run(
        "calc:U-004#*=copy+beat:3000",
        Duration::from_millis(500),
        &Cancel::new(),
    );
    assert_eq!(r.end, SessionEnd::Done, "{:?}", r.end);
    assert!(!r.stalled);
    assert!(r.millis >= 3000, "{}", r.millis);
}

#[test]
fn a_rate_limited_session_names_its_error_kind() {
    let b = bed();
    let (r, _) = b.run("calc:U-004#*=copy+ratelimit", MINUTE, &Cancel::new());
    assert!(matches!(r.end, SessionEnd::NoReport { .. }), "{:?}", r.end);
    assert_eq!(r.error, Some(vitrify_cli::harness::ErrorKind::RateLimit));
}

#[test]
fn cancel_kills_the_sessions_group() {
    let b = bed();
    let cancel = Cancel::new();
    let harness = b.harness("calc:U-004#*=shell:sleep 30 & sleep 30+noop", Prompt::Stdin);
    let launch = Launch {
        harness: &harness,
        sessions: &b.sessions,
        scratch: &b.scratch,
        stall: MINUTE,
        env: Vec::new(),
    };
    let (tx, rx) = mpsc::channel();
    let started = std::time::Instant::now();
    let (r, pgid) = std::thread::scope(|s| {
        let run = s.spawn(|| session::spawn(&launch, &b.wt, &input(), PROMPT, &cancel, &tx, 1));
        let Msg::Group { pgid, alive, .. } = rx.recv().unwrap() else {
            panic!("the group comes first")
        };
        assert!(alive);
        std::thread::sleep(Duration::from_millis(200));
        cancel.cancel();
        (run.join().unwrap(), pgid)
    });
    assert_eq!(r.end, SessionEnd::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!signals::group_alive(pgid), "the shell's children went too");
    // cancelled before it starts: nothing is spawned
    let (r, msgs) = b.run("", MINUTE, &cancel);
    assert_eq!(r.end, SessionEnd::Cancelled);
    assert!(msgs.is_empty());
}

#[test]
fn shell_commands_are_counted_from_the_stream() {
    let b = bed();
    let (r, _) = b.run(
        "calc:U-004#*=copy+shell:ls+shell:true",
        MINUTE,
        &Cancel::new(),
    );
    assert!(matches!(r.end, SessionEnd::Done), "{:?}", r.end);
    assert_eq!(r.commands, ["ls", "true"]);
}

#[test]
fn the_prompt_goes_as_the_last_argument_when_the_probe_recorded_so() {
    let b = bed();
    let (r, _) = b.run_with(&b.harness("", Prompt::Argument), MINUTE, &Cancel::new());
    assert!(matches!(r.end, SessionEnd::Done), "{:?}", r.end);
}

#[test]
fn a_harness_that_cannot_start_is_no_report() {
    let b = bed();
    let mut h = b.harness("", Prompt::Stdin);
    h.headless[0] = b.root.join("bin/nothing-here").display().to_string();
    let (r, msgs) = b.run_with(&h, MINUTE, &Cancel::new());
    assert!(no_report(&r.end).starts_with("cannot start"), "{:?}", r.end);
    assert!(msgs.is_empty());
}
