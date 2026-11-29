//! `.vitrify/run.lock`: one run per repository. The run holds an exclusive
//! lock on the file from before its first step until it exits, and the
//! operating system frees it if the run dies, so a free lock means no run.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

use super::runs::{ensure_vitrify_dir, lock_path};
use crate::exit;

/// The held lock; dropping it, or the process ending, frees it.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// Takes the lock, creating `.vitrify/` and its `.gitignore` first.
    /// Refuses when another run holds it.
    pub fn acquire(root: &Path) -> anyhow::Result<RunLock> {
        ensure_vitrify_dir(root)?;
        let path = lock_path(root);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| {
                exit::fail(
                    exit::ERROR,
                    format!("cannot open {}: {e}", path.display()),
                    "check the permissions of .vitrify/",
                )
            })?;
        match file.try_lock() {
            Ok(()) => Ok(RunLock { _file: file }),
            Err(TryLockError::WouldBlock) => {
                Err(exit::refuse("a run is in progress", "vitrify status"))
            }
            Err(TryLockError::Error(e)) => Err(exit::fail(
                exit::ERROR,
                format!("cannot lock {}: {e}", path.display()),
                "use a filesystem that supports file locks",
            )),
        }
    }
}

/// Whether a run holds the lock now. A repository that never had a run has
/// no lock file and so no run.
pub fn is_held(root: &Path) -> bool {
    let Ok(file) = File::open(lock_path(root)) else {
        return false;
    };
    // a shared lock conflicts with the run's exclusive one and with nothing else
    matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
}
