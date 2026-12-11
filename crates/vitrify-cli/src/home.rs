//! The vitrify home (`VITRIFY_HOME`, default `~/.vitrify`) and the set-up
//! check every command but `init` makes. The home holds `config.toml`,
//! which `vitrify init` writes once and which marks the machine as set up,
//! and the session pools under `worktrees/`.

use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::exit;

/// The home: `VITRIFY_HOME` when set and not empty, else `$HOME/.vitrify`.
pub fn dir() -> anyhow::Result<PathBuf> {
    if let Some(home) = std::env::var_os("VITRIFY_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(home));
    }
    match std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        Some(home) => Ok(PathBuf::from(home).join(".vitrify")),
        None => Err(exit::fail(
            exit::ERROR,
            "cannot find the vitrify home: neither VITRIFY_HOME nor HOME is set",
            "set VITRIFY_HOME to a directory",
        )),
    }
}

/// `<home>/config.toml`: the machine's settings, role profiles and probe record.
pub fn config_path(home: &Path) -> PathBuf {
    home.join("config.toml")
}

/// `<home>/worktrees`: where the session pools and test checkouts live
/// unless `run.worktree_dir` says otherwise.
pub fn worktrees_dir(home: &Path) -> PathBuf {
    home.join("worktrees")
}

/// Refuses, with exit 3 and the fix `vitrify init`, unless `init` has set
/// this machine up: its `config.toml` exists.
pub fn require_set_up(home: &Path) -> anyhow::Result<()> {
    let path = config_path(home);
    if path.is_file() {
        Ok(())
    } else {
        Err(exit::refuse(
            format!(
                "vitrify is not set up on this machine: {} not found",
                path.display()
            ),
            "vitrify init",
        ))
    }
}

/// Writes `config.toml` whole: a temporary file beside it, then a rename,
/// so a reader never sees half a file.
pub fn write_config(home: &Path, text: &str) -> anyhow::Result<()> {
    fs_err::create_dir_all(home)?;
    let path = config_path(home);
    let tmp = home.join(format!("config.toml.{}.tmp", std::process::id()));
    fs_err::write(&tmp, text)?;
    fs_err::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_without_config_is_refused_naming_init() {
        let tmp = tempfile::tempdir().unwrap();
        let err = require_set_up(tmp.path()).unwrap_err();
        let exit = err.downcast_ref::<exit::Exit>().unwrap();
        assert_eq!(exit.code, exit::REFUSED);
        assert!(exit.message.ends_with("→ vitrify init"), "{}", exit.message);
        write_config(tmp.path(), "schema = 3\n").unwrap();
        require_set_up(tmp.path()).unwrap();
        assert_eq!(
            fs_err::read_to_string(config_path(tmp.path())).unwrap(),
            "schema = 3\n"
        );
    }
}
