//! textDocument/completion. Owner: completion worker.
//! Dispatch order (first completer that constructs wins), as on `main`:
//! unindexed block (md), unindexed block (wiki), md link, wiki link, tag, footnote, callout.

use std::path::Path;

use tower_lsp::lsp_types::{CompletionResponse, Position};

use super::Ctx;

pub fn completion(ctx: &Ctx, path: &Path, pos: Position) -> Option<CompletionResponse> {
    let _ = (ctx, path, pos);
    todo!()
}
