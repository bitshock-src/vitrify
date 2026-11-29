//! Opening a repository, reading refs and moving them by compare-and-swap.

mod git_util;

use git_util::{git, is_oid, repo};
use vitrify_cli::git::{self, MIN_VERSION, RefUpdate, Repo};

#[test]
fn open_finds_the_toplevel_and_git_dirs_from_anywhere_in_the_checkout() {
    let fx = repo();
    fx.write("src/deep/x.rs", "x\n");
    for dir in [fx.root.clone(), fx.root.join("src/deep")] {
        let repo = Repo::open(&dir).unwrap();
        assert_eq!(repo.toplevel(), fx.root);
        assert_eq!(repo.git_dir(), fx.root.join(".git"));
        assert_eq!(repo.common_dir(), fx.root.join(".git"));
        assert_eq!(repo.primary_checkout().unwrap(), Some(fx.root.clone()));
    }
}

#[test]
fn open_works_from_a_linked_worktree() {
    let fx = repo();
    let wt = fx.base().join("linked");
    fx.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    let repo = Repo::open(&wt).unwrap();
    assert_eq!(repo.toplevel(), wt);
    assert_eq!(repo.git_dir(), fx.root.join(".git/worktrees/linked"));
    assert_eq!(repo.common_dir(), fx.root.join(".git"));
    assert_eq!(repo.primary_checkout().unwrap(), Some(fx.root.clone()));
    // the primary checkout's branch, not the worktree's detached HEAD
    assert_eq!(repo.primary_branch().unwrap().as_deref(), Some("main"));
}

#[test]
fn primary_branch_is_none_when_detached() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    assert_eq!(repo.primary_branch().unwrap().as_deref(), Some("main"));
    fx.git(&["checkout", "-q", "-b", "feature"]);
    assert_eq!(repo.primary_branch().unwrap().as_deref(), Some("feature"));
    fx.git(&["checkout", "-q", "--detach"]);
    assert_eq!(repo.primary_branch().unwrap(), None);
}

#[test]
fn open_refuses_a_directory_outside_a_repository_naming_a_fix() {
    let tmp = tempfile::TempDir::new().unwrap();
    let err = Repo::open(tmp.path()).unwrap_err();
    assert!(err.command.starts_with("rev-parse"), "{err}");
    assert!(err.detail.contains("not a git repository"), "{err}");
    assert!(
        err.to_string()
            .contains("→ run vitrify inside a git repository")
    );

    let bare = tmp.path().join("bare.git");
    git(
        tmp.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    let err = Repo::open(&bare).unwrap_err();
    assert!(
        err.fix
            .as_deref()
            .unwrap()
            .contains("not in a bare repository"),
        "{err}"
    );
}

#[test]
fn rev_parse_resolves_or_says_none() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    let head = repo.rev_parse("HEAD").unwrap().unwrap();
    assert!(is_oid(&head));
    assert_eq!(head, fx.head());
    assert_eq!(
        repo.rev_parse("refs/heads/main^{commit}").unwrap(),
        Some(head)
    );
    assert_eq!(repo.rev_parse("refs/heads/nothing").unwrap(), None);
    assert!(repo.rev_parse("--all").is_err());
}

#[test]
fn is_ancestor_follows_history() {
    let fx = repo();
    let first = fx.head();
    fx.write("a.txt", "a\n");
    let second = fx.commit_all("second");
    let repo = Repo::open(&fx.root).unwrap();
    assert!(repo.is_ancestor(&first, &second).unwrap());
    assert!(repo.is_ancestor(&second, &second).unwrap());
    assert!(!repo.is_ancestor(&second, &first).unwrap());
    let bogus = "1".repeat(40);
    assert!(repo.is_ancestor(&bogus, &second).is_err());
}

#[test]
fn origin_url_is_read_when_there_is_one() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    assert_eq!(repo.origin_url().unwrap(), None);
    fx.git(&["remote", "add", "origin", "https://example.com/r.git"]);
    assert_eq!(
        repo.origin_url().unwrap().as_deref(),
        Some("https://example.com/r.git")
    );
}

#[test]
fn the_git_on_path_is_new_enough() {
    let v = git::version().unwrap();
    assert!(v >= MIN_VERSION, "{v}");
    v.require().unwrap();
}

#[test]
fn update_ref_is_a_compare_and_swap() {
    let fx = repo();
    let first = fx.head();
    fx.write("a.txt", "a\n");
    let second = fx.commit_all("second");
    let repo = Repo::open(&fx.root).unwrap();
    let work = "refs/vitrify/work";

    assert_eq!(repo.create_ref(work, &first).unwrap(), RefUpdate::Updated);
    assert_eq!(
        repo.create_ref(work, &second).unwrap(),
        RefUpdate::Moved {
            current: Some(first.clone())
        }
    );
    assert_eq!(
        repo.update_ref(work, &second, &first).unwrap(),
        RefUpdate::Updated
    );
    // the swap from `first` is lost: the ref is at `second` now
    assert_eq!(
        repo.update_ref(work, &first, &first).unwrap(),
        RefUpdate::Moved {
            current: Some(second.clone())
        }
    );
    assert_eq!(repo.rev_parse(work).unwrap(), Some(second.clone()));

    assert_eq!(
        repo.delete_ref(work, Some(&first)).unwrap(),
        RefUpdate::Moved {
            current: Some(second.clone())
        }
    );
    assert_eq!(
        repo.delete_ref(work, Some(&second)).unwrap(),
        RefUpdate::Updated
    );
    assert_eq!(repo.rev_parse(work).unwrap(), None);
    assert_eq!(
        repo.update_ref(work, &second, &first).unwrap(),
        RefUpdate::Moved { current: None }
    );
    assert_eq!(repo.delete_ref(work, None).unwrap(), RefUpdate::Updated);
    repo.create_ref(work, &first).unwrap();
    assert_eq!(repo.delete_ref(work, None).unwrap(), RefUpdate::Updated);
    assert_eq!(repo.rev_parse(work).unwrap(), None);
}

#[test]
fn a_failed_ref_update_that_is_no_race_is_an_error() {
    let fx = repo();
    let head = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    // a ref name git refuses
    let err = repo.update_ref("refs/heads/bad..name", &head, &head);
    assert!(err.is_err(), "{err:?}");
    // the ref is locked by another git process
    std::fs::write(fx.root.join(".git/refs/heads/main.lock"), "").unwrap();
    let err = repo
        .update_ref("refs/heads/main", &head, &head)
        .unwrap_err();
    assert!(err.fix.unwrap().contains("main.lock"));
}
