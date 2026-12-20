//! textDocument/definition. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{Location, Position};
use super::Ctx;

pub fn definition(ctx: &Ctx, path: &Path, pos: Position) -> Option<Vec<Location>> { let _ = (ctx, path, pos); todo!() }
