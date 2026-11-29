//! The session pool of worktrees, the test checkouts, and the command
//! token pool.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::exec::RunCtx;
use super::job::{Oid, RepoLock};
use crate::git::{self, Repo, Worktree};

/// How often a waiter that can be told to stop looks at its stop condition.
const POLL: Duration = Duration::from_millis(50);

/// The tokens of the run's commands: `run.jobs` of them, one held by each
/// command while it runs. A caller waits for a token under a priority key of
/// its own type; the greatest key is served first and equal keys in the
/// order they arrived. Only the first in line takes a free token. A token
/// goes back when it is dropped, on every path out, a panic included.
///
/// A clone is another handle on the same pool, so threads share one by
/// cloning it.
pub struct CommandPool<K: Ord> {
    inner: Arc<Inner<K>>,
}

impl<K: Ord> Clone for CommandPool<K> {
    fn clone(&self) -> Self {
        CommandPool {
            inner: Arc::clone(&self.inner),
        }
    }
}

struct Inner<K: Ord> {
    size: usize,
    state: Mutex<State<K>>,
    turn: Condvar,
}

struct State<K: Ord> {
    /// Tokens out now.
    held: usize,
    /// The next arrival's ticket.
    next: u64,
    /// Who waits, in the order they are to be served: greatest key first,
    /// then lowest ticket.
    waiting: BTreeSet<(Reverse<K>, u64)>,
}

/// One token, held until it is dropped.
pub struct Token<K: Ord> {
    inner: Arc<Inner<K>>,
}

impl<K: Ord> Drop for Token<K> {
    fn drop(&mut self) {
        let mut state = self.inner.lock();
        state.held = state.held.saturating_sub(1);
        drop(state);
        self.inner.turn.notify_all();
    }
}

impl<K: Ord> Inner<K> {
    /// The state, even if a thread panicked holding the lock: the counts only
    /// ever change whole, so what it holds is consistent.
    fn lock(&self) -> MutexGuard<'_, State<K>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<K: Ord> CommandPool<K> {
    /// A pool of `size` tokens, at least one.
    pub fn new(size: usize) -> Self {
        CommandPool {
            inner: Arc::new(Inner {
                size: size.max(1),
                state: Mutex::new(State {
                    held: 0,
                    next: 0,
                    waiting: BTreeSet::new(),
                }),
                turn: Condvar::new(),
            }),
        }
    }

    /// A pool for the setting `run.jobs`: 0 means one token per core.
    pub fn from_jobs(jobs: usize) -> Self {
        let size = if jobs == 0 {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        } else {
            jobs
        };
        Self::new(size)
    }

    pub fn size(&self) -> usize {
        self.inner.size
    }

    /// Tokens out now.
    pub fn held(&self) -> usize {
        self.inner.lock().held
    }

    /// Callers waiting for a token now.
    pub fn waiting(&self) -> usize {
        self.inner.lock().waiting.len()
    }

    /// Blocks until a token is free and this caller is first in line.
    pub fn acquire(&self, key: K) -> Token<K> {
        match self.wait_for(key, None) {
            Some(token) => token,
            None => unreachable!("a wait with no stop condition ends with a token"),
        }
    }

    /// Like [`acquire`](Self::acquire), but gives up with `None` as soon as
    /// `stop` says so: a run that is stopping does not queue for work it will
    /// not do. `stop` is looked at every 50 ms and whenever the queue moves.
    pub fn acquire_unless(&self, key: K, stop: &dyn Fn() -> bool) -> Option<Token<K>> {
        self.wait_for(key, Some(stop))
    }

    fn wait_for(&self, key: K, stop: Option<&dyn Fn() -> bool>) -> Option<Token<K>> {
        let inner = &self.inner;
        let mut state = inner.lock();
        let ticket = state.next;
        state.next += 1;
        state.waiting.insert((Reverse(key), ticket));
        // whoever was first in line may not be any more
        inner.turn.notify_all();
        loop {
            let first = state.waiting.first().map(|(_, t)| *t) == Some(ticket);
            if first && state.held < inner.size {
                state.waiting.pop_first();
                state.held += 1;
                drop(state);
                // the next in line may find a token free too
                inner.turn.notify_all();
                return Some(Token {
                    inner: Arc::clone(inner),
                });
            }
            if stop.is_some_and(|stop| stop()) {
                state.waiting.retain(|(_, t)| *t != ticket);
                drop(state);
                // whoever was behind this waiter may now be first
                inner.turn.notify_all();
                return None;
            }
            state = match stop {
                Some(_) => {
                    inner
                        .turn
                        .wait_timeout(state, POLL)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => inner.turn.wait(state).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

// ---------------------------------------------------------------- worktrees

/// Where the session pool and the test checkouts live: `run.worktree_dir`
/// when set, else `<home>/worktrees/<dirname>-<12 hex>`, the hex the start
/// of the SHA-256 of the primary checkout's path, so two clones of one
/// repository never share a pool.
pub fn worktree_dir(setting: &str, home: &Path, primary: &Path) -> PathBuf {
    if !setting.is_empty() {
        return PathBuf::from(setting);
    }
    let name = primary
        .file_name()
        .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
    let digest = Sha256::digest(primary.as_os_str().as_encoded_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    crate::home::worktrees_dir(home).join(format!("{name}-{}", &hex[..12]))
}

/// A lock that a panic does not poison for good: what it guards is a
/// directory, which the next holder resets anyway.
fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The worktree at `path`, reset to `commit`. An existing worktree is reset
/// outside the repository lock; making one (which also forgets git's record
/// of a directory that is gone, and replaces a directory git has no record
/// of) happens under it.
fn checkout_at(repo: &Repo, lock: &RepoLock, path: &Path, commit: &str) -> git::Result<Worktree> {
    if let Ok(wt) = repo.worktree(path)
        && wt.reset(commit).is_ok()
    {
        return Ok(wt);
    }
    let _guard = hold(lock);
    repo.worktree_at(path, commit)
}

/// The session pool: one detached worktree per worker slot, `<dir>/s<slot>`,
/// kept across runs and reset before each session.
pub struct SessionPool {
    dir: PathBuf,
    /// One per slot, held while the slot's worktree is made or reset.
    slots: Vec<Mutex<()>>,
}

impl SessionPool {
    /// A pool of `workers` slots (at least one) under `dir`; nothing is made
    /// on disk until a slot is checked out or [`fill`](Self::fill)ed.
    pub fn new(dir: PathBuf, workers: usize) -> SessionPool {
        SessionPool {
            dir,
            slots: (0..workers.max(1)).map(|_| Mutex::new(())).collect(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn workers(&self) -> usize {
        self.slots.len()
    }

    /// `<dir>/s<slot>`.
    pub fn path(&self, slot: usize) -> PathBuf {
        self.dir.join(format!("s{slot}"))
    }

    /// Slot `slot`'s worktree, reset to `base`; made first when its
    /// directory or git's record of it is gone.
    pub fn checkout(&self, ctx: &RunCtx, slot: usize, base: &Oid) -> anyhow::Result<PathBuf> {
        self.checkout_with(&ctx.repo, &ctx.lock, slot, base)
    }

    /// [`checkout`](Self::checkout) with the repository and its lock given.
    pub fn checkout_with(
        &self,
        repo: &Repo,
        lock: &RepoLock,
        slot: usize,
        base: &str,
    ) -> anyhow::Result<PathBuf> {
        let Some(mutex) = self.slots.get(slot) else {
            anyhow::bail!(
                "slot {slot} is not in a pool of {} workers",
                self.slots.len()
            );
        };
        let _slot = hold(mutex);
        let path = self.path(slot);
        checkout_at(repo, lock, &path, base)?;
        Ok(path)
    }

    /// Makes the worktree of every slot that has none, side by side, at
    /// `base`, under one hold of the repository lock: a cold pool then costs
    /// the first session one `worktree add`, not one per slot. A slot being
    /// checked out meanwhile is left to that checkout. Every slot is tried;
    /// the first error is returned.
    pub fn fill(&self, repo: &Repo, lock: &RepoLock, base: &str) -> anyhow::Result<()> {
        let missing: Vec<usize> = (0..self.slots.len())
            .filter(|&s| repo.worktree(&self.path(s)).is_err())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let _guard = hold(lock);
        let errors: Vec<git::GitError> = std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .iter()
                .map(|&s| {
                    let (mutex, path) = (&self.slots[s], self.path(s));
                    scope.spawn(move || {
                        // a slot held now is a checkout waiting for this
                        // lock: it makes its own worktree once the lock is free
                        let _slot = mutex.try_lock().ok()?;
                        repo.worktree_at(&path, base).err()
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        });
        match errors.into_iter().next() {
            Some(err) => Err(err.into()),
            None => Ok(()),
        }
    }
}

/// The test checkouts: one detached worktree per SDD, `<dir>/test-<slug>`,
/// kept across runs with their ignored files, so Bootstrap and Build are
/// incremental from pass to pass.
pub struct TestCheckouts {
    dir: PathBuf,
    /// One per SDD, held while its checkout is made or reset.
    held: Mutex<BTreeMap<String, Arc<Mutex<()>>>>,
}

impl TestCheckouts {
    pub fn new(dir: PathBuf) -> TestCheckouts {
        TestCheckouts {
            dir,
            held: Mutex::new(BTreeMap::new()),
        }
    }

    /// `<dir>/test-<slug>`.
    pub fn path(&self, sdd: &str) -> PathBuf {
        self.dir.join(format!("test-{sdd}"))
    }

    /// SDD `sdd`'s checkout, reset to `commit`; made first when its
    /// directory or git's record of it is gone.
    pub fn checkout(&self, ctx: &RunCtx, sdd: &str, commit: &Oid) -> anyhow::Result<PathBuf> {
        self.checkout_with(&ctx.repo, &ctx.lock, sdd, commit)
    }

    /// [`checkout`](Self::checkout) with the repository and its lock given.
    pub fn checkout_with(
        &self,
        repo: &Repo,
        lock: &RepoLock,
        sdd: &str,
        commit: &str,
    ) -> anyhow::Result<PathBuf> {
        let mutex = Arc::clone(hold(&self.held).entry(sdd.to_string()).or_default());
        let _sdd = hold(&mutex);
        let path = self.path(sdd);
        checkout_at(repo, lock, &path, commit)?;
        Ok(path)
    }
}
