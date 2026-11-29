//! Signal handling. The handlers are process-wide, so the tests that install
//! them run this test binary again as a child (`signal_helper`, selected by
//! an environment variable) and signal that child.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use vitrify_cli::engine::signals::{self, SIGHUP, SIGINT, SIGTERM, Watcher};

const MODE: &str = "VITRIFY_SIGNAL_HELPER";

/// The child's side. Does nothing unless the mode variable is set.
///
/// `watch` waits for the watcher's event and prints it; `twice` then waits
/// to be killed by a second signal.
#[test]
fn signal_helper() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    signals::install();
    let (tx, rx) = mpsc::channel();
    let _watcher = Watcher::start(tx, |sig| sig);
    println!("HELPER ready");
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(sig) => println!("HELPER event {sig} pending {:?}", signals::pending()),
        Err(_) => println!("HELPER no event"),
    }
    if mode == "twice" {
        std::thread::sleep(Duration::from_secs(20));
        println!("HELPER survived");
    }
}

struct Helper {
    child: Child,
    lines: Receiver<String>,
}

impl Helper {
    /// Starts the helper; with `ignore_int`, through a shell that ignores
    /// SIGINT first, as a background job of a non-interactive shell does.
    fn start(mode: &str, ignore_int: bool) -> Helper {
        let exe = std::env::current_exe().unwrap();
        let args = [
            "--exact",
            "signal_helper",
            "--nocapture",
            "--test-threads=1",
        ];
        let mut command = if ignore_int {
            let mut c = Command::new("sh");
            c.args(["-c", "trap '' INT; exec \"$0\" \"$@\""]).arg(&exe);
            c
        } else {
            Command::new(&exe)
        };
        let mut child = command
            .args(args)
            .env(MODE, mode)
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                // the harness may have printed "test … ... " on the same line
                if let Some((_, rest)) = line.split_once("HELPER ") {
                    let _ = tx.send(rest.to_string());
                }
            }
        });
        let mut helper = Helper { child, lines };
        assert_eq!(helper.line(), "ready");
        helper
    }

    fn line(&mut self) -> String {
        self.lines
            .recv_timeout(Duration::from_secs(15))
            .expect("a line from the helper")
    }

    fn signal(&self, sig: i32) {
        signals::signal_pid(self.child.id(), sig).unwrap();
    }

    fn finish(mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the helper did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn each_signal_sets_the_atomic_and_wakes_the_watcher() {
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        let mut helper = Helper::start("watch", false);
        helper.signal(sig);
        assert_eq!(helper.line(), format!("event {sig} pending Some({sig})"));
        assert!(helper.finish().success(), "{}", signals::name(sig));
    }
}

#[test]
fn a_second_signal_ends_the_process_at_once_with_status_130() {
    let mut helper = Helper::start("twice", false);
    helper.signal(SIGINT);
    assert_eq!(
        helper.line(),
        format!("event {SIGINT} pending Some({SIGINT})")
    );
    helper.signal(SIGTERM);
    assert_eq!(helper.finish().code(), Some(130));
}

#[test]
fn a_signal_the_process_started_ignoring_stays_ignored() {
    let mut helper = Helper::start("watch", true);
    // SIGINT is ignored from the start; SIGTERM is handled
    helper.signal(SIGINT);
    helper.signal(SIGTERM);
    assert_eq!(
        helper.line(),
        format!("event {SIGTERM} pending Some({SIGTERM})")
    );
    assert!(helper.finish().success());
}

#[test]
fn the_watcher_ends_quickly_when_dropped_and_nothing_is_pending() {
    assert_eq!(signals::pending(), None);
    let (tx, rx) = mpsc::channel::<i32>();
    let started = Instant::now();
    drop(Watcher::start(tx, |sig| sig));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_signal_reaches_a_whole_group_and_its_existence_can_be_asked() {
    let mut child = Command::new("sh")
        .args(["-c", "sleep 60 & wait"])
        .process_group(0)
        .spawn()
        .unwrap();
    let pgid = child.id();
    assert!(signals::group_alive(pgid));
    assert!(signals::pid_alive(pgid));
    signals::signal_group(pgid, SIGTERM).unwrap();
    child.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while signals::group_alive(pgid) {
        assert!(Instant::now() < deadline, "the group did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(signals::signal_group(pgid, SIGTERM).is_err());
}

#[test]
fn groups_and_processes_that_would_mean_everything_are_refused() {
    for id in [0, 1, u32::MAX] {
        assert!(signals::signal_group(id, 0).is_err());
        assert!(signals::signal_pid(id, 0).is_err());
        assert!(!signals::group_alive(id));
        assert!(!signals::pid_alive(id));
    }
}
