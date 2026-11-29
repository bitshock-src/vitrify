//! Worktrees outside the repository: adding, resetting, listing, removing,
//! recovering, and what a session changed in one.

mod git_util;

use git_util::{git, repo, write};
use vitrify_cli::git::{Change, EntryKind, Repo, TreeEntry};

#[test]
fn a_worktree_is_added_detached_and_listed() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let path = fx.base().join("worktrees/repo-1/s0");
    let wt = repo.worktree_add(&path, &head).unwrap();
    assert_eq!(wt.path(), path);
    assert_eq!(wt.head().unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(path.join("README.md")).unwrap(),
        "hello\n"
    );

    let list = repo.worktrees().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].path, fx.root);
    assert_eq!(list[0].branch.as_deref(), Some("refs/heads/main"));
    assert_eq!(list[1].path, path);
    assert_eq!(list[1].head.as_deref(), Some(head.as_str()));
    assert_eq!(list[1].branch, None);
    assert!(!list[1].prunable && !list[1].locked && !list[1].bare);

    // a second add at the same path is refused, naming the fix
    let err = repo.worktree_add(&path, &head).unwrap_err();
    assert!(err.fix.unwrap().contains("remove"), "{}", err.detail);
    // the primary checkout is untouched
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}

#[test]
fn reset_moves_to_a_commit_and_keeps_ignored_files() {
    let fx = repo();
    fx.write(".gitignore", "target/\n");
    fx.write("src/a.rs", "a\n");
    let one = fx.commit_all("one");
    fx.write("src/a.rs", "a2\n");
    fx.write("src/b.rs", "b\n");
    let two = fx.commit_all("two");
    let repo = Repo::open(&fx.root).unwrap();
    let wt = repo.worktree_add(&fx.base().join("s0"), &one).unwrap();
    let p = wt.path().to_path_buf();

    write(&p, "src/a.rs", "edited by a session\n");
    write(&p, "scratch/untracked.txt", "x\n");
    write(&p, "target/build.out", "cache\n");
    // the checkout restores the ignore file before the clean reads it
    std::fs::remove_file(p.join(".gitignore")).unwrap();

    wt.reset(&two).unwrap();
    assert_eq!(wt.head().unwrap(), two);
    assert_eq!(std::fs::read_to_string(p.join("src/a.rs")).unwrap(), "a2\n");
    assert!(p.join("src/b.rs").exists());
    assert!(!p.join("scratch").exists(), "untracked files are removed");
    assert_eq!(
        std::fs::read_to_string(p.join("target/build.out")).unwrap(),
        "cache\n",
        "ignored files are kept"
    );
    assert_eq!(git(&p, &["status", "--porcelain"]), "");
}

#[test]
fn reset_clears_a_lock_a_crashed_git_left() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let wt = repo.worktree_add(&fx.base().join("s0"), &head).unwrap();
    let lock = fx.root.join(".git/worktrees/s0/index.lock");
    std::fs::write(&lock, "").unwrap();
    write(wt.path(), "README.md", "edited\n");
    wt.reset(&head).unwrap();
    assert!(!lock.exists());
    assert_eq!(
        std::fs::read_to_string(wt.path().join("README.md")).unwrap(),
        "hello\n"
    );
}

#[test]
fn changes_lists_edits_deletions_and_untracked_files_with_their_blobs() {
    let fx = repo();
    fx.write(".gitignore", "*.log\nbuild/\n");
    fx.write("src/a.rs", "a\n");
    fx.write("src/gone.rs", "gone\n");
    fx.write("tools/run.sh", "#!/bin/sh\n");
    let base = fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();
    let wt = repo.worktree_at(&fx.base().join("s0"), &base).unwrap();
    let p = wt.path().to_path_buf();
    assert!(wt.changes().unwrap().is_empty());

    write(&p, "src/a.rs", "a, edited\n");
    std::fs::remove_file(p.join("src/gone.rs")).unwrap();
    write(&p, "src/new dir/new.rs", "new\n");
    write(&p, "session.log", "ignored\n");
    write(&p, "build/out.o", "ignored\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run = p.join("tools/run.sh");
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let changes = wt.changes().unwrap();
    let names: Vec<&str> = changes.iter().map(Change::path).collect();
    #[cfg(unix)]
    assert_eq!(
        names,
        vec![
            "src/a.rs",
            "src/gone.rs",
            "src/new dir/new.rs",
            "tools/run.sh"
        ]
    );
    let put = |path: &str| match changes.iter().find(|c| c.path() == path) {
        Some(Change::Put(entry)) => entry.clone(),
        other => panic!("{path}: {other:?}"),
    };
    assert_eq!(put("src/a.rs").kind, EntryKind::Blob);
    #[cfg(unix)]
    assert_eq!(put("tools/run.sh").mode, TreeEntry::EXECUTABLE);
    assert!(changes.contains(&Change::Delete("src/gone.rs".into())));
    let mut reader = repo.blob_reader().unwrap();
    assert_eq!(
        reader.read(&put("src/a.rs").oid).unwrap().unwrap(),
        b"a, edited\n"
    );
    assert_eq!(
        reader
            .read(&put("src/new dir/new.rs").oid)
            .unwrap()
            .unwrap(),
        b"new\n"
    );

    // landing keeps the owned paths and builds a commit from them alone
    let owned: Vec<Change> = changes
        .into_iter()
        .filter(|c| c.path().starts_with("src/"))
        .collect();
    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.apply(&owned);
    let commit = b
        .commit(&[&base], "vitrify: generate x:U-001", &[])
        .unwrap();
    assert_eq!(
        fx.git(&["diff", "--name-status", &base, &commit]),
        "M\tsrc/a.rs\nD\tsrc/gone.rs\nA\tsrc/new dir/new.rs"
    );
    // listing again after a reset finds nothing
    wt.reset(&commit).unwrap();
    assert!(wt.changes().unwrap().is_empty());
}

#[test]
fn a_worktree_whose_directory_was_deleted_is_made_again() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let path = fx.base().join("pool/s1");
    repo.worktree_add(&path, &head).unwrap();
    std::fs::remove_dir_all(&path).unwrap();
    let list = repo.worktrees().unwrap();
    assert!(list[1].prunable, "{list:?}");

    // `worktree add` replaces the record of the missing directory
    let wt = repo.worktree_add(&path, &head).unwrap();
    assert_eq!(wt.head().unwrap(), head);
    let list = repo.worktrees().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert!(!list[1].prunable);

    // and `worktree_at` does the same
    std::fs::remove_dir_all(&path).unwrap();
    let wt = repo.worktree_at(&path, &head).unwrap();
    assert!(wt.path().join("README.md").exists());
    assert_eq!(repo.worktrees().unwrap().len(), 2);
}

#[test]
fn a_directory_left_without_its_record_is_made_again() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();

    // a directory git never knew
    let stray = fx.base().join("pool/s0");
    write(&stray, "leftover.txt", "x\n");
    let wt = repo.worktree_at(&stray, &head).unwrap();
    assert!(!stray.join("leftover.txt").exists());
    assert_eq!(wt.head().unwrap(), head);

    // a worktree whose record was pruned away
    let orphan = fx.base().join("pool/s1");
    repo.worktree_add(&orphan, &head).unwrap();
    std::fs::remove_dir_all(fx.root.join(".git/worktrees/s1")).unwrap();
    assert!(repo.worktree(&orphan).is_err());
    let wt = repo.worktree_at(&orphan, &head).unwrap();
    assert_eq!(wt.head().unwrap(), head);
    assert_eq!(git(&orphan, &["status", "--porcelain"]), "");
    assert_eq!(repo.worktrees().unwrap().len(), 3);

    // a valid one is reset in place, its ignored files kept
    fx.write(".gitignore", "cache/\n");
    let next = fx.commit_all("ignore cache");
    write(&orphan, "cache/keep", "k\n");
    let wt = repo.worktree_at(&orphan, &next).unwrap();
    assert_eq!(wt.head().unwrap(), next);
    assert!(orphan.join("cache/keep").exists());
    // a commit that does not exist is an error, and the worktree stays
    assert!(repo.worktree_at(&orphan, &"1".repeat(40)).is_err());
    assert!(orphan.join("cache/keep").exists());
}

#[test]
fn a_directory_holding_a_repository_is_never_removed() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let other = fx.base().join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q"]);
    let err = repo.worktree_at(&other, &head).unwrap_err();
    assert!(err.detail.contains("holds a git repository"), "{err}");
    assert!(other.join(".git").is_dir());
    let err = repo.worktree_at(&fx.root, &head).unwrap_err();
    assert!(err.detail.contains("holds a git repository"), "{err}");
    assert!(fx.root.join("README.md").exists());
}

#[test]
fn remove_and_prune_forget_worktrees() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let a = fx.base().join("a");
    let b = fx.base().join("b");
    let c = fx.base().join("c");
    repo.worktree_add(&a, &head).unwrap();
    repo.worktree_add(&b, &head).unwrap();
    repo.worktree_add(&c, &head).unwrap();
    write(&a, "dirty.txt", "x\n");

    repo.worktree_remove(&a).unwrap();
    assert!(!a.exists());
    // already gone: the record is pruned
    std::fs::remove_dir_all(&b).unwrap();
    repo.worktree_remove(&b).unwrap();
    // nothing there at all
    repo.worktree_remove(&fx.base().join("never")).unwrap();
    let list = repo.worktrees().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");

    std::fs::remove_dir_all(&c).unwrap();
    repo.worktree_prune().unwrap();
    assert_eq!(repo.worktrees().unwrap().len(), 1);
}

#[test]
fn worktrees_are_made_side_by_side() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let base = fx.base();
    std::thread::scope(|s| {
        for i in 0..6 {
            let repo = &repo;
            let path = base.join(format!("pool/s{i}"));
            let head = head.clone();
            s.spawn(move || repo.worktree_at(&path, &head).unwrap());
        }
    });
    let list = repo.worktrees().unwrap();
    assert_eq!(list.len(), 7, "{list:?}");
    for i in 0..6 {
        let wt = repo.worktree(&base.join(format!("pool/s{i}"))).unwrap();
        assert_eq!(wt.head().unwrap(), head);
    }
}

#[test]
fn worktrees_can_be_opened_and_reset_from_a_linked_worktree() {
    let fx = repo();
    let head = fx.head();
    let linked = fx.base().join("linked");
    fx.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        linked.to_str().unwrap(),
    ]);
    let repo = Repo::open(&linked).unwrap();
    let wt = repo.worktree_at(&fx.base().join("s0"), &head).unwrap();
    assert_eq!(wt.head().unwrap(), head);
    assert_eq!(repo.worktrees().unwrap()[0].path, fx.root);
}
