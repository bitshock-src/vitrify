//! Child processes: process groups, private temp directories, streamed logs,
//! stdin, timeouts and the tail helpers.

use std::path::Path;
use std::time::{Duration, Instant};

use vitrify_cli::engine::cmd::{self, Spec};
use vitrify_cli::engine::signals;

fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn shell(dir: &Path, script: &str) -> Spec {
    Spec::shell(script, dir, &dir.join("tmp"), &dir.join("out.log"))
        .grace(Duration::from_millis(200))
}

#[test]
fn a_shell_command_reports_its_status_and_output() {
    let dir = tempfile::tempdir().unwrap();
    let ok = shell(dir.path(), "echo out; echo err >&2").run().unwrap();
    assert!(ok.success());
    assert_eq!(ok.code(), Some(0));
    assert!(!ok.timed_out && !ok.killed);
    assert_eq!(read(&dir.path().join("out.log")), "out\nerr\n");

    let bad = shell(dir.path(), "exit 7").run().unwrap();
    assert!(!bad.success());
    assert_eq!(bad.code(), Some(7));
}

#[test]
fn a_command_runs_in_its_directory_with_the_extra_environment() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let spec = Spec::shell(
        "pwd; echo $VITRIFY_X",
        &work,
        &dir.path().join("tmp"),
        &dir.path().join("o.log"),
    )
    .env("VITRIFY_X", "set");
    assert!(spec.run().unwrap().success());
    let text = read(&dir.path().join("o.log"));
    let mut lines = text.lines();
    let pwd = lines.next().unwrap();
    assert_eq!(
        std::fs::canonicalize(pwd).unwrap(),
        std::fs::canonicalize(&work).unwrap()
    );
    assert_eq!(lines.next(), Some("set"));
}

#[test]
fn a_program_runs_without_a_shell_and_keeps_its_streams_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (out, err) = (dir.path().join("o"), dir.path().join("e"));
    let spec = Spec::exec(
        "sh",
        ["-c", "echo $0 $1; echo oops >&2", "a b", "c"],
        dir.path(),
        &dir.path().join("tmp"),
        &out,
    )
    .stderr_log(&err);
    assert!(spec.run().unwrap().success());
    assert_eq!(read(&out), "a b c\n");
    assert_eq!(read(&err), "oops\n");

    let missing = Spec::exec(
        "no-such-program-vitrify",
        ["x"],
        dir.path(),
        &dir.path().join("tmp"),
        &out,
    );
    assert!(missing.spawn().is_err());
}

#[test]
fn the_command_gets_a_private_temp_directory_removed_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("tmp");
    let script = "echo $TMPDIR; touch $TMPDIR/file; test -d $TMPDIR";
    let first = shell(dir.path(), script);
    assert!(first.run().unwrap().success());
    let first_dir = read(&dir.path().join("out.log")).trim().to_string();
    assert!(
        first_dir.starts_with(scratch.to_str().unwrap()),
        "{first_dir}"
    );
    assert!(!Path::new(&first_dir).exists(), "removed after the command");

    assert!(shell(dir.path(), script).run().unwrap().success());
    let second_dir = read(&dir.path().join("out.log")).trim().to_string();
    assert_ne!(first_dir, second_dir, "a fresh directory per command");
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);

    // two at once do not share one
    let a = Spec::shell(script, dir.path(), &scratch, &dir.path().join("a.log"))
        .spawn()
        .unwrap();
    let b = Spec::shell(script, dir.path(), &scratch, &dir.path().join("b.log"))
        .spawn()
        .unwrap();
    assert!(a.wait().unwrap().success() && b.wait().unwrap().success());
    assert_ne!(
        read(&dir.path().join("a.log")),
        read(&dir.path().join("b.log"))
    );
}

#[test]
fn output_reaches_the_log_while_the_command_runs() {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let script = format!(
        "echo one; while [ ! -f {} ]; do sleep 0.02; done; echo two",
        go.display()
    );
    let running = shell(dir.path(), &script).spawn().unwrap();
    let log = dir.path().join("out.log");
    wait_until("the first line", || read(&log).contains("one"));
    assert!(!read(&log).contains("two"), "the command is still running");
    std::fs::write(&go, "").unwrap();
    assert!(running.wait().unwrap().success());
    assert_eq!(read(&log), "one\ntwo\n");
}

#[test]
fn a_prompt_of_300_kib_reaches_the_child_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let prompt: Vec<u8> = (0..300 * 1024).map(|i| b'a' + (i % 26) as u8).collect();
    let spec = shell(dir.path(), "wc -c").stdin(prompt.clone());
    assert!(spec.run().unwrap().success());
    assert_eq!(
        read(&dir.path().join("out.log")).trim(),
        prompt.len().to_string()
    );

    // a child that never reads it does not block the caller either
    let spec = shell(dir.path(), "true").stdin(prompt);
    assert!(spec.run().unwrap().success());
}

#[test]
fn a_command_without_stdin_reads_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(shell(dir.path(), "cat; echo end").run().unwrap().success());
    assert_eq!(read(&dir.path().join("out.log")), "end\n");
}

/// Starts `script`, which writes a grandchild's pid to `pids`, and returns
/// the pid once written.
fn grandchild(dir: &Path, script: &str) -> (cmd::Running, u32) {
    let running = shell(dir, script).spawn().unwrap();
    let pids = dir.join("pid");
    wait_until("the grandchild's pid", || {
        read(&pids).trim().parse::<u32>().is_ok()
    });
    let pid = read(&pids).trim().parse().unwrap();
    (running, pid)
}

#[test]
fn killing_the_group_takes_the_grandchildren_too() {
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "sleep 60 & echo $! > {}/pid.tmp; mv {0}/pid.tmp {0}/pid; wait",
        dir.path().display()
    );
    let (running, pid) = grandchild(dir.path(), &script);
    assert!(signals::pid_alive(pid));
    assert!(signals::group_alive(running.pgid()));
    let handle = running.kill_handle();
    let killer = std::thread::spawn(move || handle.kill());
    let outcome = running.wait().unwrap();
    killer.join().unwrap();
    assert!(outcome.killed && !outcome.timed_out && !outcome.success());
    wait_until("the grandchild to end", || !signals::pid_alive(pid));
}

#[test]
fn a_group_that_ignores_term_is_killed_after_the_grace() {
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "trap '' TERM; sleep 60 & echo $! > {0}/pid.tmp; mv {0}/pid.tmp {0}/pid; while :; do sleep 1; done",
        dir.path().display()
    );
    let (running, pid) = grandchild(dir.path(), &script);
    let pgid = running.pgid();
    running.kill_handle().kill();
    let started = Instant::now();
    let outcome = running.wait().unwrap();
    assert!(outcome.killed);
    assert!(
        started.elapsed() >= Duration::from_millis(150),
        "TERM was given its grace"
    );
    wait_until("the group to end", || !signals::group_alive(pgid));
    assert!(!signals::pid_alive(pid));
}

#[test]
fn a_timeout_ends_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let outcome = shell(dir.path(), "sleep 60 & wait")
        .timeout(Duration::from_millis(200))
        .run()
        .unwrap();
    assert!(outcome.timed_out && !outcome.killed && !outcome.success());
    assert!(outcome.duration >= Duration::from_millis(200));
    assert!(started.elapsed() < Duration::from_secs(10));

    // a command that finishes in time is not touched
    let fast = shell(dir.path(), "true")
        .timeout(Duration::from_secs(30))
        .run()
        .unwrap();
    assert!(fast.success() && !fast.timed_out);
}

#[test]
fn stopping_a_command_that_already_ended_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let running = shell(dir.path(), "echo done; exit 3").spawn().unwrap();
    let handle = running.kill_handle();
    let log = dir.path().join("out.log");
    wait_until("the command to finish", || read(&log).contains("done"));
    std::thread::sleep(Duration::from_millis(100));
    handle.kill();
    let outcome = running.wait().unwrap();
    assert_eq!(outcome.code(), Some(3));
    assert!(!outcome.killed);
}

#[test]
fn a_running_command_that_is_dropped_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let running = shell(dir.path(), "sleep 60").spawn().unwrap();
    let pgid = running.pgid();
    drop(running);
    wait_until("the group to end", || !signals::group_alive(pgid));
}

#[test]
fn the_tail_keeps_the_last_lines() {
    let text: String = (1..=500).map(|i| format!("line {i}\n")).collect();
    let tail = cmd::tail(&text, 200, usize::MAX);
    assert_eq!(tail.lines().count(), 200);
    assert!(tail.starts_with("line 301\n"));
    assert!(tail.ends_with("line 500"));
    assert_eq!(cmd::tail("a\nb", 5, 100), "a\nb");
    assert_eq!(cmd::tail("", 5, 100), "");
}

#[test]
fn the_tail_keeps_at_most_16_kib_in_whole_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.log");
    // 150 lines of 200 bytes: 30 KB, under 200 lines, over 16 KiB
    let line = "x".repeat(199);
    let text: String = (0..150)
        .map(|i| format!("{i:03}{}\n", &line[3..]))
        .collect();
    std::fs::write(&path, &text).unwrap();
    let tail = cmd::tail_file(&path);
    assert!(tail.len() <= cmd::TAIL_BYTES, "{}", tail.len());
    assert!(tail.len() > cmd::TAIL_BYTES - 400);
    assert!(tail.ends_with(&text[text.len() - 200..text.len() - 1]));
    assert!(tail.lines().all(|l| l.len() == 199), "no partial line");

    // a file of many short lines is limited by lines
    let many: String = (0..1000).map(|i| format!("{i}\n")).collect();
    std::fs::write(&path, &many).unwrap();
    let tail = cmd::tail_file(&path);
    assert_eq!(tail.lines().count(), 200);
    assert!(tail.ends_with("999"));
}

#[test]
fn one_line_longer_than_the_limit_is_cut_at_a_character() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.log");
    std::fs::write(&path, "é".repeat(20_000)).unwrap();
    let tail = cmd::tail_file(&path);
    assert!(tail.len() <= cmd::TAIL_BYTES);
    assert!(tail.chars().all(|c| c == 'é'));
    assert_eq!(cmd::tail_file(&dir.path().join("missing")), "");
}
