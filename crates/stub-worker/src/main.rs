//! stub-worker: a deterministic stand-in for the harness CLIs, for
//! vitrify's tests. Installed into a temporary bin directory under the
//! names `claude`, `codex` and `opencode` (copies or symlinks), it reads its
//! own argv[0] to know which CLI it is.
//!
//! - [`harness_cli`] is the CLI: `--version`, the headless invocation, the
//!   flags it accepts or rejects, how it reads its prompt, and its streamed
//!   output, scripted through `STUB_*` variables.
//! - [`session`] decides what the session does with its prompt: the probe's
//!   answer, or a scripted generate session, or a repair of one unit or of
//!   a whole SDD ([`script`]), over the owned files of its scope ([`unit`]).

mod harness_cli;
mod script;
mod session;
mod unit;

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(harness_cli::main())
}
