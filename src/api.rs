//! In-process facade over the index and features, for tests and benchmarks (no stdio).
//! Owner: server worker. Synchronous: `load` is a full `Vault::build`.
//!
//! ```ignore
//! let mut ws = Workspace::load(root, settings_for(root));   // or Workspace::new + open()
//! ws.open(path, text); ws.change(path, text); ws.close(path); ws.remove(path);
//! ws.rename_file(from, to);
//! ws.completion(path, pos); ws.hover(path, pos); ...  // one method per feature
//! ```

use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, ClientCapabilities,
    CodeActionOrCommand, CodeLens, CompletionResponse, Diagnostic, DocumentSymbolResponse, Hover,
    InlayHint, Location, Position, Range, SemanticTokensResult, SymbolInformation, WorkspaceEdit,
};

use crate::config::Settings;
use crate::features::{self, Ctx};
use crate::index::{FileId, Vault};
use crate::model::ParseOptions;

/// Settings for a vault root as the server would read them (`.moxide.toml`, the global
/// config and Obsidian config), with default client capabilities.
///
/// Panics if the config files exist but are invalid (it is a test/bench helper).
pub fn settings_for(root: &Path) -> Settings {
    Settings::new(root, &ClientCapabilities::default())
        .unwrap_or_else(|e| panic!("failed to read settings for {root:?}: {e}"))
}

pub struct Workspace {
    pub vault: Vault,
    pub settings: Settings,
    /// Open editor files, in open order.
    pub open_files: Vec<PathBuf>,
}

impl Workspace {
    /// Empty workspace rooted at `root` (add files with `open`/`change`).
    pub fn new(root: &Path, settings: Settings) -> Workspace {
        let vault = Vault::new(root, ParseOptions::from_settings(&settings));
        Workspace {
            vault,
            settings,
            open_files: Vec::new(),
        }
    }

    /// Index every note under `root` (the server's startup build).
    pub fn load(root: &Path, settings: Settings) -> Workspace {
        let vault = Vault::build(root, &settings);
        Workspace {
            vault,
            settings,
            open_files: Vec::new(),
        }
    }

    /// Same as `settings_for` (convenience).
    pub fn settings_for(root: &Path) -> Settings {
        settings_for(root)
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            vault: &self.vault,
            settings: &self.settings,
            open_files: &self.open_files,
        }
    }

    pub fn root(&self) -> &Path {
        self.vault.root()
    }

    /// `root/rel` (convenience for tests).
    pub fn path(&self, rel: &str) -> PathBuf {
        self.vault.root().join(rel)
    }

    /// didOpen: mark as open and index the editor text.
    pub fn open(&mut self, path: impl AsRef<Path>, text: &str) -> FileId {
        let path = path.as_ref();
        if !self.open_files.iter().any(|p| p == path) {
            self.open_files.push(path.to_path_buf());
        }
        self.vault.upsert(path, text)
    }

    /// didChange (full text) or a disk write: re-index one file.
    pub fn change(&mut self, path: impl AsRef<Path>, text: &str) -> FileId {
        self.vault.upsert(path.as_ref(), text)
    }

    /// didClose: the file stays indexed.
    pub fn close(&mut self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        self.open_files.retain(|p| p != path);
    }

    /// File deleted.
    pub fn remove(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        self.open_files.retain(|p| p != path);
        self.vault.remove(path)
    }

    /// File renamed/moved.
    pub fn rename_file(&mut self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Option<FileId> {
        let (from, to) = (from.as_ref(), to.as_ref());
        for p in self.open_files.iter_mut() {
            if p == from {
                *p = to.to_path_buf();
            }
        }
        self.vault.rename(from, to)
    }

    pub fn completion(&self, path: impl AsRef<Path>, pos: Position) -> Option<CompletionResponse> {
        features::completion::completion(&self.ctx(), path.as_ref(), pos)
    }

    pub fn hover(&self, path: impl AsRef<Path>, pos: Position) -> Option<Hover> {
        features::hover::hover(&self.ctx(), path.as_ref(), pos)
    }

    pub fn definition(&self, path: impl AsRef<Path>, pos: Position) -> Option<Vec<Location>> {
        features::definition::definition(&self.ctx(), path.as_ref(), pos)
    }

    pub fn references(&self, path: impl AsRef<Path>, pos: Position) -> Option<Vec<Location>> {
        features::references::references(&self.ctx(), path.as_ref(), pos)
    }

    pub fn prepare_call_hierarchy(
        &self,
        path: impl AsRef<Path>,
        pos: Position,
    ) -> Option<Vec<CallHierarchyItem>> {
        features::call_hierarchy::prepare(&self.ctx(), path.as_ref(), pos)
    }

    pub fn incoming_calls(
        &self,
        item: &CallHierarchyItem,
    ) -> Option<Vec<CallHierarchyIncomingCall>> {
        features::call_hierarchy::incoming(&self.ctx(), item)
    }

    pub fn outgoing_calls(
        &self,
        item: &CallHierarchyItem,
    ) -> Option<Vec<CallHierarchyOutgoingCall>> {
        features::call_hierarchy::outgoing(&self.ctx(), item)
    }

    pub fn rename(
        &self,
        path: impl AsRef<Path>,
        pos: Position,
        new_name: &str,
    ) -> Option<WorkspaceEdit> {
        features::rename::rename(&self.ctx(), path.as_ref(), pos, new_name)
    }

    pub fn diagnostics(&self, path: impl AsRef<Path>) -> Option<Vec<Diagnostic>> {
        features::diagnostics::diagnostics(&self.ctx(), path.as_ref())
    }

    pub fn code_actions(
        &self,
        path: impl AsRef<Path>,
        range: Range,
    ) -> Option<Vec<CodeActionOrCommand>> {
        features::code_actions::code_actions(&self.ctx(), path.as_ref(), range)
    }

    pub fn code_lens(&self, path: impl AsRef<Path>) -> Option<Vec<CodeLens>> {
        features::code_lens::code_lens(&self.ctx(), path.as_ref())
    }

    pub fn document_symbol(&self, path: impl AsRef<Path>) -> Option<DocumentSymbolResponse> {
        features::symbols::document_symbol(&self.ctx(), path.as_ref())
    }

    pub fn workspace_symbol(&self, query: &str) -> Option<Vec<SymbolInformation>> {
        features::symbols::workspace_symbol(&self.ctx(), query)
    }

    pub fn semantic_tokens(&self, path: impl AsRef<Path>) -> Option<SemanticTokensResult> {
        features::semantic_tokens::semantic_tokens_full(&self.ctx(), path.as_ref())
    }

    /// As the server: None when `inlay_hints` or `block_transclusion` is off.
    pub fn inlay_hints(&self, path: impl AsRef<Path>, range: Range) -> Option<Vec<InlayHint>> {
        if !self.settings.inlay_hints || !self.settings.block_transclusion {
            return None;
        }
        features::inlay_hints::inlay_hints(&self.ctx(), path.as_ref(), range)
    }
}
