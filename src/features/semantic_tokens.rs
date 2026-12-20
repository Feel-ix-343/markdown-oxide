//! semanticTokens/full. Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::SemanticTokensResult;
use super::Ctx;

pub fn semantic_tokens_full(ctx: &Ctx, path: &Path) -> Option<SemanticTokensResult> { let _ = (ctx, path); todo!() }
