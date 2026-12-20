//! textDocument/inlayHint (block transclusion). Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{InlayHint, Range};
use super::Ctx;

pub fn inlay_hints(ctx: &Ctx, path: &Path, range: Range) -> Option<Vec<InlayHint>> { let _ = (ctx, path, range); todo!() }
