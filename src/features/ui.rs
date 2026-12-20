//! Markdown previews shared by hover and completion docs (`main`s ui.rs). Owner: features worker.
use std::path::Path;
use tower_lsp::lsp_types::MarkupContent;
use crate::model::Reference;
use crate::query::Target;
use super::Ctx;

/// Preview of one target with its backlinks (completion documentation).
pub fn preview_target(ctx: &Ctx, target: &Target) -> Option<MarkupContent> { let _ = (ctx, target); todo!() }
/// Preview for a reference under the cursor (hover); excludes the hovered reference itself from backlinks.
pub fn preview_reference(ctx: &Ctx, path: &Path, reference: &Reference) -> Option<MarkupContent> { let _ = (ctx, path, reference); todo!() }
