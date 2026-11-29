//! Interrupt handling for `vitrify run`. SIGINT, SIGTERM and SIGHUP set an
//! atomic; the scheduler learns of it (see [`Watcher`]), stops every session
//! and test command by process group, writes the run record and exits 130. A
//! second signal ends the process at once. A signal the process was started
//! ignoring (`nohup`, a background job of a non-interactive shell) stays
//! ignored.
//!
//! Also here: sending a signal to a process or a process group, and asking
//! whether one still exists.
//!
//! No crate is involved: the three C library calls are declared here, and
//! the handler touches nothing but an atomic (and `_exit`), which is all a
//! signal handler may safely do.

use std::ffi::c_int;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGKILL: i32 = 9;
pub const SIGTERM: i32 = 15;

/// The status of a process ended by a second signal.
const SECOND_SIGNAL_STATUS: c_int = 130;

/// How often the watcher looks at the pending signal.
const WATCH_POLL: Duration = Duration::from_millis(25);

/// The signal that interrupted the run (0 = none).
static PENDING: AtomicI32 = AtomicI32::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// `SIG_IGN`, the ignoring disposition, on every supported platform.
const SIG_IGN: usize = 1;
/// `EPERM`: the target exists but may not be signalled.
const EPERM: i32 = 1;

unsafe extern "C" {
    fn signal(signum: c_int, handler: usize) -> usize;
    fn kill(pid: c_int, sig: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
}

extern "C" fn on_signal(sig: c_int) {
    if PENDING.swap(sig, Ordering::SeqCst) != 0 {
        // SAFETY: `_exit` is async-signal-safe. A second signal means the
        // operator will not wait for the shutdown already under way.
        unsafe { _exit(SECOND_SIGNAL_STATUS) }
    }
}

/// Routes SIGINT, SIGTERM and SIGHUP to the pending-signal atomic. A signal
/// the process was started ignoring stays ignored. Idempotent.
pub fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let handler = on_signal as extern "C" fn(c_int) as usize;
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: `signal` with a handler that only stores to an atomic (or
        // calls `_exit`) is sound; the handler is a plain `extern "C"` fn
        // that lives for the whole program. Setting the signal to ignored
        // first reads the disposition the process started with.
        unsafe {
            if signal(sig, SIG_IGN) != SIG_IGN {
                signal(sig, handler);
            }
        }
    }
}

/// The pending signal, if one arrived since [`install`].
pub fn pending() -> Option<i32> {
    match PENDING.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

pub fn name(sig: i32) -> &'static str {
    match sig {
        SIGHUP => "SIGHUP",
        SIGINT => "SIGINT",
        SIGTERM => "SIGTERM",
        _ => "signal",
    }
}

/// Sends `sig` to process `pid`.
pub fn signal_pid(pid: u32, sig: i32) -> io::Result<()> {
    // pid 0 and 1 are never a child's, and a negative value would address a group
    if pid <= 1 || pid > i32::MAX as u32 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    send(pid as c_int, sig)
}

/// Sends `sig` to every process of the group `pgid`. Groups 0 and 1 are
/// refused: `kill(-1, …)` would mean "everything".
pub fn signal_group(pgid: u32, sig: i32) -> io::Result<()> {
    if pgid <= 1 || pgid > i32::MAX as u32 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    send(-(pgid as c_int), sig)
}

fn send(target: c_int, sig: i32) -> io::Result<()> {
    // SAFETY: a plain system call; a target that is gone is an error return,
    // not undefined behaviour.
    if unsafe { kill(target, sig) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether any member of the process group `pgid` still exists (signal 0:
/// the existence check). A member that has ended but is not yet reaped
/// still counts.
pub fn group_alive(pgid: u32) -> bool {
    exists(signal_group(pgid, 0))
}

/// Whether process `pid` still exists.
pub fn pid_alive(pid: u32) -> bool {
    exists(signal_pid(pid, 0))
}

fn exists(probe: io::Result<()>) -> bool {
    match probe {
        Ok(()) => true,
        Err(e) => e.raw_os_error() == Some(EPERM),
    }
}

/// A thread that sends one event on the scheduler's channel soon after a
/// signal arrives, so the scheduler wakes from waiting on its channel
/// instead of polling the atomic itself. It ends after sending, when the
/// receiver is gone, or when the watcher is dropped.
pub struct Watcher {
    stop: std::sync::Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching. `event` turns the signal number into the channel's
    /// event type. A signal that is already pending is sent at once.
    pub fn start<E, F>(tx: Sender<E>, event: F) -> Watcher
    where
        E: Send + 'static,
        F: Fn(i32) -> E + Send + 'static,
    {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                if let Some(sig) = pending() {
                    let _ = tx.send(event(sig));
                    return;
                }
                std::thread::park_timeout(WATCH_POLL);
            }
        });
        Watcher {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}
