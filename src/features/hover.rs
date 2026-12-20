//! textDocument/hover. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{Hover, Position};
use super::Ctx;

pub fn hover(ctx: &Ctx, path: &Path, pos: Position) -> Option<Hover> { let _ = (ctx, path, pos); todo!() }
