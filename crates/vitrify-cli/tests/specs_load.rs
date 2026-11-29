//! The spec model read through git: a commit's tree and the working tree.

use std::path::Path;
use std::process::Command;

use vitrify_cli::git::Repo;
use vitrify_cli::specs;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn calc_reads_the_same_from_its_commit_and_from_its_working_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/calc/repo");
    copy_dir(&fixture, root);
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "calc"]);
    let repo = Repo::open(root).unwrap();

    let (committed, _) = specs::at_commit(&repo, "HEAD").unwrap();
    assert_eq!(committed.slugs(), ["calc"]);
    let units = committed.sdd("calc").unwrap().units.len();

    std::fs::write(
        root.join("specs/calc/units/U-009-extra.md"),
        "---\nunit: U-009\ntitle: Extra\nowns: []\nconsumes: []\n---\n",
    )
    .unwrap();
    let (working, _) = specs::working_tree(&repo).unwrap();
    assert_eq!(working.sdd("calc").unwrap().units.len(), units + 1);
}
