//! Incremental vault index. Owner: index worker. See REWRITE.md "Index".

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::config::Settings;
use crate::model::{ParseOptions, ParsedDoc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// A reference location: file + index into that file's `ParsedDoc::references`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RefLoc {
    pub file: FileId,
    pub idx: u32,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    /// Relative path from the vault root without `.md`, `/`-separated (`main`'s refname path).
    pub rel: String,
    /// Lowercased file stem.
    pub key: String,
    pub mtime: SystemTime,
    pub doc: Arc<ParsedDoc>,
}

#[derive(Debug, Default)]
pub struct Vault {
    root: PathBuf,
    opts: ParseOptions,
}

impl Vault {
    /// Empty vault rooted at `root`.
    pub fn new(root: &Path, opts: ParseOptions) -> Vault {
        Vault { root: root.to_path_buf(), opts }
    }
    /// Walk + parallel parse + build indexes (startup).
    pub fn build(root: &Path, settings: &Settings) -> Vault {
        let _ = settings;
        todo!("index worker: {root:?}")
    }
    pub fn root(&self) -> &Path { &self.root }
    pub fn parse_options(&self) -> ParseOptions { self.opts }
    /// Monotonic counter bumped by every mutation (for caches).
    pub fn generation(&self) -> u64 { todo!() }

    /// Parse `text` and insert/replace `path`. mtime is read from disk if the file exists,
    /// else `SystemTime::now()`.
    pub fn upsert(&mut self, path: &Path, text: &str) -> FileId { let _ = (path, text); todo!() }
    /// Insert an already parsed doc (lets the caller parse outside a write lock).
    pub fn insert_parsed(&mut self, path: &Path, doc: ParsedDoc, mtime: SystemTime) -> FileId { let _ = (path, doc, mtime); todo!() }
    pub fn remove(&mut self, path: &Path) -> bool { let _ = path; todo!() }
    pub fn rename(&mut self, from: &Path, to: &Path) -> Option<FileId> { let _ = (from, to); todo!() }

    pub fn file_id(&self, path: &Path) -> Option<FileId> { let _ = path; todo!() }
    pub fn entry(&self, id: FileId) -> Option<&FileEntry> { let _ = id; todo!() }
    pub fn doc(&self, id: FileId) -> Option<&ParsedDoc> { self.entry(id).map(|e| &*e.doc) }
    pub fn path(&self, id: FileId) -> Option<&Path> { self.entry(id).map(|e| e.path.as_path()) }
    /// All live files (unspecified but stable order between mutations).
    pub fn files(&self) -> Box<dyn Iterator<Item = (FileId, &FileEntry)> + '_> { todo!() }
    pub fn len(&self) -> usize { todo!() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }

    /// Files whose lowercased stem == `key` (already lowercased).
    pub fn files_by_key(&self, key: &str) -> &[FileId] { let _ = key; todo!() }
    /// File whose lowercased relative path (no `.md`) == `rel_lower`.
    pub fn file_by_rel(&self, rel_lower: &str) -> Option<FileId> { let _ = rel_lower; todo!() }
    /// Link references (any link kind) whose file part's last `/` segment, lowercased, == `key`.
    pub fn link_refs_by_key(&self, key: &str) -> &[RefLoc] { let _ = key; todo!() }
    /// Tag references whose tag (no `#`) == `name` exactly, or starts with `name/` when
    /// `include_children`.
    pub fn tag_refs(&self, name: &str, include_children: bool) -> Vec<RefLoc> { let _ = (name, include_children); todo!() }
    /// All distinct tag names used as tag targets (TagDefs) in the vault, sorted.
    pub fn tag_names(&self) -> Vec<&str> { todo!() }
    /// How many references of the same "class" (RefKind, with footnotes counted per file) use
    /// exactly this reference text. Mirrors `main`'s "Unresolved Reference used N times".
    pub fn ref_text_count(&self, kind: crate::model::RefKind, text: &str, file: FileId) -> u32 { let _ = (kind, text, file); todo!() }
    /// Distinct link reference texts in the vault with one representative RefLoc each
    /// (first occurrence), for computing unresolved targets.
    pub fn distinct_link_texts(&self) -> Vec<RefLoc> { todo!() }
    pub fn reference(&self, loc: RefLoc) -> Option<&crate::model::Reference> {
        self.doc(loc.file)?.references.get(loc.idx as usize)
    }
}
