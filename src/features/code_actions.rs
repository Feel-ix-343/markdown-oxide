//! textDocument/codeAction. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{CodeActionOrCommand, Range};
use super::Ctx;

pub fn code_actions(ctx: &Ctx, path: &Path, range: Range) -> Option<Vec<CodeActionOrCommand>> { let _ = (ctx, path, range); todo!() }
