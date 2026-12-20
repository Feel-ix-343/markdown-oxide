//! Semantic layer: Obsidian link resolution and backlinks on top of the index.
//! Owner: index worker. Rules: REWRITE.md "Query". Every function is index-driven: no
//! function may scan all references of the vault per call (except `all_targets`, which
//! iterates files once and is cached by generation).

use std::path::PathBuf;

use tower_lsp::lsp_types::{Position, Range};

use crate::index::{FileId, RefLoc, Vault};
use crate::model::Reference;

/// Anything a reference can point at (`main`'s `Referenceable`), owned.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    File(FileId),
    /// Index into `ParsedDoc::headings`.
    Heading(FileId, usize),
    /// Index into `ParsedDoc::block_ids`.
    Block(FileId, usize),
    /// Index into `ParsedDoc::tags`.
    Tag(FileId, usize),
    /// Index into `ParsedDoc::footnotes`.
    Footnote(FileId, usize),
    /// Index into `ParsedDoc::link_ref_defs`.
    LinkRefDef(FileId, usize),
    /// Unresolved file link; `text` is the reference text (= file part).
    UnresolvedFile { text: String },
    UnresolvedHeading { file: String, heading: String },
    /// `index` without `^`.
    UnresolvedBlock { file: String, index: String },
}

impl Target {
    pub fn is_unresolved(&self) -> bool {
        matches!(
            self,
            Target::UnresolvedFile { .. }
                | Target::UnresolvedHeading { .. }
                | Target::UnresolvedBlock { .. }
        )
    }
    pub fn file_id(&self) -> Option<FileId> {
        match self {
            Target::File(f)
            | Target::Heading(f, _)
            | Target::Block(f, _)
            | Target::Tag(f, _)
            | Target::Footnote(f, _)
            | Target::LinkRefDef(f, _) => Some(*f),
            _ => None,
        }
    }
}

/// `main`'s `Refname`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refname {
    /// e.g. `folder/file`, `folder/file#Heading`, `folder/file#^id`, `#tag`, `^1`, `label`.
    pub full: String,
    /// File path part (`folder/file`) or tag name for tags.
    pub path: Option<String>,
    /// `Heading` or `^id`.
    pub infile: Option<String>,
}

/// `main`'s `Preview`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    Text(String),
    Empty,
}

/// The reference under the cursor in `file` (inclusive range containment).
pub fn reference_at(vault: &Vault, file: FileId, pos: Position) -> Option<(RefLoc, &Reference)> {
    let _ = (vault, file, pos);
    todo!()
}

/// The target defined under the cursor (heading, block id, tag, footnote def, link ref def),
/// else `Target::File(file)` (`main`'s `select_referenceable_at_position`).
pub fn target_at(vault: &Vault, file: FileId, pos: Position) -> Target {
    let _ = (vault, file, pos);
    todo!()
}

/// All targets defined in one file, in `main`'s order: File, headings, blocks, tags,
/// footnotes, link ref defs.
pub fn targets_in_file(vault: &Vault, file: FileId) -> Vec<Target> {
    let _ = (vault, file);
    todo!()
}

/// Every resolved target in the vault followed by the distinct unresolved link targets
/// (`main`'s `select_referenceable_nodes(None)`). Cached per vault generation.
pub fn all_targets(vault: &Vault) -> std::sync::Arc<Vec<Target>> {
    let _ = vault;
    todo!()
}

/// Targets a reference points at (`main`'s `select_referenceables_for_reference`): resolved
/// targets; if a link resolves to nothing, exactly one unresolved target.
pub fn resolve(vault: &Vault, file: FileId, reference: &Reference) -> Vec<Target> {
    let _ = (vault, file, reference);
    todo!()
}

/// True if this is a link (file/heading/block) that resolves to nothing.
pub fn is_unresolved(vault: &Vault, file: FileId, reference: &Reference) -> bool {
    let _ = (vault, file, reference);
    todo!()
}

/// Indices (into `references`) of the unresolved references of `file`, in order.
pub fn unresolved_in_file(vault: &Vault, file: FileId) -> Vec<usize> {
    let _ = (vault, file);
    todo!()
}

/// References pointing at `target` (`main`'s `select_references_for_referenceable` with
/// `matches_reference`), sorted by file mtime, newest first (stable within a file).
pub fn references_to(vault: &Vault, target: &Target) -> Vec<RefLoc> {
    let _ = (vault, target);
    todo!()
}

pub fn refname(vault: &Vault, target: &Target) -> Option<Refname> {
    let _ = (vault, target);
    todo!()
}

/// Range of a target in its file (File -> 0:0..0:1, like `main`); None for unresolved.
pub fn target_range(vault: &Vault, target: &Target) -> Option<Range> {
    let _ = (vault, target);
    todo!()
}

/// Path of a target. Unresolved targets: `root/<file part>` (no extension, as `main`).
pub fn target_path(vault: &Vault, target: &Target) -> PathBuf {
    let _ = (vault, target);
    todo!()
}

/// `main`'s `select_referenceable_preview` (single-line file -> Empty; heading: its line
/// through +10 lines; file: lines 0..=13; footnote / link ref def / block: its line(s)).
pub fn preview(vault: &Vault, target: &Target) -> Option<Preview> {
    let _ = (vault, target);
    todo!()
}

/// Relative path (no `.md`, `/`-separated) of a path under the vault root
/// (`main`'s `get_obsidian_ref_path`).
pub fn rel_path(vault: &Vault, path: &std::path::Path) -> Option<String> {
    let _ = (vault, path);
    todo!()
}
