//! Tree listings, the working tree through a temporary index, the blob
//! reader, changed and uncommitted paths, and blob diffs.

mod git_util;

use git_util::{is_oid, repo};
use vitrify_cli::git::{EntryKind, Repo, TreeEntry};

fn paths(entries: &[TreeEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.path.as_str()).collect()
}

#[test]
fn ls_tree_lists_files_symlinks_and_gitlinks() {
    let fx = repo();
    fx.write("src/lib.rs", "pub fn f() {}\n");
    fx.write("bin/run", "#!/bin/sh\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run = fx.root.join("bin/run");
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("src/lib.rs", fx.root.join("link")).unwrap();
    }
    let sub = "a".repeat(40);
    fx.git(&["add", "-A"]);
    fx.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{sub},vendor/sub"),
    ]);
    // committed from the index: `add -A` would drop the gitlink, which
    // has no directory
    fx.git(&["commit", "-q", "-m", "tree"]);
    let commit = fx.head();

    let repo = Repo::open(&fx.root.join("src")).unwrap();
    let entries = repo.ls_tree(&commit).unwrap();
    let by = |p: &str| entries.iter().find(|e| e.path == p).unwrap().clone();
    assert_eq!(by("README.md").kind, EntryKind::Blob);
    assert_eq!(by("README.md").mode, TreeEntry::FILE);
    #[cfg(unix)]
    assert_eq!(by("bin/run").mode, TreeEntry::EXECUTABLE);
    assert_eq!(
        by("src/lib.rs").oid,
        fx.git(&["rev-parse", "HEAD:src/lib.rs"])
    );
    #[cfg(unix)]
    assert_eq!(by("link").kind, EntryKind::Symlink);
    assert_eq!(by("vendor/sub").kind, EntryKind::Gitlink);
    assert_eq!(by("vendor/sub").oid, sub);
    // the whole tree, though the repository was opened from src/
    assert!(paths(&entries).contains(&"README.md"));
    assert!(repo.ls_tree("refs/heads/nothing").is_err());
}

#[test]
fn ls_working_tree_sees_edits_and_untracked_files_but_not_ignored_ones() {
    let fx = repo();
    fx.write(".gitignore", "target/\n*.log\n");
    fx.write("keep.txt", "keep\n");
    fx.write("gone.txt", "gone\n");
    fx.commit_all("base");
    fx.write("keep.txt", "edited\n");
    std::fs::remove_file(fx.root.join("gone.txt")).unwrap();
    fx.write("new/untracked.txt", "new\n");
    fx.write("target/out.bin", "ignored\n");
    fx.write("debug.log", "ignored\n");
    fx.write("staged.txt", "staged\n");
    fx.git(&["add", "staged.txt"]);

    let index = fx.root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let repo = Repo::open(&fx.root).unwrap();
    let entries = repo.ls_working_tree().unwrap();
    assert_eq!(
        paths(&entries),
        vec![
            ".gitignore",
            "README.md",
            "keep.txt",
            "new/untracked.txt",
            "staged.txt"
        ]
    );
    // the real index is as it was: only staged.txt is staged
    assert_eq!(std::fs::read(&index).unwrap(), before);
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]), "staged.txt");
    assert!(fx.git(&["status", "--porcelain"]).contains("?? new/"));
    // no scratch index is left behind
    let leftovers: Vec<_> = std::fs::read_dir(fx.root.join(".git"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("vitrify-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // the blobs of the edits are in the object store
    let mut reader = repo.blob_reader().unwrap();
    let keep = entries.iter().find(|e| e.path == "keep.txt").unwrap();
    assert_eq!(reader.read(&keep.oid).unwrap().unwrap(), b"edited\n");
    let new = entries
        .iter()
        .find(|e| e.path == "new/untracked.txt")
        .unwrap();
    assert_eq!(reader.read(&new.oid).unwrap().unwrap(), b"new\n");
}

#[test]
fn ls_working_tree_works_before_the_first_commit() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    git_util::git(&root, &["init", "-q", "-b", "main"]);
    git_util::write(&root, "a.txt", "a\n");
    let repo = Repo::open(&root).unwrap();
    let entries = repo.ls_working_tree().unwrap();
    assert_eq!(paths(&entries), vec!["a.txt"]);
    assert!(!root.join(".git/index").exists());
}

#[test]
fn the_blob_reader_reads_many_blobs_in_one_process() {
    let fx = repo();
    let big = "0123456789abcdef".repeat(64 * 1024); // 1 MiB
    fx.write("big.txt", &big);
    for i in 0..300 {
        fx.write(&format!("many/{i}.txt"), &format!("file {i}\n"));
    }
    fx.commit_all("blobs");
    let repo = Repo::open(&fx.root).unwrap();
    let entries = repo.ls_tree("HEAD").unwrap();
    let mut reader = repo.blob_reader().unwrap();

    // every blob, the big one among them, several times over: far more
    // than a pipe holds in either direction
    let mut names: Vec<String> = Vec::new();
    for _ in 0..10 {
        names.extend(entries.iter().map(|e| e.oid.clone()));
    }
    let blobs = reader.read_many(&names).unwrap();
    assert_eq!(blobs.len(), names.len());
    for (name, blob) in names.iter().zip(&blobs) {
        let entry = entries.iter().find(|e| &e.oid == name).unwrap();
        assert_eq!(
            blob.as_deref().unwrap(),
            std::fs::read(fx.root.join(&entry.path)).unwrap()
        );
    }

    let mixed = reader
        .read_many(&[
            "HEAD:many/7.txt",
            &"1".repeat(40),
            "HEAD:no/such/file",
            "HEAD:many",
            "HEAD",
            "HEAD:README.md",
        ])
        .unwrap();
    assert_eq!(mixed[0].as_deref(), Some(&b"file 7\n"[..]));
    assert_eq!(mixed[1], None);
    assert_eq!(mixed[2], None);
    assert_eq!(mixed[3], None, "a tree is no blob");
    assert_eq!(mixed[4], None, "a commit is no blob");
    assert_eq!(mixed[5].as_deref(), Some(&b"hello\n"[..]));
    // the same reader goes on serving
    assert_eq!(
        reader.read("HEAD:big.txt").unwrap().unwrap().len(),
        big.len()
    );
    assert_eq!(
        reader.read_many::<&str>(&[]).unwrap(),
        Vec::<Option<Vec<u8>>>::new()
    );
    assert!(reader.read("bad\nname").is_err());
}

#[test]
fn changed_paths_lists_both_sides_of_a_rename() {
    let fx = repo();
    fx.write("old.txt", "content that is long enough to be a rename\n");
    fx.write("same.txt", "same\n");
    let from = fx.commit_all("from");
    fx.git(&["mv", "old.txt", "new.txt"]);
    fx.write("edited dir/x.txt", "x\n");
    let to = fx.commit_all("to");
    let repo = Repo::open(&fx.root).unwrap();
    assert_eq!(
        repo.changed_paths(&from, &to).unwrap(),
        vec!["edited dir/x.txt", "new.txt", "old.txt"]
    );
    assert!(repo.changed_paths(&to, &to).unwrap().is_empty());
}

#[test]
fn uncommitted_lists_changes_under_the_given_paths() {
    let fx = repo();
    fx.write(".gitignore", "*.tmp\n");
    fx.write("specs/calc/sdd.md", "spec\n");
    fx.write("specs/calc/units/U-001.md", "unit\n");
    fx.write("src/main.rs", "fn main() {}\n");
    fx.commit_all("base");
    let repo = Repo::open(&fx.root).unwrap();
    assert!(repo.uncommitted(&["specs"]).unwrap().is_empty());

    fx.write("specs/calc/sdd.md", "edited\n");
    std::fs::remove_file(fx.root.join("specs/calc/units/U-001.md")).unwrap();
    fx.write("specs/calc/contracts/C-001.md", "new\n");
    fx.write("specs/calc/scratch.tmp", "ignored\n");
    fx.write("src/main.rs", "fn main() { edited() }\n");
    fx.write("specs/api/sdd.md", "staged\n");
    fx.git(&["add", "specs/api/sdd.md"]);

    assert_eq!(
        repo.uncommitted(&["specs/calc"]).unwrap(),
        vec![
            "specs/calc/contracts/C-001.md",
            "specs/calc/sdd.md",
            "specs/calc/units/U-001.md"
        ]
    );
    assert_eq!(
        repo.uncommitted(&["specs/api", "src"]).unwrap(),
        vec!["specs/api/sdd.md", "src/main.rs"]
    );
    assert_eq!(repo.uncommitted(&[]).unwrap().len(), 5);
    assert!(repo.uncommitted(&["docs"]).unwrap().is_empty());
}

#[test]
fn diff_blobs_heads_the_diff_with_the_repository_path() {
    let fx = repo();
    fx.write("specs/c.md", "one\ntwo\nthree\n");
    fx.commit_all("old");
    let old = fx.git(&["rev-parse", "HEAD:specs/c.md"]);
    fx.write("specs/c.md", "one\n2\nthree\n");
    fx.commit_all("new");
    let new = fx.git(&["rev-parse", "HEAD:specs/c.md"]);
    assert!(is_oid(&old) && is_oid(&new));
    let repo = Repo::open(&fx.root).unwrap();

    let diff = repo
        .diff_blobs("specs/c.md", Some(&old), Some(&new))
        .unwrap();
    assert_eq!(
        diff,
        "--- a/specs/c.md\n+++ b/specs/c.md\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n"
    );

    let added = repo.diff_blobs("specs/c.md", None, Some(&new)).unwrap();
    assert_eq!(
        added,
        "--- /dev/null\n+++ b/specs/c.md\n@@ -0,0 +1,3 @@\n+one\n+2\n+three\n"
    );
    let removed = repo.diff_blobs("specs/c.md", Some(&old), None).unwrap();
    assert!(removed.starts_with("--- a/specs/c.md\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-one\n"));
    assert_eq!(
        repo.diff_blobs("specs/c.md", Some(&old), Some(&old))
            .unwrap(),
        ""
    );
    assert_eq!(repo.diff_blobs("specs/c.md", None, None).unwrap(), "");
}
