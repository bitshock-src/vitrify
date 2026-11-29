//! The session pool and the test checkouts: where they live, making and
//! resetting them, filling a cold pool, and slots whose directory or record
//! is gone.

mod git_util;

use std::path::Path;
use std::sync::{Arc, Mutex};

use git_util::{git, repo, write};
use vitrify_cli::engine::job::{Guarded, RepoLock};
use vitrify_cli::engine::pool::{SessionPool, TestCheckouts, worktree_dir};
use vitrify_cli::git::Repo;

fn lock() -> RepoLock {
    Arc::new(Mutex::new(Guarded {
        work: String::new(),
        seq: 0,
        tip: String::new(),
    }))
}

fn head_of(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

#[test]
fn the_default_directory_is_under_the_home_named_by_the_primary_checkout() {
    let home = Path::new("/tmp/vhome");
    let a = worktree_dir("", home, Path::new("/src/one/calc"));
    let b = worktree_dir("", home, Path::new("/src/two/calc"));
    assert_eq!(a.parent().unwrap(), home.join("worktrees"));
    let name = a.file_name().unwrap().to_str().unwrap();
    let (stem, hex) = name.split_once('-').unwrap();
    assert_eq!(stem, "calc");
    assert_eq!(hex.len(), 12);
    assert!(hex.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b, "two clones never share a pool");
    assert_eq!(a, worktree_dir("", home, Path::new("/src/one/calc")));
    assert_eq!(
        worktree_dir("/elsewhere/wt", home, Path::new("/src/one/calc")),
        Path::new("/elsewhere/wt")
    );
}

#[test]
fn a_slot_is_made_at_its_base_then_reset_keeping_ignored_files() {
    let fx = repo();
    fx.write(".gitignore", "target/\n");
    let one = fx.commit_all("one");
    fx.write("src/a.rs", "a\n");
    let two = fx.commit_all("two");
    let repo = Repo::open(&fx.root).unwrap();
    let lock = lock();
    let pool = SessionPool::new(fx.base().join("wt"), 2);

    let s1 = pool.checkout_with(&repo, &lock, 1, &one).unwrap();
    assert_eq!(s1, fx.base().join("wt/s1"));
    assert_eq!(head_of(&s1), one);
    write(&s1, "target/cache", "kept\n");
    write(&s1, "scratch.txt", "dropped\n");
    write(&s1, "README.md", "edited\n");

    assert_eq!(pool.checkout_with(&repo, &lock, 1, &two).unwrap(), s1);
    assert_eq!(head_of(&s1), two);
    assert!(s1.join("src/a.rs").exists());
    assert!(s1.join("target/cache").exists());
    assert!(!s1.join("scratch.txt").exists());
    assert_eq!(
        std::fs::read_to_string(s1.join("README.md")).unwrap(),
        "hello\n"
    );
    assert!(
        pool.checkout_with(&repo, &lock, 2, &two).is_err(),
        "a pool of 2 has slots 0 and 1"
    );
    // the primary checkout is untouched
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_slot_whose_directory_or_record_is_gone_is_made_again() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let lock = lock();
    let pool = SessionPool::new(fx.base().join("wt"), 2);
    let s0 = pool.checkout_with(&repo, &lock, 0, &head).unwrap();
    let s1 = pool.checkout_with(&repo, &lock, 1, &head).unwrap();

    // the directory removed by hand: git still holds its record
    std::fs::remove_dir_all(&s0).unwrap();
    assert_eq!(pool.checkout_with(&repo, &lock, 0, &head).unwrap(), s0);
    assert_eq!(head_of(&s0), head);

    // the record pruned away while the directory stays
    let record = fx.root.join(".git/worktrees/s1");
    assert!(record.exists());
    std::fs::remove_dir_all(&record).unwrap();
    assert_eq!(pool.checkout_with(&repo, &lock, 1, &head).unwrap(), s1);
    assert_eq!(head_of(&s1), head);

    let listed = fx.git(&["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 3, "{listed}");
}

#[test]
fn fill_makes_every_missing_slot_side_by_side() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let lock = lock();
    let pool = SessionPool::new(fx.base().join("wt"), 6);
    let s2 = pool.checkout_with(&repo, &lock, 2, &head).unwrap();
    write(&s2, "busy.txt", "a session's work\n");

    pool.fill(&repo, &lock, &head).unwrap();
    for slot in 0..6 {
        assert_eq!(head_of(&pool.path(slot)), head, "slot {slot}");
    }
    assert!(
        s2.join("busy.txt").exists(),
        "an existing slot is not touched"
    );
    // a full pool fills at no cost
    pool.fill(&repo, &lock, &head).unwrap();
    let listed = fx.git(&["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 7, "{listed}");
}

#[test]
fn checkouts_from_many_threads_share_the_lock() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let lock = lock();
    let pool = SessionPool::new(fx.base().join("wt"), 4);
    std::thread::scope(|s| {
        for slot in 0..4 {
            let (repo, lock, pool, head) = (&repo, &lock, &pool, &head);
            s.spawn(move || pool.checkout_with(repo, lock, slot, head).unwrap());
        }
        s.spawn(|| pool.fill(&repo, &lock, &head).unwrap());
    });
    for slot in 0..4 {
        assert_eq!(head_of(&pool.path(slot)), head);
    }
}

#[test]
fn test_checkouts_are_one_per_sdd() {
    let fx = repo();
    let one = fx.head();
    fx.write("src/b.rs", "b\n");
    let two = fx.commit_all("two");
    let repo = Repo::open(&fx.root).unwrap();
    let lock = lock();
    let tests = TestCheckouts::new(fx.base().join("wt"));
    let calc = tests.checkout_with(&repo, &lock, "calc", &one).unwrap();
    assert_eq!(calc, fx.base().join("wt/test-calc"));
    let api = tests.checkout_with(&repo, &lock, "api", &two).unwrap();
    assert_eq!((head_of(&calc), head_of(&api)), (one.clone(), two.clone()));
    std::fs::remove_dir_all(&calc).unwrap();
    tests.checkout_with(&repo, &lock, "calc", &two).unwrap();
    assert_eq!(head_of(&calc), two);
}
