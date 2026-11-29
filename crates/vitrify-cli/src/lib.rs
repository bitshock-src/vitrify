//! The `vitrify` binary's library: the command tree, the commands, git, the
//! machine set-up and the run engine. Integration tests reach the internals
//! through it; `main` is a thin wrapper over [`run`].

pub mod cli;
pub mod cmd;
pub mod config;
pub mod engine;
pub mod exit;
pub mod git;
pub mod harness;
pub mod help;
pub mod home;
pub mod specs;

use clap::Parser;

use crate::cli::{Cli, Cmd};

/// Parses argv, runs the command and returns its exit status.
pub fn run() -> u8 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => return parse_failed(&err),
    };
    match dispatch(&cli) {
        Ok(code) => code,
        Err(err) => exit::report(&err),
    }
}

/// `--help` and `--version` print to stdout and exit 0; any other parse
/// failure, a missing command included, prints clap's message to stderr
/// and exits 1: exit 2 means findings or a `Blocked.` run.
fn parse_failed(err: &clap::Error) -> u8 {
    use clap::error::ErrorKind;
    // a closed pipe leaves nothing to report
    let _ = err.print();
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => exit::OK,
        _ => exit::ERROR,
    }
}

fn dispatch(cli: &Cli) -> anyhow::Result<u8> {
    // every command but `init` needs a machine `init` has set up, and reads
    // both settings files before anything else, so a file that does not
    // parse stops every command alike
    if !matches!(cli.cmd, Cmd::Init(_)) {
        home::require_set_up(&home::dir()?)?;
        config::current()?;
    }
    match &cli.cmd {
        Cmd::Init(args) => cmd::init::run(args),
        Cmd::Probe(args) => cmd::probe::run(args),
        Cmd::Brief(args) => cmd::brief::run(args),
        Cmd::Schema(args) => cmd::schema::run(args),
        Cmd::New(args) => cmd::new::run(args),
        Cmd::Lint(args) => cmd::lint::run(args),
        Cmd::Plan(args) => cmd::plan::run(args),
        Cmd::Stamp(args) => cmd::stamp::run(args),
        Cmd::Run(args) => cmd::run::run(args),
        Cmd::Status(args) => cmd::status::run(args),
    }
}
