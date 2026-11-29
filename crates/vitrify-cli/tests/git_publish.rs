//! Publishing: pushing to a bare `origin`, fetching, and the primary
//! checkout following mainline after it moved.

mod git_util;

use std::path::PathBuf;

use git_util::{Fixture, commit_all, git, repo, write};
use vitrify_cli::git::{CheckoutFollow, PushOutcome, RefUpdate, Repo, TreeEntry};

/// A repository whose `origin` is a bare repository beside it, with `main`
/// pushed.
fn with_origin() -> (Fixture, PathBuf) {
    let fx = repo();
    let origin = fx.base().join("origin.git");
    git(
        &fx.base(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    fx.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    fx.git(&["push", "-q", "origin", "main"]);
    (fx, origin)
}

/// A commit on `parent` that writes `path`, built without a checkout.
fn publish_commit(repo: &Repo, parent: &str, path: &str, text: &str) -> String {
    let mut b = repo.commit_builder(Some(parent)).unwrap();
    b.put_bytes(path, TreeEntry::FILE, text.as_bytes().to_vec());
    b.commit(
        &[parent],
        "vitrify: publish calc",
        &[("Vitrify-Run", "run-1")],
    )
    .unwrap()
}

#[test]
fn a_push_is_accepted_then_rejected_once_the_remote_moved() {
    let (fx, origin) = with_origin();
    let repo = Repo::open(&fx.root).unwrap();
    let base = fx.head();

    let first = publish_commit(&repo, &base, "a.txt", "a\n");
    assert_eq!(repo.push(&first, "main").unwrap(), PushOutcome::Pushed);
    assert_eq!(git(&origin, &["rev-parse", "main"]), first);
    // the remote-tracking ref follows the push
    assert_eq!(
        repo.rev_parse("refs/remotes/origin/main").unwrap(),
        Some(first.clone())
    );

    // someone else pushes to origin
    let other = fx.base().join("other");
    git(
        &fx.base(),
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    write(&other, "theirs.txt", "theirs\n");
    let theirs = commit_all(&other, "theirs");
    git(&other, &["push", "-q", "origin", "main"]);

    // a commit built on the old tip is no fast-forward
    let second = publish_commit(&repo, &first, "b.txt", "b\n");
    let outcome = repo.push(&second, "main").unwrap();
    let PushOutcome::Rejected { detail } = outcome else {
        panic!("{outcome:?}")
    };
    assert!(detail.contains("rejected"), "{detail}");
    assert_eq!(git(&origin, &["rev-parse", "main"]), theirs, "never forced");

    // fetch, rebuild on the new tip, and push again
    let tip = repo.fetch("main").unwrap().unwrap();
    assert_eq!(tip, theirs);
    let third = publish_commit(&repo, &tip, "b.txt", "b\n");
    assert_eq!(repo.push(&third, "main").unwrap(), PushOutcome::Pushed);
    assert_eq!(git(&origin, &["rev-parse", "main"]), third);
}

#[test]
fn a_push_creates_a_branch_origin_lacks_and_fetch_of_one_is_none() {
    let (fx, origin) = with_origin();
    let repo = Repo::open(&fx.root).unwrap();
    assert_eq!(repo.fetch("release").unwrap(), None);
    let head = fx.head();
    assert_eq!(repo.push(&head, "release").unwrap(), PushOutcome::Pushed);
    assert_eq!(git(&origin, &["rev-parse", "release"]), head);
    assert_eq!(repo.fetch("release").unwrap(), Some(head));
}

#[test]
fn a_push_origin_refuses_by_its_own_rules_is_an_error() {
    let (fx, origin) = with_origin();
    let hook = origin.join("hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\necho protected branch >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = Repo::open(&fx.root).unwrap();
    let commit = publish_commit(&repo, &fx.head(), "a.txt", "a\n");
    let err = repo.push(&commit, "main").unwrap_err();
    assert!(err.detail.contains("origin refused the push"), "{err}");
    assert!(err.fix.unwrap().contains("branch protection"));
}

#[test]
fn an_unreachable_origin_is_an_error_not_a_rejection() {
    let fx = repo();
    let missing = fx.base().join("no-such-origin.git");
    fx.git(&["remote", "add", "origin", missing.to_str().unwrap()]);
    let repo = Repo::open(&fx.root).unwrap();
    let err = repo.push(&fx.head(), "main").unwrap_err();
    assert!(err.command.starts_with("push --porcelain origin"), "{err}");
    assert!(err.fix.is_some(), "{err}");
    assert!(repo.fetch("main").is_err());
}

/// Moves `main` from its tip to a commit that writes `path`, as a local
/// publish does; returns (old, new).
fn move_main(fx: &Fixture, repo: &Repo, path: &str, text: &str) -> (String, String) {
    let old = fx.head();
    let new = publish_commit(repo, &old, path, text);
    assert_eq!(
        repo.update_ref("refs/heads/main", &new, &old).unwrap(),
        RefUpdate::Updated
    );
    (old, new)
}

#[test]
fn the_primary_checkout_follows_mainline_and_keeps_local_changes() {
    let fx = repo();
    fx.write("src/lib.rs", "lib\n");
    fx.write("notes.txt", "notes\n");
    fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();

    let (old, new) = move_main(&fx, &repo, "src/lib.rs", "lib, published\n");
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::Followed
    );
    assert_eq!(fx.read("src/lib.rs"), "lib, published\n");
    assert_eq!(fx.git(&["status", "--porcelain"]), "");

    // a local change elsewhere rides along
    fx.write("notes.txt", "my notes\n");
    let (old, new) = move_main(&fx, &repo, "src/new.rs", "new\n");
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::Followed
    );
    assert_eq!(fx.read("src/new.rs"), "new\n");
    assert_eq!(fx.read("notes.txt"), "my notes\n");
    assert_eq!(fx.git(&["status", "--porcelain"]), "M notes.txt");

    assert_eq!(
        repo.follow_primary("main", &new, &new),
        CheckoutFollow::Followed
    );
}

#[test]
fn the_primary_checkout_is_left_as_it_is_when_a_local_change_is_in_the_way() {
    let fx = repo();
    fx.write("src/lib.rs", "lib\n");
    fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();

    fx.write("src/lib.rs", "my edit\n");
    let (old, new) = move_main(&fx, &repo, "src/lib.rs", "lib, published\n");
    let outcome = repo.follow_primary("main", &old, &new);
    let CheckoutFollow::LeftAsIs { paths, detail } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(paths, vec!["src/lib.rs"], "{detail}");
    assert_eq!(fx.read("src/lib.rs"), "my edit\n");
    // the index still holds the old commit
    assert_eq!(fx.git(&["diff", "--cached", "--name-only", &old]), "");

    // once the change is out of the way, the next follow catches up
    fx.write("src/lib.rs", "lib\n");
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::Followed
    );
    assert_eq!(fx.read("src/lib.rs"), "lib, published\n");
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
}

#[test]
fn an_untracked_file_in_the_way_leaves_the_primary_checkout_as_it_is() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    fx.write("generated.rs", "mine\n");
    let (old, new) = move_main(&fx, &repo, "generated.rs", "published\n");
    let outcome = repo.follow_primary("main", &old, &new);
    let CheckoutFollow::LeftAsIs { paths, .. } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(paths, vec!["generated.rs"]);
    assert_eq!(fx.read("generated.rs"), "mine\n");
}

#[test]
fn a_primary_checkout_on_another_branch_is_not_followed() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    fx.git(&["checkout", "-q", "-b", "feature"]);
    let old = fx.head();
    let new = publish_commit(&repo, &old, "x.txt", "x\n");
    repo.update_ref("refs/heads/main", &new, &old).unwrap();
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::NotCheckedOut
    );
    assert!(!fx.root.join("x.txt").exists());
    fx.git(&["checkout", "-q", "--detach"]);
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::NotCheckedOut
    );
}

#[test]
fn the_primary_checkout_follows_when_the_run_works_from_a_linked_worktree() {
    let fx = repo();
    let linked = fx.base().join("linked");
    fx.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        linked.to_str().unwrap(),
    ]);
    let repo = Repo::open(&linked).unwrap();
    let (old, new) = move_main(&fx, &repo, "y.txt", "y\n");
    assert_eq!(
        repo.follow_primary("main", &old, &new),
        CheckoutFollow::Followed
    );
    assert_eq!(fx.read("y.txt"), "y\n");
    assert!(!linked.join("y.txt").exists());
}
