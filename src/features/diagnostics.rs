//! Unresolved-reference diagnostics (published by the server). Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::Diagnostic;
use super::Ctx;

/// None when `unresolved_diagnostics` is off or the file is unknown.
pub fn diagnostics(ctx: &Ctx, path: &Path) -> Option<Vec<Diagnostic>> { let _ = (ctx, path); todo!() }
