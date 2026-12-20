//! textDocument/rename. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{Position, WorkspaceEdit};
use super::Ctx;

pub fn rename(ctx: &Ctx, path: &Path, pos: Position, new_name: &str) -> Option<WorkspaceEdit> { let _ = (ctx, path, pos, new_name); todo!() }
