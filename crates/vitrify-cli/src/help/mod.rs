//! The help text of the root command and of each command.
//!
//! The root command renders through [`root::TEMPLATE`], so `vitrify` and
//! `vitrify --help` print the same text. Each command's `--help` prints its
//! block after its options, in this order: `Reads:`, `Writes:`, `Prints:`,
//! `Exit status:`, `Config:`, `Examples:` and a last line,
//! `Procedure (read it whole): vitrify brief <task>`, which names the brief
//! that covers the command. `-h` prints the options and that last line.
//! `tests/help.rs` holds the snapshots, and `tests/conformance.rs` parses
//! every `vitrify …` line of these blocks and of the briefs and docs.
//!
//! The text lives in `.rs` files, since the published crate carries its
//! `.rs` sources only.

pub mod author;
pub mod build;
pub mod machine;
pub mod root;

/// The line that ends every command's help, ahead of the brief's name.
pub const PROCEDURE: &str = "Procedure (read it whole): vitrify brief ";
