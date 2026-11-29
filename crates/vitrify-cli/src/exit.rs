//! Exit statuses, and the error that carries one. `main` is the only place
//! that turns either into a process exit.

use std::fmt::Display;

/// The command did what it says.
pub const OK: u8 = 0;
/// An error: git, I/O or anything unexpected. Its cause is the last line of stderr.
pub const ERROR: u8 = 1;
/// Findings, a failed check, changes not applied, or a run that ended `Blocked.`
pub const FINDINGS: u8 = 2;
/// Refused: a precondition does not hold, or a file is in the way.
pub const REFUSED: u8 = 3;
/// Stopped by a signal.
pub const INTERRUPTED: u8 = 130;

/// An error with its exit status. The message is printed whole as the last
/// line of stderr, so it carries its own `error: ` prefix and its fix.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Exit {
    pub code: u8,
    pub message: String,
}

impl Exit {
    pub fn new(code: u8, message: impl Into<String>) -> Exit {
        Exit {
            code,
            message: message.into(),
        }
    }
}

/// `error: <cause> → <fix>` with exit status 3.
pub fn refuse(cause: impl Display, fix: impl Display) -> anyhow::Error {
    Exit::new(REFUSED, format!("error: {cause} → {fix}")).into()
}

/// `error: <cause> → <fix>` with the given exit status.
pub fn fail(code: u8, cause: impl Display, fix: impl Display) -> anyhow::Error {
    Exit::new(code, format!("error: {cause} → {fix}")).into()
}

/// Prints an error as the last line of stderr and returns its exit status.
pub fn report(err: &anyhow::Error) -> u8 {
    match err.downcast_ref::<Exit>() {
        Some(exit) => {
            eprintln!("{}", exit.message);
            exit.code
        }
        None => {
            eprintln!("error: {err:#}");
            ERROR
        }
    }
}
