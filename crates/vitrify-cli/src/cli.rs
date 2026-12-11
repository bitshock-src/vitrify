//! The command tree. stdout carries data and stderr diagnostics; no command
//! is interactive except `probe`, which asks before it writes.

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::help::{author, build, machine, root};

#[derive(Debug, Parser)]
#[command(
    name = "vitrify",
    version,
    about = root::ABOUT,
    help_template = root::TEMPLATE,
    before_help = root::BEFORE,
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Debug, Subcommand)]
pub enum Cmd {
    /// Set this machine up, once: write ~/.vitrify/config.toml, then probe git, each harness and each role
    #[command(
        after_help = "Procedure (read it whole): vitrify brief author",
        after_long_help = machine::INIT
    )]
    Init(InitArgs),
    /// Probe git, each harness and each role again, and update the probe record after asking
    #[command(
        after_help = "Procedure (read it whole): vitrify brief author",
        after_long_help = machine::PROBE
    )]
    Probe(ProbeArgs),
    /// Print the brief index, or one brief
    #[command(
        after_help = "Procedure (read it whole): vitrify brief <task>",
        after_long_help = author::BRIEF
    )]
    Brief(BriefArgs),
    /// Print a schema
    #[command(
        after_help = "Procedure (read it whole): vitrify brief author",
        after_long_help = author::SCHEMA
    )]
    Schema(SchemaArgs),
    /// Write a template: a TDD, an SDD bundle, a unit or a contract
    #[command(
        after_help = "Procedure (read it whole): vitrify brief author",
        after_long_help = author::NEW
    )]
    New(NewArgs),
    /// Check every SDD in the working tree
    #[command(
        after_help = "Procedure (read it whole): vitrify brief author",
        after_long_help = author::LINT
    )]
    Lint(LintArgs),
    /// Show what a run would do now, from the working tree
    #[command(
        after_help = "Procedure (read it whole): vitrify brief change",
        after_long_help = author::PLAN
    )]
    Plan(PlanArgs),
    /// Record units as generated from their current spec
    #[command(
        after_help = "Procedure (read it whole): vitrify brief change",
        after_long_help = author::STAMP
    )]
    Stamp(StampArgs),
    /// Generate, test, repair and publish
    #[command(
        after_help = "Procedure (read it whole): vitrify brief run",
        after_long_help = build::RUN
    )]
    Run(RunArgs),
    /// Show the current or last run
    #[command(
        after_help = "Procedure (read it whole): vitrify brief run",
        after_long_help = build::STATUS
    )]
    Status(StatusArgs),
    /// Run repair sessions on the work branch: an SDD's whole failure, or one unit
    #[command(
        after_help = "Procedure (read it whole): vitrify brief run",
        after_long_help = build::REPAIR
    )]
    Repair(RepairArgs),
    /// Make or reset the edit worktree at the work branch's head, and print its path
    #[command(
        after_help = "Procedure (read it whole): vitrify brief run",
        after_long_help = build::EDIT
    )]
    Edit(EditArgs),
    /// Land the edit worktree's changes on the work branch as a hand fix
    #[command(
        after_help = "Procedure (read it whole): vitrify brief run",
        after_long_help = build::LAND
    )]
    Land(LandArgs),
    /// In a session: preview the landing and run the SDD's checks, under the run's caps
    #[command(
        after_help = "Procedure (read it whole): vitrify brief generate",
        after_long_help = build::CHECK
    )]
    Check(CheckArgs),
    /// In a session: leave a note for later sessions, or read the notes
    #[command(
        after_help = "Procedure (read it whole): vitrify brief generate",
        after_long_help = build::NOTE
    )]
    Note(NoteArgs),
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Print the probe record as JSON on stdout
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ProbeArgs {
    /// Apply the changes without asking
    #[arg(short = 'y', long = "yes")]
    pub yes: bool,
    /// Print the probe record as JSON on stdout
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct BriefArgs {
    /// The brief to print; without it, the index of briefs
    pub task: Option<String>,
    /// Print one part of a brief that prints in parts
    #[arg(long, value_name = "N")]
    pub part: Option<u32>,
    /// The variant of a session brief (generate, repair): lean for frontier models, strict for smaller ones
    #[arg(long, value_enum, value_name = "VARIANT")]
    pub variant: Option<Variant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Variant {
    Lean,
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SchemaKind {
    Sdd,
    Tdd,
}

#[derive(Debug, Args)]
pub struct SchemaArgs {
    /// The schema to print
    #[arg(value_enum, default_value_t = SchemaKind::Sdd)]
    pub kind: SchemaKind,
    /// Print one part of a schema that prints in parts
    #[arg(long, value_name = "N")]
    pub part: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NewKind {
    Tdd,
    Sdd,
    Unit,
    Contract,
}

#[derive(Debug, Args)]
pub struct NewArgs {
    /// What to write
    #[arg(value_enum)]
    pub kind: NewKind,
    /// The slug of a TDD or SDD, or the name part of a unit's or contract's file name
    pub name: String,
    /// The SDD a unit or contract belongs to, by slug
    #[arg(long, value_name = "SLUG")]
    pub sdd: Option<String>,
}

#[derive(Debug, Args)]
pub struct LintArgs {
    /// Print the findings as JSON on stdout
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PlanArgs {
    /// Print the plan as JSON on stdout
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("target").required(true).args(["units", "sdd"]))]
pub struct StampArgs {
    /// Units to stamp, as <slug>:U-###
    #[arg(value_name = "SLUG:U-###")]
    pub units: Vec<String>,
    /// Stamp every unit of one SDD
    #[arg(long, value_name = "SLUG", conflicts_with = "units")]
    pub sdd: Option<String>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Hand each failing SDD off with a bundle, instead of repairing it
    #[arg(long)]
    pub handoff: bool,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Follow the run until it ends, then exit with its exit status
    #[arg(long)]
    pub follow: bool,
    /// Print the snapshot as JSON on stdout
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// A command the prompt lists: bootstrap, build, lint, test, or a row as U-###.<n>
    pub label: Option<String>,
    /// Answer `vitrify probe`'s boundary check
    #[arg(long, conflicts_with_all = ["label", "command"])]
    pub probe: bool,
    /// A narrowed command to run, after `--`, such as one test file
    #[arg(last = true, value_name = "COMMAND")]
    pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct NoteArgs {
    /// The note; without it, the notes of the SDD and its upstream SDDs
    #[arg(value_name = "TEXT")]
    pub text: Vec<String>,
}

#[derive(Debug, Args)]
pub struct RepairArgs {
    /// What to repair: <slug> for an SDD's whole failure, <slug>:U-### for one unit
    #[arg(required = true, value_name = "TARGET")]
    pub targets: Vec<String>,
    /// What you found, for every session's prompt
    #[arg(long, value_name = "TEXT")]
    pub hint: Option<String>,
}

#[derive(Debug, Args)]
pub struct EditArgs {
    /// Drop the edit worktree's changes that did not land, then reset it
    #[arg(long)]
    pub discard: bool,
}

#[derive(Debug, Args)]
pub struct LandArgs {
    /// Why: the commit message's body
    #[arg(short = 'm', long = "message", value_name = "WHY")]
    pub message: Option<String>,
    /// Print what would land, and land nothing
    #[arg(long)]
    pub dry_run: bool,
}
