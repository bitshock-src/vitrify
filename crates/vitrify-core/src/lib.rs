//! vitrify-core: the pure part of vitrify. It reads SDD bundles and TDDs in
//! schema 4.0, builds the SDD graph, computes reading sets, traces, code
//! hashes and test keys, lints specs, plans runs, attributes failures to
//! units, fills briefs and serves the embedded content. It runs no git and no
//! processes, and prints nothing.

pub mod attribute;
pub mod content;
pub mod glob;
pub mod graph;
pub mod hash;
pub mod lint;
pub mod plan;
pub mod prompt;
pub mod spec;
pub mod state;
pub mod tree;
