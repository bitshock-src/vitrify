//! One module per command. Each `run` returns the command's exit status, or
//! an error that carries one ([`crate::exit::Exit`]).

pub mod brief;
pub mod check;
pub mod edit;
pub mod init;
pub mod land;
pub mod lint;
pub mod new;
pub mod note;
pub mod plan;
pub mod probe;
pub mod repair;
pub mod run;
pub mod schema;
pub mod stamp;
pub mod status;

use crate::{exit, git};

/// The repository around the working directory; outside one, the refusal
/// every command gives, naming `git init`.
pub fn open_repo() -> anyhow::Result<git::Repo> {
    let dir = std::env::current_dir()?;
    git::Repo::open(&dir).map_err(|e| {
        if e.detail.contains("not a git repository") {
            exit::refuse(
                format!("{} is not in a git repository", dir.display()),
                "run vitrify inside a git repository (`git init` makes one)",
            )
        } else {
            e.into()
        }
    })
}
