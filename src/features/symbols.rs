//! documentSymbol + workspace/symbol. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::{DocumentSymbolResponse, SymbolInformation};
use super::Ctx;

pub fn document_symbol(ctx: &Ctx, path: &Path) -> Option<DocumentSymbolResponse> { let _ = (ctx, path); todo!() }
pub fn workspace_symbol(ctx: &Ctx, query: &str) -> Option<Vec<SymbolInformation>> { let _ = (ctx, query); todo!() }
