//! LSP features: pure functions of (Ctx, params) -> LSP result. No locking, no I/O except
//! where noted. The server calls these; tests call them through `api::Workspace`.

use std::path::{Path, PathBuf};

use crate::config::Settings;
use crate::index::{FileId, Vault};

pub mod call_hierarchy;
pub mod code_actions;
pub mod code_lens;
pub mod completion;
pub mod definition;
pub mod diagnostics;
pub mod formatting;
pub mod hover;
pub mod inlay_hints;
pub mod references;
pub mod rename;
pub mod semantic_tokens;
pub mod symbols;
pub mod toc;
pub mod ui;

#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub vault: &'a Vault,
    pub settings: &'a Settings,
    /// Files open in the editor (for empty-query wikilink completion ordering).
    pub open_files: &'a [PathBuf],
}

impl<'a> Ctx<'a> {
    pub fn file(&self, path: &Path) -> Option<FileId> {
        self.vault.file_id(path)
    }
}
