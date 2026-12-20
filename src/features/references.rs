//! textDocument/references. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{Location, Position};
use super::Ctx;

pub fn references(ctx: &Ctx, path: &Path, pos: Position) -> Option<Vec<Location>> { let _ = (ctx, path, pos); todo!() }
