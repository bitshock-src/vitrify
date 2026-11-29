//! Commits built in a temporary index, and three-way merges without a
//! checkout.

mod git_util;

use std::time::{Duration, Instant};

use git_util::{is_oid, repo};
use vitrify_cli::git::{MergeOutcome, RefUpdate, Repo, TreeEntry};

#[test]
fn a_commit_is_built_from_a_base_without_touching_the_checkout() {
    let fx = repo();
    fx.write("src/a.rs", "a\n");
    fx.write("src/gone.rs", "gone\n");
    let base = fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();
    let readme = fx.git(&["rev-parse", "HEAD:README.md"]);

    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.put_bytes("specs/calc/state.json", TreeEntry::FILE, b"{}\n".to_vec())
        .put_bytes("bin/tool", TreeEntry::EXECUTABLE, b"#!/bin/sh\n".to_vec())
        .put_bytes("src/a.rs", TreeEntry::FILE, b"first\n".to_vec())
        .put_bytes("src/a.rs", TreeEntry::FILE, b"a, edited\n".to_vec())
        .put("docs/README copy.md", TreeEntry::FILE, &readme)
        .delete("src/gone.rs")
        .delete("never/was.txt");
    let commit = b
        .commit(
            &[&base],
            "vitrify: generate calc:U-004\n",
            &[("Vitrify-Run", "run-1")],
        )
        .unwrap();
    assert!(is_oid(&commit));
    drop(b);

    let files = fx.git(&["ls-tree", "-r", "--name-only", &commit]);
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        vec![
            "README.md",
            "bin/tool",
            "docs/README copy.md",
            "specs/calc/state.json",
            "src/a.rs"
        ]
    );
    assert_eq!(
        fx.git(&["show", &format!("{commit}:src/a.rs")]),
        "a, edited"
    );
    assert!(
        fx.git(&["ls-tree", &commit, "bin/tool"])
            .starts_with("100755 blob")
    );
    assert_eq!(fx.git(&["rev-parse", &format!("{commit}^")]), base);
    assert_eq!(
        fx.git(&["log", "-1", "--format=%B", &commit]),
        "vitrify: generate calc:U-004\n\nVitrify-Run: run-1"
    );
    // the checkout and its index are as they were
    assert_eq!(fx.head(), base);
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
    let leftovers: Vec<_> = std::fs::read_dir(fx.root.join(".git"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("vitrify-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn a_builder_writes_trees_and_root_commits() {
    let fx = repo();
    let repo = Repo::open(&fx.root).unwrap();
    let mut empty = repo.commit_builder(None).unwrap();
    let tree = empty.write_tree().unwrap();
    assert_eq!(tree, fx.git(&["hash-object", "-t", "tree", "/dev/null"]));

    let mut b = repo.commit_builder(None).unwrap();
    b.put_bytes("only.txt", TreeEntry::FILE, b"only\n".to_vec());
    let root = b.commit(&[], "root", &[]).unwrap();
    assert_eq!(fx.git(&["rev-list", "--count", &root]), "1");
    assert_eq!(fx.git(&["ls-tree", "--name-only", &root]), "only.txt");
    // the same builder can go on from what it has
    b.put_bytes("two.txt", TreeEntry::FILE, b"two\n".to_vec());
    let next = b.commit(&[&root], "next", &[]).unwrap();
    assert_eq!(
        fx.git(&["ls-tree", "--name-only", &next]),
        "only.txt\ntwo.txt"
    );
}

#[test]
fn a_file_may_replace_a_directory_and_the_reverse() {
    let fx = repo();
    fx.write("a/inner.txt", "inner\n");
    fx.write("b", "file\n");
    let base = fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();
    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.delete("a/inner.txt")
        .put_bytes("a", TreeEntry::FILE, b"now a file\n".to_vec())
        .put_bytes("b/inner.txt", TreeEntry::FILE, b"now a dir\n".to_vec());
    let commit = b.commit(&[&base], "swap", &[]).unwrap();
    assert_eq!(
        fx.git(&["ls-tree", "-r", "--name-only", &commit]),
        "README.md\na\nb/inner.txt"
    );
}

#[test]
fn a_bad_path_is_an_error_and_writes_nothing() {
    let fx = repo();
    let base = fx.head();
    let repo = Repo::open(&fx.root).unwrap();
    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.put_bytes(".git/config", TreeEntry::FILE, b"x".to_vec());
    assert!(b.write_tree().is_err());
    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.put("x.txt", TreeEntry::FILE, "not-an-oid");
    assert!(b.write_tree().is_err());
}

#[test]
fn commits_use_the_configured_identity() {
    let fx = repo();
    fx.git(&["config", "user.name", "Local Person"]);
    fx.git(&["config", "user.email", "local@example.com"]);
    let repo = Repo::open(&fx.root).unwrap();
    let mut b = repo.commit_builder(Some("HEAD")).unwrap();
    b.put_bytes("x.txt", TreeEntry::FILE, b"x\n".to_vec());
    let commit = b.commit(&[&fx.head()], "x", &[]).unwrap();
    // the environment, where set, outranks config, as it does for git
    let expected = match std::env::var("GIT_AUTHOR_NAME") {
        Ok(name) if !name.is_empty() => name,
        _ => "Local Person".to_string(),
    };
    assert_eq!(fx.git(&["log", "-1", "--format=%an", &commit]), expected);
}

/// `main` and `feature` forked from one base, each with a commit of its own.
fn forked(feature_file: &str, feature_text: &str) -> (git_util::Fixture, String, String) {
    let fx = repo();
    fx.write("shared.txt", "one\ntwo\nthree\n");
    fx.commit_all("base");
    fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write(feature_file, feature_text);
    let feature = fx.commit_all("feature");
    fx.git(&["checkout", "-q", "main"]);
    fx.write("shared.txt", "ONE\ntwo\nthree\n");
    let main = fx.commit_all("main moves");
    (fx, main, feature)
}

#[test]
fn a_clean_merge_makes_a_merge_commit() {
    let (fx, main, feature) = forked("feature.txt", "feature\n");
    let repo = Repo::open(&fx.root).unwrap();
    let outcome = repo
        .merge(
            &feature,
            &main,
            "vitrify: merge main",
            &[("Vitrify-Run", "r")],
        )
        .unwrap();
    let MergeOutcome::Merged(merge) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        fx.git(&["rev-parse", &format!("{merge}^1"), &format!("{merge}^2")]),
        format!("{feature}\n{main}")
    );
    assert_eq!(
        fx.git(&["show", &format!("{merge}:shared.txt")]),
        "ONE\ntwo\nthree"
    );
    assert_eq!(
        fx.git(&["show", &format!("{merge}:feature.txt")]),
        "feature"
    );
    assert!(
        fx.git(&["log", "-1", "--format=%B", &merge])
            .ends_with("Vitrify-Run: r")
    );
    assert_eq!(fx.head(), main, "no checkout moved");
}

#[test]
fn a_conflicting_merge_names_the_paths_and_commits_nothing() {
    let (fx, main, feature) = forked("shared.txt", "uno\ntwo\nthree\n");
    let repo = Repo::open(&fx.root).unwrap();
    let outcome = repo.merge(&feature, &main, "merge", &[]).unwrap();
    assert_eq!(outcome, MergeOutcome::Conflicted(vec!["shared.txt".into()]));
    assert_eq!(fx.git(&["status", "--porcelain"]), "");
    assert_eq!(fx.head(), main);
}

#[test]
fn a_merge_of_what_is_already_there_or_ahead_makes_no_commit() {
    let fx = repo();
    let base = fx.head();
    fx.write("a.txt", "a\n");
    let ahead = fx.commit_all("ahead");
    let repo = Repo::open(&fx.root).unwrap();
    assert_eq!(
        repo.merge(&ahead, &base, "m", &[]).unwrap(),
        MergeOutcome::UpToDate
    );
    assert_eq!(
        repo.merge(&base, &ahead, "m", &[]).unwrap(),
        MergeOutcome::Merged(ahead.clone())
    );
    assert_eq!(
        repo.merge(&ahead, &ahead, "m", &[]).unwrap(),
        MergeOutcome::UpToDate
    );
}

/// Lands what the session in `wt` changed onto the work branch at `base`.
fn land(repo: &Repo, wt: &vitrify_cli::git::Worktree, base: &str) -> String {
    let changes = wt.changes().unwrap();
    let mut b = repo.commit_builder(Some(base)).unwrap();
    b.apply(&changes);
    let commit = b
        .commit(&[base], "vitrify: generate calc:U-001", &[])
        .unwrap();
    assert_eq!(
        repo.update_ref("refs/vitrify/work", &commit, base).unwrap(),
        RefUpdate::Updated
    );
    commit
}

/// Landing one session: list what it changed in its worktree, build the
/// commit on the work branch from them and a state file, and move the
/// branch by compare-and-swap. The pool slot has served a session before,
/// as all but the first session of a slot find it: a freshly checked-out
/// worktree hashes its files once, at its first landing.
#[test]
#[ignore = "tier 2: timing"]
fn landing_fifty_files_takes_under_200_ms() {
    let fx = repo();
    for i in 0..2000 {
        fx.write(&format!("src/existing/{i}.rs"), &format!("// {i}\n"));
    }
    let first = fx.commit_all("a repository of some size");
    let repo = Repo::open(&fx.root).unwrap();
    repo.create_ref("refs/vitrify/work", &first).unwrap();
    let wt = repo
        .worktree_at(&fx.base().join("pool/s0"), &first)
        .unwrap();
    git_util::write(wt.path(), "src/unit/earlier.rs", "// earlier\n");
    // the earlier session took its time: git trusts a file's stat data
    // only once its index was written in a later second than the file
    std::thread::sleep(Duration::from_millis(1100));
    let base = land(&repo, &wt, &first);
    wt.reset(&base).unwrap();
    for i in 0..50 {
        git_util::write(
            wt.path(),
            &format!("src/unit/{i}.rs"),
            &format!("pub fn f{i}() -> u32 {{ {i} }}\n"),
        );
    }

    let start = Instant::now();
    let changes = wt.changes().unwrap();
    let mut b = repo.commit_builder(Some(&base)).unwrap();
    b.apply(&changes);
    b.put_bytes(
        "specs/calc/state.json",
        TreeEntry::FILE,
        b"{\"traces\":{}}\n".to_vec(),
    );
    let commit = b
        .commit(&[&base], "vitrify: generate calc:U-004", &[])
        .unwrap();
    let moved = repo
        .update_ref("refs/vitrify/work", &commit, &base)
        .unwrap();
    let took = start.elapsed();
    eprintln!("landing 50 files took {took:?}");

    assert_eq!(changes.len(), 50);
    assert_eq!(moved, RefUpdate::Updated);
    assert_eq!(
        fx.git(&["diff", "--name-only", &base, &commit])
            .lines()
            .count(),
        51
    );
    // 200 ms is the target on a developer machine; shared CI runners start
    // processes several times slower, so there the bound only catches a
    // landing that has stopped batching its git calls
    let bound = if std::env::var_os("CI").is_some() {
        Duration::from_millis(2000)
    } else {
        Duration::from_millis(200)
    };
    assert!(took < bound, "landing took {took:?}");
}
