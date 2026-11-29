//! Shared helpers: trees from fixture directories (blob ids by
//! `git hash-object`) or from in-memory files (blob ids as git computes
//! them, without a process).

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};
use vitrify_core::spec::{self, Repo};
use vitrify_core::tree::{EntryKind, MemoryLoader, Tree, TreeEntry};

/// `fixtures/calc` in the source checkout.
pub fn calc_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/calc")
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    for p in names {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if name == "__pycache__" || name.ends_with(".pyc") {
            continue;
        }
        if p.is_dir() {
            walk(root, &p, out);
        } else {
            out.push(
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

/// The files of `dirs`, later directories overlaying earlier ones, as one
/// repository-relative file map.
pub fn read_dirs(dirs: &[PathBuf]) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for d in dirs {
        let mut paths = Vec::new();
        walk(d, d, &mut paths);
        for p in paths {
            files.insert(p.clone(), std::fs::read(d.join(&p)).unwrap());
        }
    }
    files
}

/// Blob ids of `files` from one `git hash-object --stdin-paths` process.
pub fn git_blob_ids(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    let tmp = tempfile::tempdir().unwrap();
    let mut list = String::new();
    for (i, (_, bytes)) in files.iter().enumerate() {
        let p = tmp.path().join(i.to_string());
        std::fs::write(&p, bytes).unwrap();
        list.push_str(&format!("{}\n", p.display()));
    }
    let mut child = Command::new("git")
        .args(["hash-object", "--no-filters", "--stdin-paths"])
        .current_dir(tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(list.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let ids: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    files.keys().cloned().zip(ids).collect()
}

/// A git blob id computed in process: SHA-256 stands in for SHA-1, as in a
/// SHA-256 repository (`blob <len>\0<bytes>`).
pub fn blob_id(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(format!("blob {}\0", bytes.len()).as_bytes());
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A tree and a loader holding every file.
pub fn tree_of(
    files: &BTreeMap<String, Vec<u8>>,
    ids: &BTreeMap<String, String>,
) -> (Tree, MemoryLoader) {
    let mut loader = MemoryLoader::default();
    let mut entries = Vec::new();
    for (p, bytes) in files {
        let oid = ids[p].clone();
        loader.insert(oid.clone(), bytes.clone());
        entries.push(TreeEntry::new(p.clone(), oid, EntryKind::Blob));
    }
    (Tree::new(entries), loader)
}

/// The repository of in-memory `files`, with blob ids from [`blob_id`], and
/// its loader.
pub fn repo_of(files: &BTreeMap<String, Vec<u8>>) -> (Repo, MemoryLoader) {
    let ids = files.iter().map(|(p, b)| (p.clone(), blob_id(b))).collect();
    let (tree, mut loader) = tree_of(files, &ids);
    let repo = spec::discover(tree, &mut loader).unwrap();
    (repo, loader)
}

/// A file map from `(path, text)` pairs.
pub fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    pairs
        .iter()
        .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
        .collect()
}

/// Bytes with NUL shown as `\0`, for snapshots of hash inputs.
pub fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "\\0")
}
