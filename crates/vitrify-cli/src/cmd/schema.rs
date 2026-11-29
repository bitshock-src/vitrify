//! `vitrify schema [sdd|tdd] [--part <n>]`: prints a schema, in the frame
//! `vitrify_core::content` gives it.

use vitrify_core::content::{self, Schema};

use crate::cli::{SchemaArgs, SchemaKind};
use crate::cmd::brief::{emit, refusal, settings};
use crate::exit;

pub fn run(args: &SchemaArgs) -> anyhow::Result<u8> {
    let schema = match args.kind {
        SchemaKind::Sdd => Schema::Sdd,
        SchemaKind::Tdd => Schema::Tdd,
    };
    let text = content::render_schema(schema, args.part.map(|p| p as usize), &settings()?)
        .map_err(refusal)?;
    emit(&text);
    Ok(exit::OK)
}
