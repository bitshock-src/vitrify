//! Child processes of a run: an SDD's shell commands (`sh -c`) and the
//! harness sessions (a program and its arguments).
//!
//! Every child gets a process group of its own, so a stop reaches it and
//! everything it started and the terminal's Ctrl-C reaches only vitrify; a
//! fresh `TMPDIR` under a scratch root, removed when the child has ended, so
//! commands that run side by side never share a temp directory; and log files
//! its stdout and stderr go to as they are written. Standard input, when
//! given, is written from a thread, so a full pipe never blocks the caller
//! and a prompt of any size reaches the child.
//!
//! [`Spec::spawn`] starts the child and returns a [`Running`]; any thread
//! may stop it through a [`KillHandle`] while another waits in
//! [`Running::wait`]. A stop and a timeout both end the group the same way:
//! `SIGTERM`, a short grace, then `SIGKILL`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::signals;

/// Lines kept from the end of a failing step's output.
pub const TAIL_LINES: usize = 200;
/// Bytes kept from the end of a failing step's output.
pub const TAIL_BYTES: usize = 16 * 1024;
/// How long a group gets after `SIGTERM` before `SIGKILL`.
pub const DEFAULT_GRACE: Duration = Duration::from_secs(2);

/// The longest wait between two looks at a running child.
const MAX_NAP: Duration = Duration::from_millis(20);

/// What to run.
#[derive(Debug, Clone)]
pub enum Program {
    /// `sh -c <command>`.
    Shell(String),
    /// A program and its arguments, run without a shell.
    Exec {
        program: OsString,
        args: Vec<OsString>,
    },
}

/// A child to start.
#[derive(Debug, Clone)]
pub struct Spec {
    pub program: Program,
    pub cwd: PathBuf,
    /// Extra environment, set on top of the inherited one.
    pub env: Vec<(OsString, OsString)>,
    /// Bytes written to the child's standard input; without them it reads
    /// from nothing.
    pub stdin: Option<Vec<u8>>,
    /// The directory the child's own `TMPDIR` is made under. Sockets live
    /// under `TMPDIR` and their paths are length-limited, so keep it short.
    pub scratch: PathBuf,
    /// Where standard output goes (and standard error too, without
    /// `stderr_log`, interleaved in the order written).
    pub stdout_log: PathBuf,
    pub stderr_log: Option<PathBuf>,
    pub timeout: Option<Duration>,
    /// The time between `SIGTERM` and `SIGKILL`.
    pub grace: Duration,
}

impl Spec {
    /// An SDD command: `sh -c <command>` in `cwd`, output (both streams) in `log`.
    pub fn shell(command: &str, cwd: &Path, scratch: &Path, log: &Path) -> Spec {
        Spec::new(Program::Shell(command.to_string()), cwd, scratch, log)
    }

    /// A harness session: `program args…` in `cwd`, standard output in
    /// `stdout_log`; give it `.stderr_log(…)` to keep standard error apart.
    pub fn exec<I, S>(program: &str, args: I, cwd: &Path, scratch: &Path, stdout_log: &Path) -> Spec
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let program = Program::Exec {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
        };
        Spec::new(program, cwd, scratch, stdout_log)
    }

    fn new(program: Program, cwd: &Path, scratch: &Path, stdout_log: &Path) -> Spec {
        Spec {
            program,
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
            stdin: None,
            scratch: scratch.to_path_buf(),
            stdout_log: stdout_log.to_path_buf(),
            stderr_log: None,
            timeout: None,
            grace: DEFAULT_GRACE,
        }
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Spec {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn stdin(mut self, bytes: Vec<u8>) -> Spec {
        self.stdin = Some(bytes);
        self
    }

    pub fn stderr_log(mut self, path: &Path) -> Spec {
        self.stderr_log = Some(path.to_path_buf());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Spec {
        self.timeout = Some(timeout);
        self
    }

    pub fn grace(mut self, grace: Duration) -> Spec {
        self.grace = grace;
        self
    }

    /// Starts the child in a process group of its own.
    pub fn spawn(self) -> io::Result<Running> {
        let tmp = TmpDir::make(&self.scratch)?;
        let out = create_log(&self.stdout_log)?;
        let err = match &self.stderr_log {
            Some(path) => create_log(path)?,
            // one open file, so the two streams share an offset and interleave
            None => out.try_clone()?,
        };
        let mut command = match &self.program {
            Program::Shell(text) => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(text);
                c
            }
            Program::Exec { program, args } => {
                let mut c = Command::new(program);
                c.args(args);
                c
            }
        };
        command
            .current_dir(&self.cwd)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .env("TMPDIR", &tmp.path)
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .process_group(0);
        let started = Instant::now();
        let mut child = command.spawn()?;
        if let (Some(bytes), Some(mut pipe)) = (self.stdin, child.stdin.take()) {
            // detached: it ends when the bytes are written or the pipe breaks
            // (the child exited or was stopped without reading them all)
            std::thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            });
        }
        Ok(Running {
            child: Some(child),
            started,
            deadline: self.timeout.map(|t| started + t),
            grace: self.grace,
            stop: Arc::new(AtomicBool::new(false)),
            _tmp: tmp,
        })
    }

    /// Starts the child and waits for it.
    pub fn run(self) -> io::Result<Outcome> {
        self.spawn()?.wait()
    }
}

fn create_log(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    File::create(path)
}

/// A private temp directory, removed when dropped.
struct TmpDir {
    path: PathBuf,
}

impl TmpDir {
    fn make(scratch: &Path) -> io::Result<TmpDir> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(scratch)?;
        let path = scratch.join(format!(
            "{:x}-{:x}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(TmpDir { path })
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Stops the child it was taken from. Cloneable and usable from any thread;
/// the thread in [`Running::wait`] carries the stop out within a few
/// milliseconds. Stopping a child that has already ended does nothing.
#[derive(Debug, Clone)]
pub struct KillHandle {
    stop: Arc<AtomicBool>,
}

impl KillHandle {
    pub fn kill(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A child that has been started.
pub struct Running {
    child: Option<Child>,
    started: Instant,
    deadline: Option<Instant>,
    grace: Duration,
    stop: Arc<AtomicBool>,
    _tmp: TmpDir,
}

/// How a child ended.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub status: ExitStatus,
    pub duration: Duration,
    /// Stopped because `timeout` passed.
    pub timed_out: bool,
    /// Stopped through a [`KillHandle`].
    pub killed: bool,
}

impl Outcome {
    /// Exited by itself with status 0.
    pub fn success(&self) -> bool {
        self.status.success() && !self.timed_out && !self.killed
    }

    /// The exit status, if it exited rather than died by a signal.
    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }
}

impl Running {
    /// The child's process id, which is also its process group's id.
    pub fn pgid(&self) -> u32 {
        self.child.as_ref().map_or(0, Child::id)
    }

    pub fn kill_handle(&self) -> KillHandle {
        KillHandle {
            stop: Arc::clone(&self.stop),
        }
    }

    /// Waits for the child to end, on its own, by timeout or by a stop. The
    /// private temp directory is removed before this returns.
    pub fn wait(mut self) -> io::Result<Outcome> {
        let Some(mut child) = self.child.take() else {
            return Err(io::Error::other("the child was already waited for"));
        };
        let pgid = child.id();
        let (mut timed_out, mut killed) = (false, false);
        let mut nap = Duration::from_millis(1);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => {
                    let _ = signals::signal_group(pgid, signals::SIGKILL);
                    return Err(e);
                }
            }
            if self.stop.load(Ordering::SeqCst) {
                killed = true;
            } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
                timed_out = true;
            }
            if killed || timed_out {
                break end_group(&mut child, self.grace)?;
            }
            std::thread::sleep(nap);
            nap = (nap * 2).min(MAX_NAP);
        };
        Ok(Outcome {
            status,
            duration: self.started.elapsed(),
            timed_out,
            killed,
        })
    }
}

impl Drop for Running {
    /// A child never waited for is stopped, not left running.
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = end_group(&mut child, Duration::ZERO);
        }
    }
}

/// `SIGTERM` to the child's group, `SIGKILL` once `grace` has passed with
/// anything of it still alive, and the child's status.
fn end_group(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    let pgid = child.id();
    let _ = signals::signal_group(pgid, signals::SIGTERM);
    let until = Instant::now() + grace;
    let mut status = None;
    loop {
        if status.is_none() {
            status = child.try_wait()?;
        }
        // the group's id outlives its leader while any member runs
        if status.is_some() && !signals::group_alive(pgid) {
            break;
        }
        if Instant::now() >= until {
            let _ = signals::signal_group(pgid, signals::SIGKILL);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    match status {
        Some(status) => Ok(status),
        None => child.wait(),
    }
}

/// The last [`TAIL_LINES`] lines of `path`, at most [`TAIL_BYTES`] bytes. A
/// file that is missing or unreadable gives an empty string.
pub fn tail_file(path: &Path) -> String {
    tail_file_within(path, TAIL_LINES, TAIL_BYTES)
}

/// The last `lines` lines of `path`, at most `bytes` bytes, whole lines
/// unless a single line is longer than `bytes`. Reads only the end of the file.
pub fn tail_file_within(path: &Path, lines: usize, bytes: usize) -> String {
    let read = || -> io::Result<(Vec<u8>, bool)> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let from = len.saturating_sub(bytes as u64);
        file.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::new();
        file.take(bytes as u64).read_to_end(&mut buf)?;
        Ok((buf, from > 0))
    };
    match read() {
        Ok((buf, cut)) => tail_bytes(&buf, cut, lines, bytes),
        Err(_) => String::new(),
    }
}

/// The last `lines` lines of `text`, at most `bytes` bytes, whole lines
/// unless a single line is longer than `bytes`.
pub fn tail(text: &str, lines: usize, bytes: usize) -> String {
    tail_bytes(text.as_bytes(), false, lines, bytes)
}

/// `buf` is the end of some output; `cut` says its start is not the output's
/// start, so the first line may be partial.
fn tail_bytes(buf: &[u8], cut: bool, lines: usize, bytes: usize) -> String {
    let mut buf = buf;
    let mut cut = cut;
    if buf.len() > bytes {
        buf = &buf[buf.len() - bytes..];
        cut = true;
    }
    let text = String::from_utf8_lossy(buf);
    let mut all: Vec<&str> = text.lines().collect();
    // a partial first line is dropped, unless it is all there is
    if cut && all.len() > 1 {
        all.remove(0);
    }
    let start = all.len().saturating_sub(lines);
    let mut out = all[start..].join("\n");
    if out.len() > bytes {
        let mut from = out.len() - bytes;
        while !out.is_char_boundary(from) {
            from += 1;
        }
        out = out[from..].to_string();
    }
    out
}
