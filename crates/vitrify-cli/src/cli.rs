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
pub struct RunArgs {}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Follow the run until it ends, then exit with its exit status
    #[arg(long)]
    pub follow: bool,
    /// Print the snapshot as JSON on stdout
    #[arg(long)]
    pub json: bool,
}
