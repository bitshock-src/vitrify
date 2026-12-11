//! The root help: `vitrify` and `vitrify --help`.

/// The help template of the root command: the text below, then usage and
/// options. The root has no subcommand list of its own; the text names every
/// command under its task.
pub const TEMPLATE: &str = "{before-help}{usage-heading} {usage}\n\nOptions:\n{options}";

/// The root command's one-line description.
pub const ABOUT: &str = "build decision-complete specs with concurrent coding agents";

/// The text above the usage line.
pub const BEFORE: &str = concat!(
    "vitrify ",
    env!("CARGO_PKG_VERSION"),
    " — build decision-complete specs with concurrent coding agents

Once per machine: vitrify init, then vitrify probe after any upgrade.
Through a coding agent: the agent starts at `vitrify brief`, and reads each
brief whole, to its end line — never | head, | tail or | grep.
By hand: start with `vitrify new tdd <slug>`; the docs' human quick start
walks through the rest.

Machine  init · probe
Author   new · schema · lint · plan · stamp
Build    run · status · repair · edit · land
Session  check · note
Agents   brief

Every command's --help says what it reads, writes and prints, and its exit status."
);
