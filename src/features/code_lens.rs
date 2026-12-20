//! textDocument/codeLens. Owner: features worker.
use std::path::Path;
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::{CodeLens, Location, Position, Url};
use super::Ctx;

/// Argument of the `moxide.findReferences` command (same JSON as `main`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindReferencesData { pub uri: Url, pub position: Position, pub locations: Vec<Location> }

pub fn code_lens(ctx: &Ctx, path: &Path) -> Option<Vec<CodeLens>> { let _ = (ctx, path); todo!() }
