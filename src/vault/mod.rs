mod link_ref_def;
mod metadata;
mod parsing;

use std::{
    char,
    collections::{HashMap, HashSet},
    hash::Hash,
    iter,
    ops::{Deref, DerefMut, Range},
    path::{Path, PathBuf, MAIN_SEPARATOR},
    time::SystemTime,
};

use itertools::Itertools;
use once_cell::sync::Lazy;
use pathdiff::diff_paths;
use rayon::prelude::*;
use regex::{Captures, Match, Regex};
use ropey::Rope;
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::{Location, Position, SymbolInformation, SymbolKind, Url};
use walkdir::WalkDir;

/// Returns the prefix of `text` that should be parsed for references,
/// headings, tags, etc. `max_lines == 0` means no limit (the default).
fn indexed_text(text: &str, max_lines: usize) -> &str {
    if max_lines == 0 {
        return text;
    }
    match text.match_indices('\n').nth(max_lines - 1) {
        Some((idx, _)) => &text[..idx + 1],
        None => text,
    }
}

/// Answers "is this range inside some code block?" in O(log n).
///
/// Blocks are sorted by start; `max_end[i]` is the furthest end among the
/// first `i + 1` blocks. A range is contained iff some block starting at or
/// before it ends at or after it, i.e. iff the prefix max end reaches it.
struct CodeBlockIndex {
    starts: Vec<(u32, u32)>,
    max_end: Vec<(u32, u32)>,
}

impl CodeBlockIndex {
    fn new(blocks: &[MDCodeBlock]) -> Self {
        let mut spans = blocks
            .iter()
            .map(|b| {
                let r = b.range();
                (
                    (r.start.line, r.start.character),
                    (r.end.line, r.end.character),
                )
            })
            .collect_vec();
        spans.sort_unstable();
        let mut max_end = Vec::with_capacity(spans.len());
        let mut acc = (0, 0);
        for &(_, end) in &spans {
            acc = acc.max(end);
            max_end.push(acc);
        }
        CodeBlockIndex {
            starts: spans.into_iter().map(|(start, _)| start).collect(),
            max_end,
        }
    }

    fn includes(&self, other: &impl Rangeable) -> bool {
        let r = other.range();
        let start = (r.start.line, r.start.character);
        let end = (r.end.line, r.end.character);
        let n = self.starts.partition_point(|&s| s <= start);
        n > 0 && self.max_end[n - 1] >= end
    }

    /// Whether the character at `pos` lies inside some code block.
    fn includes_char(&self, pos: (u32, u32)) -> bool {
        let n = self.starts.partition_point(|&s| s <= pos);
        n > 0 && self.max_end[n - 1] > pos
    }

    /// Whether the range starts or ends inside a code block: `[[` and `]]` in
    /// two separate inline code spans are not a link (#269).
    fn touches(&self, other: &impl Rangeable) -> bool {
        let r = other.range();
        let last = (r.end.line, r.end.character.saturating_sub(1));
        self.includes(other)
            || self.includes_char((r.start.line, r.start.character))
            || (r.end.character > 0 && self.includes_char(last))
    }
}

/// Whether `position` lies within `range` (inclusive), comparing line and
/// character together so that ranges spanning lines work (#466).
fn range_contains_position(range: &tower_lsp::lsp_types::Range, position: Position) -> bool {
    let pos = (position.line, position.character);
    (range.start.line, range.start.character) <= pos && pos <= (range.end.line, range.end.character)
}

impl Vault {
    pub fn construct_vault(context: &Settings, root_dir: &Path) -> Result<Vault, std::io::Error> {
        let excluded_folders = &context.excluded_folders;
        // Follow symlinked folders (#522); walkdir reports symlink loops as
        // errors, which are skipped below.
        let md_file_paths = WalkDir::new(root_dir)
            .follow_links(true)
            .into_iter()
            .filter_entry(|e| {
                // Allow the root directory itself even if it starts with '.'
                if e.path() == root_dir {
                    return true;
                }

                let dominated_by_excluded = e.file_type().is_dir()
                    && e.file_name()
                        .to_str()
                        .map(|s| excluded_folders.iter().any(|excluded| s == excluded))
                        .unwrap_or(false);

                if dominated_by_excluded {
                    return false;
                }

                !e.file_name()
                    .to_str()
                    .map(|s| s.starts_with('.') || s == "logseq") // TODO: This is a temporary fix; a hidden config is better
                    .unwrap_or(false)
            })
            .flatten()
            .filter(|f| f.path().extension().and_then(|e| e.to_str()) == Some("md"))
            .collect_vec();

        // Read each file once, then build its rope and parse it in the same
        // parallel task so the rope is shared by every sub-parser.
        let (md_files, ropes): (HashMap<PathBuf, MDFile>, HashMap<PathBuf, Rope>) = md_file_paths
            .par_iter()
            .filter_map(|p| {
                let text = std::fs::read_to_string(p.path()).ok()?;
                let rope = Rope::from_str(&text);
                let path = PathBuf::from(p.path());
                let md_file = MDFile::with_rope(context, &text, &rope, path.clone());

                Some(((path.clone(), md_file), (path, rope)))
            })
            .unzip();

        Ok(Vault {
            ropes: ropes.into(),
            md_files: md_files.into(),
            root_dir: root_dir.into(),
        })
    }

    /// Forget a file (e.g. an unsaved buffer that was closed).
    pub fn remove_file(&mut self, path: &Path) {
        self.md_files.remove(path);
        self.ropes.remove(path);
    }

    pub fn update_vault(context: &Settings, old: &mut Vault, new_file: (&PathBuf, &str)) {
        let new_rope = Rope::from_str(new_file.1);
        let new_md_file = MDFile::with_rope(context, new_file.1, &new_rope, new_file.0.clone());
        let new = old.md_files.get_mut(new_file.0);
        match new {
            Some(file) => {
                *file = new_md_file;
            }
            None => {
                old.md_files.insert(new_file.0.into(), new_md_file);
            }
        };

        let rope_entry = old.ropes.get_mut(new_file.0);

        match rope_entry {
            Some(rope) => {
                *rope = new_rope;
            }
            None => {
                old.ropes.insert(new_file.0.into(), new_rope);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct MyHashMap<B: Hash>(HashMap<PathBuf, B>);

impl<B: Hash> Hash for MyHashMap<B> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // https://stackoverflow.com/questions/73195185/how-can-i-derive-hash-for-a-struct-containing-a-hashmap

        let mut pairs: Vec<_> = self.0.iter().collect();
        pairs.sort_by_key(|i| i.0);

        Hash::hash(&pairs, state);
    }
}

impl<B: Hash> Deref for MyHashMap<B> {
    type Target = HashMap<PathBuf, B>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

// implement DerefMut
impl<B: Hash> DerefMut for MyHashMap<B> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<B: Hash> From<HashMap<PathBuf, B>> for MyHashMap<B> {
    fn from(value: HashMap<PathBuf, B>) -> Self {
        MyHashMap(value)
    }
}

impl Hash for Vault {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.md_files.hash(state)
    }
}

fn find_range(referenceable: &Referenceable) -> Option<tower_lsp::lsp_types::Range> {
    match referenceable {
        Referenceable::File(..) => Some(tower_lsp::lsp_types::Range {
            start: tower_lsp::lsp_types::Position {
                line: 0,
                character: 0,
            },
            end: tower_lsp::lsp_types::Position {
                line: 0,
                character: 1,
            },
        }),
        _ => referenceable.get_range().map(|r| *r),
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
/// The in memory representation of the obsidian vault files. This data is exposed through an interface of methods to select the vaults data.
/// These methods do not do any interpretation or analysis of the data. That is up to the consumer of this struct. The methods are analogous to selecting on a database.
pub struct Vault {
    pub md_files: MyHashMap<MDFile>,
    pub ropes: MyHashMap<Rope>,
    root_dir: PathBuf,
}

/// Methods using vaults data
impl Vault {
    /// Select all references ([[link]] or #tag) in a file if path is some, else select all references in the vault.
    pub fn select_references<'a>(
        &'a self,
        path: Option<&'a Path>,
    ) -> Option<Vec<(&'a Path, &'a Reference)>> {
        match path {
            Some(path) => self
                .md_files
                .get(path)
                .map(|md| &md.references)
                .map(|vec| vec.iter().map(|i| (path, i)).collect()),
            None => Some(
                self.md_files
                    .iter()
                    .flat_map(|(path, md)| md.references.iter().map(|link| (path.as_path(), link)))
                    .collect(),
            ),
        }
    }

    pub fn select_referenceable_at_position<'a>(
        &'a self,
        path: &'a Path,
        position: Position,
    ) -> Option<Referenceable<'a>> {
        // If no other referenceables are under the cursor, the file should be returned.

        let referenceable_nodes = self.select_referenceable_nodes(Some(path));

        let referenceable = referenceable_nodes
            .into_iter()
            .flat_map(|referenceable| Some((referenceable.clone(), referenceable.get_range()?)))
            .find(|(_, range)| range_contains_position(range, position))
            .map(|tupl| tupl.0);

        match referenceable {
            None => self
                .md_files
                .iter()
                .find(|(iterpath, _)| *iterpath == path)
                .map(|(pathbuf, mdfile)| Referenceable::File(pathbuf, mdfile)),
            _ => referenceable,
        }
    }

    pub fn select_reference_at_position<'a>(
        &'a self,
        path: &'a Path,
        position: Position,
    ) -> Option<&'a Reference> {
        let links = self.select_references(Some(path))?;

        let (_path, reference) = links
            .into_iter()
            .find(|&l| range_contains_position(&l.1.data().range, position))?;

        Some(reference)
    }

    /// Select all linkable positions in the vault
    pub fn select_referenceable_nodes<'a>(
        &'a self,
        path: Option<&'a Path>,
    ) -> Vec<Referenceable<'a>> {
        match path {
            Some(path) => {
                let resolved_referenceables =
                    iter::once(self.md_files.get(path).map(|md| md.get_referenceables()))
                        .flatten()
                        .flatten()
                        .collect_vec();

                resolved_referenceables

                // TODO: Add unresolved referenceables
            }
            None => {
                let resolved_referenceables = self
                    .md_files
                    .values()
                    .par_bridge()
                    .into_par_iter()
                    .flat_map(|file| file.get_referenceables())
                    .collect::<Vec<_>>();

                // A link is unresolved when no resolved referenceable matches
                // it, by the same rules go-to-definition uses (case, heading
                // slugs, `./`/`../` paths relative to the linking note).
                // Candidates are bucketed by their file key to keep this cheap.
                let mut buckets: HashMap<String, Vec<&Referenceable>> = HashMap::new();
                for referenceable in &resolved_referenceables {
                    if let Some(key) = referenceable.link_candidate_key(self.root_dir()) {
                        buckets.entry(key).or_default().push(referenceable);
                    }
                }

                let unresolved = self.select_references(None).map(|references| {
                    references
                        .iter()
                        // Relative links with the same text can point at
                        // different notes from different folders.
                        .unique_by(|(path, reference)| {
                            let text = &reference.data().reference_text;
                            let folder = (text.starts_with("./") || text.starts_with("../"))
                                .then(|| path.parent());
                            (text, folder)
                        })
                        .par_bridge()
                        .into_par_iter()
                        .filter(|(path, reference)| {
                            let Some(key) = link_candidate_key(reference) else {
                                return true;
                            };
                            !buckets.get(&key).is_some_and(|candidates| {
                                candidates.iter().any(|referenceable| {
                                    reference.references(self.root_dir(), path, referenceable)
                                })
                            })
                        })
                        .flat_map(|(_, reference)| match reference {
                            Reference::WikiFileLink(data) | Reference::MDFileLink(data) => {
                                let mut path = self.root_dir().clone();
                                path.push(&reference.data().reference_text);

                                Some(Referenceable::UnresovledFile(path, &data.reference_text))

                                // match data.reference_text.chars().collect_vec().as_slice() {

                                //     [..,'.','m','d'] =>
                                //     ['.', '/', rest @ ..]
                                //     | ['/', rest @ ..]
                                //     | rest if !rest.contains(&'.') => Some(Referenceable::UnresovledFile(path, &data.reference_text)),
                                //     _ => None
                                // }
                            }
                            Reference::WikiHeadingLink(_data, end_path, heading)
                            | Reference::MDHeadingLink(_data, end_path, heading) => {
                                let mut path = self.root_dir().clone();
                                path.push(end_path);

                                Some(Referenceable::UnresolvedHeading(path, end_path, heading))
                            }
                            Reference::WikiIndexedBlockLink(_data, end_path, index)
                            | Reference::MDIndexedBlockLink(_data, end_path, index) => {
                                let mut path = self.root_dir().clone();
                                path.push(end_path);

                                Some(Referenceable::UnresovledIndexedBlock(path, end_path, index))
                            }
                            Reference::Tag(..)
                            | Reference::Footnote(..)
                            | Reference::LinkRef(..) => None,
                        })
                        .collect::<Vec<_>>()
                });

                resolved_referenceables
                    .into_iter()
                    .chain(unresolved.into_iter().flatten())
                    .collect()
            }
        }
    }

    pub fn select_line(&self, path: &Path, line: isize) -> Option<Vec<char>> {
        let rope = self.ropes.get(path)?;

        let usize: usize = line.try_into().ok()?;

        rope.get_line(usize)
            .map(|slice| slice.chars().collect_vec())
    }

    pub fn select_headings(&self, path: &Path) -> Option<&Vec<MDHeading>> {
        let md_file = self.md_files.get(path)?;
        let headings = &md_file.headings;
        Some(headings)
    }

    pub fn root_dir(&self) -> &PathBuf {
        &self.root_dir
    }

    pub fn select_references_for_referenceable(
        &self,
        referenceable: &Referenceable,
    ) -> Option<Vec<(&Path, &Reference)>> {
        let references = self.select_references(None)?;

        Some(Self::sort_newest_first(
            references
                .into_par_iter()
                .filter(|(ref_path, reference)| {
                    referenceable.matches_reference(&self.root_dir, reference, ref_path)
                })
                .collect(),
        ))
    }

    /// Same result as [`Vault::select_references_for_referenceable`], but only
    /// tests the candidates `index` returns instead of every reference in the
    /// vault. Use it when answering many such queries at once (e.g. code lens).
    pub fn select_references_for_referenceable_indexed<'a>(
        &'a self,
        index: &ReferenceIndex<'a>,
        referenceable: &Referenceable,
    ) -> Vec<(&'a Path, &'a Reference)> {
        Self::sort_newest_first(
            index
                .candidates(referenceable, &self.root_dir)
                .iter()
                .filter(|(ref_path, reference)| {
                    referenceable.matches_reference(&self.root_dir, reference, ref_path)
                })
                .copied()
                .collect(),
        )
    }

    /// Orders references by their file's modification time, newest first.
    fn sort_newest_first<'a>(
        references: Vec<(&'a Path, &'a Reference)>,
    ) -> Vec<(&'a Path, &'a Reference)> {
        references
            .into_par_iter()
            .map(|(path, reference)| {
                match std::fs::metadata(path).and_then(|meta| meta.modified()) {
                    Ok(modified) => (path, reference, modified),
                    Err(_) => (path, reference, SystemTime::UNIX_EPOCH),
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .sorted_by_key(|(_, _, modified)| *modified)
            .rev()
            .map(|(one, two, _)| (one, two))
            .collect()
    }

    /// Build a [`ReferenceIndex`] over every reference in the vault.
    pub fn reference_index(&self) -> ReferenceIndex<'_> {
        let mut index = ReferenceIndex::default();
        for (path, md_file) in self.md_files.iter() {
            let path = path.as_path();
            for reference in &md_file.references {
                let entry = (path, reference);
                match reference {
                    Tag(data) => index
                        .tags
                        .entry(first_tag_segment(&data.reference_text).to_string())
                        .or_default()
                        .push(entry),
                    Footnote(data) => index
                        .footnotes
                        .entry(path)
                        .or_default()
                        .entry(data.reference_text.clone())
                        .or_default()
                        .push(entry),
                    LinkRef(data) => index
                        .link_refs
                        .entry(path)
                        .or_default()
                        .entry(data.reference_text.to_lowercase())
                        .or_default()
                        .push(entry),
                    _ => {
                        if let Some(key) = link_candidate_key(reference) {
                            index.links.entry(key).or_default().push(entry);
                        }
                    }
                }
            }
        }
        index
    }

    pub fn select_referenceables_for_reference(
        &self,
        reference: &Reference,
        reference_path: &Path,
    ) -> Vec<Referenceable<'_>> {
        let referenceables = self.select_referenceable_nodes(None);

        referenceables
            .into_iter()
            .filter(|i| reference.references(self.root_dir(), reference_path, i))
            .collect()
    }

    /// Returns one [`SymbolInformation`] per name for the given referenceable,
    /// including any aliases defined in YAML frontmatter metadata.
    #[allow(deprecated)] // SymbolInformation::deprecated field is deprecated in lsp-types
    pub fn to_symbol_informations(&self, referenceable: &Referenceable) -> Vec<SymbolInformation> {
        let uri = match Url::from_file_path(referenceable.get_path()).ok() {
            Some(u) => u,
            None => return vec![],
        };
        let range = match find_range(referenceable) {
            Some(r) => r,
            None => return vec![],
        };
        let kind = match referenceable {
            Referenceable::File(_, _) => SymbolKind::FILE,
            Referenceable::Tag(_, _) => SymbolKind::CONSTANT,
            _ => SymbolKind::KEY,
        };

        let vault_name = referenceable
            .get_refname(self.root_dir())
            .map(|refname| refname.to_string());

        let alias_names: &[String] = match referenceable {
            Referenceable::File(_, mdfile) => match &mdfile.metadata {
                Some(meta) => meta.aliases(),
                None => &[],
            },
            _ => &[],
        };

        std::iter::once(vault_name)
            .chain(alias_names.iter().map(|a| Some(a.to_string())))
            .flatten()
            .map(|name| SymbolInformation {
                name,
                kind,
                location: Location {
                    uri: uri.clone(),
                    range,
                },
                container_name: None,
                tags: None,
                deprecated: None,
            })
            .collect()
    }
}

pub enum Preview {
    Text(String),

    Empty,
}

impl From<String> for Preview {
    fn from(value: String) -> Self {
        Preview::Text(value)
    }
}

use Preview::*;

impl Vault {
    pub fn select_referenceable_preview(&self, referenceable: &Referenceable) -> Option<Preview> {
        if self
            .ropes
            .get(referenceable.get_path())
            .is_some_and(|rope| rope.len_lines() == 1)
        {
            return Some(Empty);
        }

        match referenceable {
            Referenceable::LinkRefDef(..) => {
                // A definition may wrap across lines; show all of them.
                let range = referenceable.get_range()?;
                Some(
                    (range.start.line..=range.end.line)
                        .filter_map(|ln| self.select_line(referenceable.get_path(), ln as isize))
                        .map(String::from_iter)
                        .join("")
                        .into(),
                )
            }
            Referenceable::Footnote(_, _) => {
                let range = referenceable.get_range()?;
                Some(
                    String::from_iter(
                        self.select_line(referenceable.get_path(), range.start.line as isize)?,
                    )
                    .into(),
                )
            }
            Referenceable::Heading(_, _) => {
                let range = referenceable.get_range()?;
                Some(
                    (range.start.line..=range.end.line + 10)
                        .filter_map(|ln| self.select_line(referenceable.get_path(), ln as isize)) // flatten those options!
                        .map(String::from_iter)
                        .join("")
                        .into(),
                )
            }
            Referenceable::IndexedBlock(_, _) => {
                let range = referenceable.get_range()?;
                self.select_line(referenceable.get_path(), range.start.line as isize)
                    .map(String::from_iter)
                    .map(Into::into)
            }
            Referenceable::File(_, _) => {
                Some(
                    (0..=13)
                        .filter_map(|ln| self.select_line(referenceable.get_path(), ln as isize)) // flatten those options!
                        .map(String::from_iter)
                        .join("")
                        .into(),
                )
            }
            Referenceable::Tag(_, _) => None,
            Referenceable::UnresovledFile(_, _) => None,
            Referenceable::UnresolvedHeading(_, _, _) => None,
            Referenceable::UnresovledIndexedBlock(_, _, _) => None,
        }
    }

    pub fn select_blocks(&self) -> Vec<Block<'_>> {
        self.ropes
            .par_iter()
            .map(|(path, rope)| {
                // Lines past `max_indexed_lines` can't become link targets
                // (their block ids would never be indexed), so don't offer them.
                let limit = self
                    .md_files
                    .get(path)
                    .and_then(|file| file.indexed_line_limit)
                    .unwrap_or(usize::MAX);
                rope.lines()
                    .take(limit)
                    .enumerate()
                    .map(|(i, line)| {
                        // `as_str` is `None` for a line that spans two rope
                        // chunks; copy only those lines.
                        let string: std::borrow::Cow<str> = match line.as_str() {
                            Some(string) => string.into(),
                            None => line.to_string().into(),
                        };
                        let content = string.trim_end_matches(['\n', '\r']);
                        // The block's end is the end of its text (before any
                        // line break), in characters as LSP positions use.
                        let end = content.chars().count() as u32;
                        let text = match string {
                            std::borrow::Cow::Borrowed(string) => {
                                std::borrow::Cow::Borrowed(string.trim())
                            }
                            std::borrow::Cow::Owned(ref string) => {
                                std::borrow::Cow::Owned(string.trim().to_string())
                            }
                        };

                        Block {
                            text,
                            range: MyRange(tower_lsp::lsp_types::Range {
                                start: Position {
                                    line: i as u32,
                                    character: 0,
                                },
                                end: Position {
                                    line: i as u32,
                                    character: end,
                                },
                            }),
                            file: path,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .flatten()
            .filter(|block| !block.text.is_empty())
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Block<'a> {
    pub text: std::borrow::Cow<'a, str>,
    pub range: MyRange,
    pub file: &'a Path,
}

impl AsRef<str> for Block<'_> {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

pub trait Rangeable {
    fn range(&self) -> &MyRange;

    fn includes_position(&self, position: Position) -> bool {
        let range = self.range();
        (range.start.line < position.line
            || (range.start.line == position.line && range.start.character <= position.character))
            && (range.end.line > position.line
                || (range.end.line == position.line && range.end.character >= position.character))
    }
}

impl Rangeable for MDHeading {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

impl Rangeable for MDFootnote {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

impl Rangeable for MDIndexedBlock {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

impl Rangeable for MDTag {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

impl Rangeable for MDLinkReferenceDefinition {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

impl Rangeable for Reference {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

#[derive(Debug, PartialEq, Eq, Default, Hash, Clone)]
pub struct MDFile {
    pub references: Vec<Reference>,
    pub headings: Vec<MDHeading>,
    pub indexed_blocks: Vec<MDIndexedBlock>,
    pub tags: Vec<MDTag>,
    pub footnotes: Vec<MDFootnote>,
    pub path: PathBuf,
    pub link_reference_definitions: Vec<MDLinkReferenceDefinition>,
    pub metadata: Option<MDMetadata>,
    pub codeblocks: Vec<MDCodeBlock>,
    /// `Some(n)` when `max_indexed_lines` stopped parsing after line `n`.
    pub indexed_line_limit: Option<usize>,
}

impl MDFile {
    #[cfg(test)]
    fn new(context: &Settings, text: &str, path: PathBuf) -> MDFile {
        Self::with_rope(context, text, &Rope::from_str(text), path)
    }

    /// Parse a file. `rope` must be built from `text` (the full file text);
    /// it is shared by every sub-parser to convert byte offsets to positions,
    /// so the whole file is never re-scanned per match.
    fn with_rope(context: &Settings, full_text: &str, rope: &Rope, path: PathBuf) -> MDFile {
        // With `max_indexed_lines`, items are only parsed from this prefix.
        // Code blocks and frontmatter are still read from the full text so
        // that a fence or frontmatter block cut by the cap keeps masking the
        // lines inside it.
        let text = indexed_text(full_text, context.max_indexed_lines);
        let capped = text.len() < full_text.len();
        // Paths come from `document::document_path` or the vault walk, so they
        // have a file stem; never panic if one slips through (issue #536).
        let file_name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();

        // Each sub-parser is an independent regex pass over the whole text, so
        // run them in parallel; this matters for very long files.
        let mut code_blocks = Vec::new();
        let mut links = Vec::new();
        let mut headings = Vec::new();
        let mut footnotes = Vec::new();
        let mut link_refs = Vec::new();
        let mut indexed_blocks = Vec::new();
        let mut tags = Vec::new();
        let mut metadata = None;
        rayon::scope(|s| {
            s.spawn(|_| code_blocks = MDCodeBlock::parse(full_text, rope).collect_vec());
            s.spawn(|_| links = Reference::parse(text, rope, file_name).collect_vec());
            s.spawn(|_| headings = MDHeading::parse(text, rope).collect_vec());
            s.spawn(|_| footnotes = MDFootnote::parse(text, rope).collect_vec());
            s.spawn(|_| link_refs = MDLinkReferenceDefinition::parse(text, rope).collect_vec());
            s.spawn(|_| indexed_blocks = MDIndexedBlock::parse(text, rope).collect_vec());
            s.spawn(|_| tags = MDTag::parse(text, rope).collect_vec());
            s.spawn(|_| metadata = MDMetadata::new(full_text));
        });

        if capped {
            // MDHeading::parse skips frontmatter only when it can see its
            // closing `---`; drop YAML comment "headings" the cap cut off.
            let end = MDHeading::frontmatter_end(full_text);
            let end = MyRange::from_range(rope, end..end).start;
            headings.retain(|h| {
                (h.range.start.line, h.range.start.character) >= (end.line, end.character)
            });
        }

        let in_codeblock = CodeBlockIndex::new(&code_blocks);
        // Tag uses follow `tags_in_codeblocks`, like the tags themselves;
        // links follow `references_in_codeblocks`.
        links.retain(|it| match it {
            Reference::Tag(..) => context.tags_in_codeblocks || !in_codeblock.includes(it),
            _ => context.references_in_codeblocks || !in_codeblock.touches(it),
        });
        if !context.tags_in_codeblocks {
            tags.retain(|it| !in_codeblock.includes(it));
        }
        headings.retain(|it| !in_codeblock.includes(it));
        footnotes.retain(|it| !in_codeblock.includes(it));
        link_refs.retain(|it| !in_codeblock.includes(it));
        indexed_blocks.retain(|it| !in_codeblock.includes(it));

        // Parse frontmatter tags and add them to both tags and references
        let frontmatter_tags = metadata
            .as_ref()
            .map(|m| MDTag::from_frontmatter(full_text, rope, m))
            .unwrap_or_default();

        let frontmatter_tag_refs: Vec<Reference> = frontmatter_tags
            .iter()
            .map(|tag| {
                Tag(ReferenceData {
                    display_text: None,
                    range: tag.range,
                    reference_text: format!("#{}", tag.tag_ref),
                })
            })
            .collect();

        let mut all_tags = tags;
        all_tags.extend(frontmatter_tags);

        let mut all_links = links;
        all_links.extend(frontmatter_tag_refs);

        MDFile {
            references: all_links,
            headings,
            indexed_blocks,
            tags: all_tags,
            footnotes,
            path,
            link_reference_definitions: link_refs,
            metadata,
            codeblocks: code_blocks,
            indexed_line_limit: capped.then_some(context.max_indexed_lines),
        }
    }

    pub fn file_name(&self) -> Option<&str> {
        self.path.file_stem()?.to_str()
    }
}

impl MDFile {
    fn get_referenceables(&self) -> Vec<Referenceable<'_>> {
        let MDFile {
            references: _,
            headings,
            indexed_blocks,
            tags,
            footnotes,
            path: _,
            link_reference_definitions,
            metadata: _,
            codeblocks: _,
            indexed_line_limit: _,
        } = self;

        iter::once(Referenceable::File(&self.path, self))
            .chain(
                headings
                    .iter()
                    .map(|heading| Referenceable::Heading(&self.path, heading)),
            )
            .chain(
                indexed_blocks
                    .iter()
                    .map(|block| Referenceable::IndexedBlock(&self.path, block)),
            )
            .chain(tags.iter().map(|tag| Referenceable::Tag(&self.path, tag)))
            .chain(
                footnotes
                    .iter()
                    .map(|footnote| Referenceable::Footnote(&self.path, footnote)),
            )
            .chain(
                link_reference_definitions
                    .iter()
                    .map(|link_ref| Referenceable::LinkRefDef(&self.path, link_ref)),
            )
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq, Default, Clone, Hash)]
pub struct ReferenceData {
    pub reference_text: String,
    pub display_text: Option<String>,
    pub range: MyRange,
}

type File = String;
type Specialref = String;

// TODO: I should probably make this my own hash trait so it is more clear what it does
impl Hash for Reference {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.data().reference_text.hash(state)
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Reference {
    Tag(ReferenceData),
    WikiFileLink(ReferenceData),
    WikiHeadingLink(ReferenceData, File, Specialref),
    WikiIndexedBlockLink(ReferenceData, File, Specialref),
    MDFileLink(ReferenceData),
    MDHeadingLink(ReferenceData, File, Specialref),
    MDIndexedBlockLink(ReferenceData, File, Specialref),
    Footnote(ReferenceData),
    LinkRef(ReferenceData),
}

impl Deref for Reference {
    type Target = ReferenceData;
    fn deref(&self) -> &Self::Target {
        self.data()
    }
}

impl Default for Reference {
    fn default() -> Self {
        WikiFileLink(ReferenceData::default())
    }
}

use Reference::*;

use crate::config::Settings;

use self::{metadata::MDMetadata, parsing::MDCodeBlock};

impl Reference {
    pub fn data(&self) -> &ReferenceData {
        match &self {
            Tag(data, ..) => data,
            WikiFileLink(data, ..) => data,
            WikiHeadingLink(data, ..) => data,
            WikiIndexedBlockLink(data, ..) => data,
            Footnote(data) => data,
            MDFileLink(data, ..) => data,
            MDHeadingLink(data, ..) => data,
            MDIndexedBlockLink(data, ..) => data,
            LinkRef(data, ..) => data,
        }
    }

    /// Parse references from a standalone snippet of text (e.g. a single line).
    /// Builds its own rope; for whole files use [`Reference::parse`] with the
    /// file's rope so that it is only built once.
    pub fn new(text: &str, file_name: &str) -> std::vec::IntoIter<Reference> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope, file_name)
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub fn parse<'a>(
        text: &'a str,
        rope: &'a Rope,
        file_name: &'a str,
    ) -> impl Iterator<Item = Reference> + 'a {
        static WIKI_LINK_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"\[\[(?<filepath>[^\[\]\|\#]+?)?(?<ending>\.md)?(\#(?<infileref>[^\[\]\|]+))?(\|(?<display>[^\[\]\|]+))?\]\]")

                .unwrap()
        }); // A [[link]] that does not have any [ or ] in it

        let wiki_links = || {
            WIKI_LINK_RE
                .captures_iter(text)
                .filter(|captures| {
                    matches!(
                        captures.name("ending").map(|ending| ending.as_str()),
                        Some(".md") | None
                    )
                })
                .flat_map(RegexTuple::new)
                .flat_map(|regextuple| {
                    generic_link_constructor::<WikiReferenceConstructor>(
                        rope, file_name, regextuple,
                    )
                })
        };

        static MD_LINK_RE: Lazy<Regex> = Lazy::new(|| {
            // Two destination forms: `<...>` may contain spaces and parentheses
            // (#591); a bare destination allows only balanced parentheses, so
            // `[]()` followed by `)` stays an empty link (#289). Neither spans lines.
            Regex::new(concat!(
                r"\[(?<display>[^\[\]]*?)\]\(",
                r"(?:<(?<afilepath>(\.?\/)?[^\[\]\|\#<>\n]+?)?(?<aending>\.md)?(\#(?<ainfileref>[^\[\]\|<>\n]+?))?>",
                r"|(?<filepath>(\.?\/)?(?:[^\[\]\|\#<>()\n]|\([^\[\]\|\#<>()\n]*\))+?)?(?<ending>\.md)?",
                r"(\#(?<infileref>(?:[^\[\]\|<>()\n]|\([^\[\]\|<>()\n]*\))+?))?)",
                r"\)"
            ))
            .expect("MD Link Not Constructing")
        }); // [display](relativePath) or [display](<relative path>)

        let md_links = || {
            MD_LINK_RE
                .captures_iter(text)
                .flat_map(RegexTuple::new)
                .flat_map(|regextuple| {
                    generic_link_constructor::<MDReferenceConstructor>(rope, file_name, regextuple)
                })
        };

        let tags = || {
            MDTag::parse(text, rope).map(|tag| {
                Tag(ReferenceData {
                    display_text: None,
                    range: tag.range,
                    reference_text: format!("#{}", tag.tag_ref),
                })
            })
        };

        static FOOTNOTE_LINK_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?<start>\[?)(?<full>\[(?<index>\^[^\[\] ]+)\])(?<end>:?)").unwrap()
        });
        let footnote_references = || {
            FOOTNOTE_LINK_RE
            .captures_iter(text)
            .filter(|capture| matches!(
                (capture.name("start"), capture.name("end")),
                (Some(start), Some(end)) if !start.as_str().starts_with('[') && !end.as_str().ends_with(':'))
            )
            .flat_map(
                |capture| match (capture.name("full"), capture.name("index")) {
                    (Some(full), Some(index)) => Some((full, index)),
                    _ => None,
                },
            )
            .map(|(outer, index)| {
                Footnote(ReferenceData {
                    reference_text: index.as_str().into(),
                    range: MyRange::from_range(rope, outer.range()),
                    display_text: None,
                })
            })
        };

        let link_ref_defs = link_ref_def::parse_link_ref_defs(text);
        let link_ref_references: Vec<Reference> = if !link_ref_defs.is_empty() {
            // Shortcut references `[label]`; the label may wrap across lines. Only labels
            // with a definition in this file are references (as in CommonMark).
            static LINK_REF_RE: Lazy<Regex> = Lazy::new(|| {
                Regex::new(r"([^\[]|^)(?<full>\[(?<index>[^\^\[\]][^\[\]]*)\])([^\]\(\:]|$)")
                    .unwrap()
            });

            let labels: HashSet<String> = link_ref_defs
                .iter()
                .map(|def| link_ref_def::normalize_label(&def.label))
                .collect();
            let is_in_definition = |pos: usize| {
                let idx = link_ref_defs.partition_point(|def| def.span.start <= pos);
                idx > 0 && link_ref_defs[idx - 1].span.contains(&pos)
            };

            LINK_REF_RE
                .captures_iter(text)
                .flat_map(
                    |capture| match (capture.name("full"), capture.name("index")) {
                        (Some(full), Some(index)) => Some((full, index)),
                        _ => None,
                    },
                )
                .filter(|(outer, index)| {
                    !is_in_definition(outer.start())
                        && !index
                            .as_str()
                            .split('\n')
                            .skip(1)
                            .any(|line| line.trim().is_empty())
                        && labels.contains(&link_ref_def::normalize_label(index.as_str()))
                })
                .map(|(outer, index)| {
                    LinkRef(ReferenceData {
                        reference_text: link_ref_def::collapse_whitespace(index.as_str()),
                        range: MyRange::from_range(rope, outer.range()),
                        display_text: None,
                    })
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };

        // Independent regex passes over the whole text; run them in parallel.
        let ((wiki_links, md_links), (tags, footnote_references)) = rayon::join(
            || rayon::join(|| wiki_links().collect_vec(), || md_links().collect_vec()),
            || {
                rayon::join(
                    || tags().collect_vec(),
                    || footnote_references().collect_vec(),
                )
            },
        );

        wiki_links
            .into_iter()
            .chain(md_links)
            .chain(tags)
            .chain(footnote_references)
            .chain(link_ref_references)
    }

    pub fn references(
        &self,
        root_dir: &Path,
        file_path: &Path,
        referenceable: &Referenceable,
    ) -> bool {
        let text = &self.data().reference_text;
        match referenceable {
            &Referenceable::Tag(_, _) => {
                match self {
                    Tag(..) => {
                        referenceable
                            .get_refname(root_dir)
                            .map(|thing| thing.to_string())
                            == Some(text.to_string())
                    }

                    WikiFileLink(_) => false,
                    WikiHeadingLink(_, _, _) => false,
                    WikiIndexedBlockLink(_, _, _) => false,
                    MDFileLink(_) => false,
                    MDHeadingLink(_, _, _) => false,
                    MDIndexedBlockLink(_, _, _) => false,
                    Footnote(_) => false,
                    LinkRef(_) => false, // (no I don't write all of these by hand; I use rust-analyzers code action; I do this because when I add new item to the Reference enum, I want workspace errors everywhere relevant)
                }
            }
            &Referenceable::Footnote(path, _footnote) => match self {
                Footnote(..) => {
                    referenceable.get_refname(root_dir).as_deref() == Some(text)
                        && path.as_path() == file_path
                }
                Tag(_) => false,
                WikiFileLink(_) => false,
                WikiHeadingLink(_, _, _) => false,
                WikiIndexedBlockLink(_, _, _) => false,
                MDFileLink(_) => false,
                MDHeadingLink(_, _, _) => false,
                MDIndexedBlockLink(_, _, _) => false,
                LinkRef(_) => false,
            },
            &Referenceable::File(..) | &Referenceable::UnresovledFile(..) => match self {
                MDFileLink(ReferenceData {
                    reference_text: file_ref_text,
                    ..
                })
                | WikiFileLink(ReferenceData {
                    reference_text: file_ref_text,
                    ..
                }) => link_matches(root_dir, file_path, file_ref_text, referenceable),
                Tag(_) => false,
                WikiHeadingLink(_, _, _) => false,
                WikiIndexedBlockLink(_, _, _) => false,
                MDHeadingLink(_, _, _) => false,
                MDIndexedBlockLink(_, _, _) => false,
                Footnote(_) => false,
                LinkRef(_) => false,
            },
            // Heading links resolve to headings and block links (`#^id`) to
            // blocks only, even when a block id equals a heading's text (#153).
            &Referenceable::Heading(
                ..,
                MDHeading {
                    heading_text: infile_ref,
                    ..
                },
            )
            | &Referenceable::UnresolvedHeading(.., infile_ref) => match self {
                WikiHeadingLink(.., file_ref_text, link_infile_ref)
                | MDHeadingLink(.., file_ref_text, link_infile_ref) => {
                    link_matches(root_dir, file_path, file_ref_text, referenceable)
                        && heading_to_slug(&link_infile_ref.to_lowercase())
                            == heading_to_slug(&infile_ref.to_lowercase())
                }
                WikiIndexedBlockLink(..) | MDIndexedBlockLink(..) => false,
                Tag(_) => false,
                WikiFileLink(_) => false,
                MDFileLink(_) => false,
                Footnote(_) => false,
                LinkRef(_) => false,
            },
            &Referenceable::IndexedBlock(
                ..,
                MDIndexedBlock {
                    index: infile_ref, ..
                },
            )
            | &Referenceable::UnresovledIndexedBlock(.., infile_ref) => match self {
                WikiIndexedBlockLink(.., file_ref_text, link_infile_ref)
                | MDIndexedBlockLink(.., file_ref_text, link_infile_ref) => {
                    link_matches(root_dir, file_path, file_ref_text, referenceable)
                        && heading_to_slug(&link_infile_ref.to_lowercase())
                            == heading_to_slug(&infile_ref.to_lowercase())
                }
                WikiHeadingLink(..) | MDHeadingLink(..) => false,
                Tag(_) => false,
                WikiFileLink(_) => false,
                MDFileLink(_) => false,
                Footnote(_) => false,
                LinkRef(_) => false,
            },
            Referenceable::LinkRefDef(path, _link_ref) => match self {
                Tag(_) => false,
                WikiFileLink(_) => false,
                WikiHeadingLink(_, _, _) => false,
                WikiIndexedBlockLink(_, _, _) => false,
                MDFileLink(_) => false,
                MDHeadingLink(_, _, _) => false,
                MDIndexedBlockLink(_, _, _) => false,
                Footnote(_) => false,
                LinkRef(data) => {
                    Some(link_ref_def::normalize_label(&data.reference_text))
                        == referenceable
                            .get_refname(root_dir)
                            .as_deref()
                            .map(|string| link_ref_def::normalize_label(string))
                        && file_path == *path
                }
            },
        }
    }
}

struct RegexTuple<'a> {
    range: Match<'a>,
    file_path: Option<Match<'a>>,
    infile_ref: Option<Match<'a>>,
    display_text: Option<Match<'a>>,
    has_md_ending: bool,
}

impl RegexTuple<'_> {
    fn new(capture: Captures) -> Option<RegexTuple> {
        // Markdown links capture an `<...>` destination under `a`-prefixed names.
        let group = |name: &str| {
            capture
                .name(name)
                .or_else(|| capture.name(&format!("a{name}")))
        };
        let has_md_ending = group("ending").is_some();
        match (
            capture.get(0),
            group("filepath"),
            group("infileref"),
            capture.name("display"),
        ) {
            (Some(range), file_path, infile_ref, display_text) => Some(RegexTuple {
                range,
                file_path,
                infile_ref,
                display_text,
                has_md_ending,
            }),
            _ => None,
        }
    }
}

trait ParseableReferenceConstructor {
    fn new_heading(data: ReferenceData, path: &str, heading: &str) -> Reference;
    fn new_file_link(data: ReferenceData) -> Reference;
    fn new_indexed_block_link(data: ReferenceData, path: &str, index: &str) -> Reference;
} // TODO: Turn this into a macro

struct WikiReferenceConstructor;
struct MDReferenceConstructor;

impl ParseableReferenceConstructor for WikiReferenceConstructor {
    fn new_heading(data: ReferenceData, path: &str, heading: &str) -> Reference {
        Reference::WikiHeadingLink(data, path.into(), heading.into())
    }
    fn new_file_link(data: ReferenceData) -> Reference {
        Reference::WikiFileLink(data)
    }
    fn new_indexed_block_link(data: ReferenceData, path: &str, index: &str) -> Reference {
        Reference::WikiIndexedBlockLink(data, path.into(), index.into())
    }
}

impl ParseableReferenceConstructor for MDReferenceConstructor {
    fn new_heading(data: ReferenceData, path: &str, heading: &str) -> Reference {
        Reference::MDHeadingLink(data, path.into(), heading.into())
    }
    fn new_file_link(data: ReferenceData) -> Reference {
        Reference::MDFileLink(data)
    }
    fn new_indexed_block_link(data: ReferenceData, path: &str, index: &str) -> Reference {
        Reference::MDIndexedBlockLink(data, path.into(), index.into())
    }
}

/// Returns true if the path ends with a known non-markdown file extension
/// (images, media, documents, archives, etc.) that should not be treated
/// as a markdown note reference. Source-code and text extensions are not
/// listed: dotted note names like `meeting.log` or `notes.py` are common (#292).
pub fn has_non_markdown_extension(path: &str) -> bool {
    static NON_MD_EXT_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)\.(png|jpe?g|gif|svg|bmp|webp|ico|tiff?|pdf|mp[34]|webm|mov|avi|mkv|flac|wav|ogg|mp3|aac|zip|tar|gz|bz2|xz|rar|7z|exe|dll|so|wasm|csv|xlsx?|docx?|pptx?|odt|ods|odp|epub|db|sqlite)$").unwrap()
    });
    NON_MD_EXT_RE.is_match(path)
}

/// Links to URLs and other URI schemes (`https://`, `mailto:`, `tel:`, ...)
/// are not note references (#413). Only `scheme://` and a fixed set of
/// opaque schemes count: a note may well be named `Re: meeting`.
fn is_external_uri(path: &str) -> bool {
    static URI_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"(?i)^(?:[a-z][a-z0-9+.-]*://|(?:mailto|tel|sms|callto|data|geo|magnet|javascript):)",
        )
        .unwrap()
    });
    URI_RE.is_match(path)
}

fn generic_link_constructor<T: ParseableReferenceConstructor>(
    rope: &Rope,
    file_name: &str,
    RegexTuple {
        range,
        file_path,
        infile_ref,
        display_text,
        has_md_ending,
    }: RegexTuple,
) -> Option<Reference> {
    // `[[ note | Custom ]]`: whitespace around the parts is not part of the name (#418).
    let file_path = file_path
        .map(|path| path.as_str().trim())
        .filter(|path| !path.is_empty());
    let infile_ref = infile_ref.map(|infile| infile.as_str().trim());
    let display_text = display_text.map(|display| display.as_str().trim());

    if file_path.is_some_and(is_external_uri) {
        return None;
    }

    // Filter out file paths that end with known non-markdown extensions
    // (e.g., .png, .pdf, .jpg). These are attachment/media references, not note links.
    // Skip this check if .md was explicitly present (e.g., [[image.png.md]] is a valid note).
    if !has_md_ending && file_path.is_some_and(has_non_markdown_extension) {
        return None;
    }

    // Percent-encoded paths and headings (`#Some%20Heading`) are decoded (#412).
    let decode =
        |text: &str| urlencoding::decode(text).map_or_else(|_| text.to_string(), |d| d.to_string());
    let decoded_filepath = file_path
        .map(decode)
        .unwrap_or_else(|| file_name.to_string());
    let infile_ref = infile_ref.map(decode);
    let infile_ref = infile_ref.as_deref();

    match (range, decoded_filepath.as_str(), infile_ref, display_text) {
        // Pure file reference as there is no infileref such as #... for headings or #^... for indexed blocks
        (full, filepath, None, display) => Some(T::new_file_link(ReferenceData {
            reference_text: filepath.into(),
            range: MyRange::from_range(rope, full.range()),
            display_text: display.map(|d| d.into()),
        })),
        (full, filepath, Some(infile), display) if infile.get(0..1) == Some("^") => {
            Some(T::new_indexed_block_link(
                ReferenceData {
                    reference_text: format!("{}#{}", filepath, infile),
                    range: MyRange::from_range(rope, full.range()),
                    display_text: display.map(|d| d.into()),
                },
                filepath,
                &infile[1..], // drop the ^ for the index
            ))
        }
        (full, filepath, Some(infile), display) => Some(T::new_heading(
            ReferenceData {
                reference_text: format!("{}#{}", filepath, infile),
                range: MyRange::from_range(rope, full.range()),
                display_text: display.map(|d| d.into()),
            },
            filepath,
            infile,
        )),
    }
}

#[derive(Eq, PartialEq, Debug, PartialOrd, Ord, Clone, Hash)]
pub struct HeadingLevel(pub usize);

impl Default for HeadingLevel {
    fn default() -> Self {
        HeadingLevel(1)
    }
}

#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct MDHeading {
    pub heading_text: String,
    pub range: MyRange,
    pub level: HeadingLevel,
}

impl Hash for MDHeading {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.level.hash(state);
        self.heading_text.hash(state)
    }
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
pub struct MyRange(pub tower_lsp::lsp_types::Range);

impl MyRange {
    pub fn from_range(rope: &Rope, range: Range<usize>) -> MyRange {
        // convert from byte offset to char offset
        let char_start = rope.byte_to_char(range.start);
        let char_end = rope.byte_to_char(range.end);

        let start_line = rope.char_to_line(char_start);
        let start_offset = char_start - rope.line_to_char(start_line);

        let end_line = rope.char_to_line(char_end);
        let end_offset = char_end - rope.line_to_char(end_line);

        tower_lsp::lsp_types::Range {
            start: Position {
                line: start_line as u32,
                character: start_offset as u32,
            },
            end: Position {
                line: end_line as u32,
                character: end_offset as u32,
            },
        }
        .into()
    }
}

impl Hash for MyRange {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.start.line.hash(state);
        self.0.start.character.hash(state);
        self.0.end.character.hash(state);
        self.0.end.character.hash(state);
    }
}

impl Deref for MyRange {
    type Target = tower_lsp::lsp_types::Range;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<tower_lsp::lsp_types::Range> for MyRange {
    fn from(range: tower_lsp::lsp_types::Range) -> Self {
        MyRange(range)
    }
}

impl MDHeading {
    /// Byte offset where a leading `---` frontmatter block ends (0 if none).
    fn frontmatter_end(text: &str) -> usize {
        static FRONTMATTER_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^---\n(\n|.)*?\n---").unwrap());
        FRONTMATTER_RE.find(text).map(|m| m.end()).unwrap_or(0)
    }

    #[cfg(test)]
    fn new(text: &str) -> std::vec::IntoIter<MDHeading> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    fn parse<'a>(text: &'a str, rope: &'a Rope) -> impl Iterator<Item = MDHeading> + 'a {
        // CommonMark ATX headings open with 1–6 `#` at the start of a
        // line's content. `#+` would treat `####### x` as a heading, and an
        // unanchored `#{1,6}` would still match the last six hashes of a
        // seven-hash line (or the `# x` in `the C# compiler`).
        //
        // Before the `#` run we allow any sequence of container markers in
        // any nesting order — blockquotes / Obsidian callouts (`> ## x`,
        // `> > # x`) and list items (`- # x`, `1. # x`, `- > # x`,
        // `- - # x`) — and any indentation. Indentation is not limited to
        // three spaces because a list continuation line (`    ## x` under
        // a nested item) is a heading too, and telling it apart from an
        // indented code block needs list context a regex does not have;
        // headings in code blocks are not excluded anyway.
        static HEADING_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(
                r"(?m)^(?:[ \t]*(?:>[ \t]?|(?:[-*+]|\d{1,9}[.)])[ \t]+))*[ \t]*(?<starter>#{1,6}) (?<heading_text>.+)",
            )
            .unwrap()
        });

        // Compute the byte offset where frontmatter ends so we can skip
        // YAML comment lines (which start with `#`) that would otherwise
        // be misinterpreted as markdown headings.
        let frontmatter_end = Self::frontmatter_end(text);

        let headings = HEADING_RE
            .captures_iter(text)
            .flat_map(
                |c| match (c.get(0), c.name("heading_text"), c.name("starter")) {
                    (Some(full), Some(text), Some(starter)) => Some((full, text, starter)),
                    _ => None,
                },
            )
            .filter(move |(full_heading, _, _)| full_heading.start() >= frontmatter_end)
            .map(|(full_heading, heading_match, starter)| MDHeading {
                heading_text: heading_match.as_str().trim_end().into(),
                // Start at the `#` run, not at the line start: rename
                // replaces this range with `## new name`, which must not
                // eat a `> ` / `- ` container prefix or indentation.
                range: MyRange::from_range(rope, starter.start()..full_heading.end()),
                level: HeadingLevel(starter.as_str().len()),
            });

        headings
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct MDIndexedBlock {
    /// THe index of the block; does not include '^'
    pub index: String,
    pub range: MyRange,
}

impl Hash for MDIndexedBlock {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl MDIndexedBlock {
    #[cfg(test)]
    fn new(text: &str) -> std::vec::IntoIter<MDIndexedBlock> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    fn parse<'a>(text: &'a str, rope: &'a Rope) -> impl Iterator<Item = MDIndexedBlock> + 'a {
        static INDEXED_BLOCK_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r".+ (\^(?<index>\w+))").unwrap());

        let indexed_blocks = INDEXED_BLOCK_RE
            .captures_iter(text)
            .flat_map(|c| match (c.get(1), c.name("index")) {
                (Some(full), Some(index)) => Some((full, index)),
                _ => None,
            })
            .map(|(full, index)| MDIndexedBlock {
                index: index.as_str().into(),
                range: MyRange::from_range(rope, full.range()),
            });

        indexed_blocks
    } // Make this better identify the full blocks
}

#[derive(Debug, Eq, PartialEq, Clone)]
pub struct MDFootnote {
    pub index: String,
    pub footnote_text: String,
    pub range: MyRange,
}

impl Hash for MDFootnote {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
        self.footnote_text.hash(state);
    }
}

impl MDFootnote {
    #[cfg(test)]
    fn new(text: &str) -> std::vec::IntoIter<MDFootnote> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    fn parse<'a>(text: &'a str, rope: &'a Rope) -> impl Iterator<Item = MDFootnote> + 'a {
        // static FOOTNOTE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r".+ (\^(?<index>\w+))").unwrap());
        static FOOTNOTE_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"\[(?<index>\^[^ \[\]]+)\]\:(?<text>.+)").unwrap());

        let footnotes = FOOTNOTE_RE
            .captures_iter(text)
            .flat_map(|c| match (c.get(0), c.name("index"), c.name("text")) {
                (Some(full), Some(index), Some(footnote_text)) => {
                    Some((full, index, footnote_text))
                }
                _ => None,
            })
            .map(|(full, index, footnote_text)| MDFootnote {
                footnote_text: footnote_text.as_str().trim_start().into(),
                index: index.as_str().into(),
                range: MyRange::from_range(rope, full.range()),
            });

        footnotes
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct MDTag {
    pub tag_ref: String,
    pub range: MyRange,
}

impl Hash for MDTag {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.tag_ref.hash(state);
    }
}

impl MDTag {
    #[cfg(test)]
    fn new(text: &str) -> std::vec::IntoIter<MDTag> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    fn parse<'a>(text: &'a str, rope: &'a Rope) -> impl Iterator<Item = MDTag> + 'a {
        static TAG_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r#"(?x)
                # 1. Boundary assertion: The tag must be preceded by the start of the string, a newline, or whitespace.
                #    Using a non-capturing group (?:...) for efficiency.
                (?: \A | \n | \s )
        
                # 2. <full> capturing group: Captures the entire tag, including the '#' character.
                (?<full>
                    \#          # Matches the literal '#' character.
                    
                    # 3. <tag> capturing group: Captures the actual content of the tag.
                    (?<tag>
                        # First character of the tag:
                        # Cannot be a digit. Can be letters (Unicode), underscore, hyphen, slash, or various quotes.
                        [\p{L}_/'"‘’“”-]
        
                        # Subsequent characters of the tag:
                        # Can be letters (Unicode), digits, underscore, hyphen, slash, or various quotes.
                        [\p{L}0-9_/'"‘’“”-]*
                    )
                )
    "#).unwrap()
        });

        let tagged_blocks = TAG_RE
            .captures_iter(text)
            .flat_map(|c| match (c.name("full"), c.name("tag")) {
                (Some(full), Some(index)) => Some((full, index)),
                _ => None,
            })
            .filter(|(_, index)| index.as_str().chars().any(|c| c.is_alphabetic()))
            .map(|(full, index)| MDTag {
                tag_ref: index.as_str().into(),
                range: MyRange::from_range(rope, full.range()),
            });

        tagged_blocks
    }

    /// Creates MDTag instances from frontmatter metadata tags.
    /// Searches for each tag string in the frontmatter section of the text to compute accurate ranges.
    fn from_frontmatter(text: &str, rope: &Rope, metadata: &MDMetadata) -> Vec<MDTag> {
        static FRONTMATTER_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^---\n(?<metadata>(\n|.)*?)\n---").unwrap());

        // Regex to find the `tags:` or `tag:` key and skip past it
        static TAGS_KEY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?m)^tags?:").unwrap());

        let frontmatter_tags = metadata.tags();
        if frontmatter_tags.is_empty() {
            return Vec::new();
        }

        let frontmatter_match = match FRONTMATTER_RE
            .captures_iter(text)
            .next()
            .and_then(|c| c.name("metadata"))
        {
            Some(m) => m,
            None => return Vec::new(),
        };

        let frontmatter_str = frontmatter_match.as_str();
        let frontmatter_start = frontmatter_match.start();

        // Find where the `tags:` or `tag:` key ends, so we only search for
        // tag values after the key itself (avoiding matching the key name).
        let tags_key_end = match TAGS_KEY_RE.find(frontmatter_str) {
            Some(m) => m.end(),
            None => return Vec::new(),
        };

        let mut tags = Vec::new();
        // Start searching after the `tags:` key
        let mut search_offset = tags_key_end;

        for tag_str in frontmatter_tags {
            // Find the tag value within the frontmatter text, starting after the key
            if let Some(pos) = frontmatter_str[search_offset..].find(tag_str.as_str()) {
                let abs_start = frontmatter_start + search_offset + pos;
                let abs_end = abs_start + tag_str.len();
                tags.push(MDTag {
                    tag_ref: tag_str.clone(),
                    range: MyRange::from_range(rope, abs_start..abs_end),
                });
                // Advance search_offset past this match
                search_offset += pos + tag_str.len();
            }
        }

        tags
    }
}

#[derive(Clone, Hash, Eq, PartialEq, Debug)]
pub struct MDLinkReferenceDefinition {
    pub link_ref_name: String,
    pub range: MyRange,
    pub url: String,
    pub title: Option<String>,
}

impl MDLinkReferenceDefinition {
    #[cfg(test)]
    fn new(text: &str) -> std::vec::IntoIter<MDLinkReferenceDefinition> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    fn parse<'a>(
        text: &'a str,
        rope: &'a Rope,
    ) -> impl Iterator<Item = MDLinkReferenceDefinition> + 'a {
        link_ref_def::parse_link_ref_defs(text)
            .into_iter()
            .map(move |def| MDLinkReferenceDefinition {
                link_ref_name: def.label,
                range: MyRange::from_range(rope, def.span),
                url: def.url,
                title: def.title,
            })
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
/**
An Algebreic type for methods for all referenceables, which are anything able to be referenced through obsidian link or tag. These include
Files, headings, indexed blocks, tags, ...

I chose to use an enum instead of a trait as (1) I dislike the ergonomics with dynamic dyspatch, (2) It is sometimes necessary to differentiate between members of this abstraction, (3) it was convienient for this abstraction to hold the path of the referenceable for use in matching link names etc...

The vault struct is focused on presenting data from the obsidian vault through a good usable interface. The vault module as whole, however, is in change in interfacting with the obsidian syntax, which is where the methods on this enum are applicable. Obsidian has a specific linking style, and the methods on this enum provide a way to work with this syntax in a way that decouples the interpretation from other modules. The most common one method is the `is_reference` which tells if a piece of text is a refence to a particular referenceable (which is implemented differently for each type of referenceable). As a whole, this provides an abstraction around interpreting obsidian syntax; when obsidian updates syntax, code here changes and not in other places; when new referenceables are added and code is needed to interpret/match its links, code here changes and not elsewhere.
*/
pub enum Referenceable<'a> {
    File(&'a PathBuf, &'a MDFile),
    Heading(&'a PathBuf, &'a MDHeading),
    IndexedBlock(&'a PathBuf, &'a MDIndexedBlock),
    Tag(&'a PathBuf, &'a MDTag),
    Footnote(&'a PathBuf, &'a MDFootnote),
    // TODO: Get rid of useless path here
    UnresovledFile(PathBuf, &'a String),
    UnresolvedHeading(PathBuf, &'a String, &'a String),
    /// full path, link path, index (without ^)
    UnresovledIndexedBlock(PathBuf, &'a String, &'a String),
    LinkRefDef(&'a PathBuf, &'a MDLinkReferenceDefinition),
}

/// Utility function
pub fn get_obsidian_ref_path(root_dir: &Path, path: &Path) -> Option<String> {
    diff_paths(path, root_dir).and_then(|diff| {
        diff.with_extension("").to_str().map(|string| {
            // Obsidian link paths always use '/'; on Windows diff_paths
            // produces '\', so a subfolder refname would never match the
            // link text (issue #274)
            string.replace(MAIN_SEPARATOR, "/")
        })
    })
}

/// Returns true when `name` ends in a real `.md` extension (case-insensitive).
///
/// Compares bytes, not a `&str` slice: the last three bytes of a name can start
/// inside a multi-byte character (`東京a`, `Reise 😀`), where slicing the `str`
/// panics. When this returns true the suffix is ASCII, so `name.len() - 3` is a
/// char boundary and callers may slice there.
pub(crate) fn has_md_extension(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md")
}

/// Strips a trailing `.md` extension from a note name, leaving any other dots alone.
///
/// `"v1.2 notes.md"` -> `"v1.2 notes"`, `"v1.2 notes"` -> `"v1.2 notes"`.
pub fn strip_md_extension(name: &str) -> &str {
    if has_md_extension(name) {
        &name[..name.len() - 3]
    } else {
        name
    }
}

/// Turns a note path (possibly without an extension) into the path of its markdown file.
///
/// Unlike `Path::with_extension("md")`, this never treats a dot inside the note name as an
/// extension: `v1.2 notes` becomes `v1.2 notes.md` (not `v1.md`), and `2026.12.15`
/// becomes `2026.12.15.md`. A path that already ends in `.md` is returned unchanged.
pub fn note_path_with_md_extension(path: &Path) -> PathBuf {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return path.to_path_buf();
    };
    if has_md_extension(file_name) {
        return path.to_path_buf();
    }
    path.with_file_name(format!("{file_name}.md"))
}

/// Converts heading text to its slug form for use in links.
/// Spaces are replaced with dashes, matching the behavior of GitHub, Obsidian,
/// and tools like markdown-toc.
pub fn heading_to_slug(heading: &str) -> String {
    heading.replace(' ', "-")
}

#[derive(Debug, PartialEq, Eq, Default)]
pub struct Refname {
    pub full_refname: String,
    pub path: Option<String>,
    pub infile_ref: Option<String>,
}

impl Refname {
    pub fn link_file_key(&self) -> Option<String> {
        let path = &self.path.clone()?;

        let last = path.split(['/', '\\']).next_back()?;

        Some(last.to_string())
    }
}

impl Deref for Refname {
    type Target = String;
    fn deref(&self) -> &Self::Target {
        &self.full_refname
    }
}

impl From<String> for Refname {
    fn from(value: String) -> Self {
        Refname {
            full_refname: value.clone(),
            ..Default::default()
        }
    }
}

impl From<&str> for Refname {
    fn from(value: &str) -> Self {
        Refname {
            full_refname: value.to_string(),
            ..Default::default()
        }
    }
}

impl Referenceable<'_> {
    /// Gets the generic reference name for a referenceable. This will not include any display text. If trying to determine if text is a reference of a particular referenceable, use the `is_reference` function
    pub fn get_refname(&self, root_dir: &Path) -> Option<Refname> {
        match self {
            Referenceable::File(path, _) => {
                get_obsidian_ref_path(root_dir, path).map(|string| Refname {
                    full_refname: string.to_owned(),
                    path: string.to_owned().into(),
                    ..Default::default()
                })
            }

            Referenceable::Heading(path, heading) => get_obsidian_ref_path(root_dir, path)
                .map(|refpath| {
                    (
                        refpath.clone(),
                        format!("{}#{}", refpath, heading.heading_text),
                    )
                })
                .map(|(path, full_refname)| Refname {
                    full_refname,
                    path: path.into(),
                    infile_ref: <std::string::String as Clone>::clone(&heading.heading_text).into(),
                }),

            Referenceable::IndexedBlock(path, index) => get_obsidian_ref_path(root_dir, path)
                .map(|refpath| (refpath.clone(), format!("{}#^{}", refpath, index.index)))
                .map(|(path, full_refname)| Refname {
                    full_refname,
                    path: path.into(),
                    infile_ref: format!("^{}", index.index).into(),
                }),

            Referenceable::Tag(_, tag) => Some(Refname {
                full_refname: format!("#{}", tag.tag_ref),
                path: Some(tag.tag_ref.clone()),
                infile_ref: None,
            }),

            Referenceable::Footnote(_, footnote) => Some(footnote.index.clone().into()),

            Referenceable::UnresolvedHeading(_, path, heading) => {
                Some(format!("{}#{}", path, heading)).map(|full_ref| Refname {
                    full_refname: full_ref,
                    path: path.to_string().into(),
                    infile_ref: heading.to_string().into(),
                })
            }

            Referenceable::UnresovledFile(_, path) => Some(Refname {
                full_refname: path.to_string(),
                path: Some(path.to_string()),
                ..Default::default()
            }),

            Referenceable::UnresovledIndexedBlock(_, path, index) => {
                Some(format!("{}#^{}", path, index)).map(|full_ref| Refname {
                    full_refname: full_ref,
                    path: path.to_string().into(),
                    infile_ref: format!("^{}", index).into(),
                })
            }
            Referenceable::LinkRefDef(_, refdef) => Some(Refname {
                full_refname: refdef.link_ref_name.clone(),
                infile_ref: None,
                path: None,
            }),
        }
    }

    pub fn matches_reference(
        &self,
        root_dir: &Path,
        reference: &Reference,
        reference_path: &Path,
    ) -> bool {
        let text = &reference.data().reference_text;
        match &self {
            Referenceable::Tag(_, _) => {
                matches!(reference, Tag(_))
                    && self.get_refname(root_dir).is_some_and(|refname| {
                        let refname_split = refname.split('/').collect_vec();
                        let text_split = text.split('/').collect_vec();

                        text_split.get(0..refname_split.len()) == Some(&refname_split)
                    })
            }
            Referenceable::Footnote(path, _footnote) => match reference {
                Footnote(..) => {
                    self.get_refname(root_dir).as_deref() == Some(text)
                        && path.as_path() == reference_path
                }
                MDFileLink(..) => false,
                Tag(_) => false,
                WikiFileLink(_) => false,
                WikiHeadingLink(_, _, _) => false,
                WikiIndexedBlockLink(_, _, _) => false,
                MDHeadingLink(_, _, _) => false,
                MDIndexedBlockLink(_, _, _) => false,
                LinkRef(_) => false,
            },
            Referenceable::File(..) | Referenceable::UnresovledFile(..) => match reference {
                WikiFileLink(ReferenceData {
                    reference_text: file_ref_text,
                    ..
                })
                | WikiHeadingLink(.., file_ref_text, _)
                | WikiIndexedBlockLink(.., file_ref_text, _)
                | MDFileLink(ReferenceData {
                    reference_text: file_ref_text,
                    ..
                })
                | MDHeadingLink(.., file_ref_text, _)
                | MDIndexedBlockLink(.., file_ref_text, _) => {
                    link_matches(root_dir, reference_path, file_ref_text, self)
                }
                Tag(_) => false,
                Footnote(_) => false,
                LinkRef(_) => false,
            },

            _ => reference.references(root_dir, reference_path, self),
        }
    }

    pub fn get_path(&self) -> &Path {
        match self {
            Referenceable::File(path, _) => path,
            Referenceable::Heading(path, _) => path,
            Referenceable::IndexedBlock(path, _) => path,
            Referenceable::Tag(path, _) => path,
            Referenceable::Footnote(path, _) => path,
            Referenceable::UnresovledIndexedBlock(path, ..) => path,
            Referenceable::UnresovledFile(path, ..) => path,
            Referenceable::UnresolvedHeading(path, ..) => path,
            Referenceable::LinkRefDef(path, ..) => path,
        }
    }

    pub fn get_range(&self) -> Option<MyRange> {
        match self {
            Referenceable::File(_, _) => None,
            Referenceable::Heading(_, heading) => Some(heading.range),
            Referenceable::IndexedBlock(_, indexed_block) => Some(indexed_block.range),
            Referenceable::Tag(_, tag) => Some(tag.range),
            Referenceable::Footnote(_, footnote) => Some(footnote.range),
            Referenceable::LinkRefDef(_, refdef) => Some(refdef.range),
            Referenceable::UnresovledFile(..)
            | Referenceable::UnresolvedHeading(..)
            | Referenceable::UnresovledIndexedBlock(..) => None,
        }
    }

    pub fn is_unresolved(&self) -> bool {
        matches!(
            self,
            Referenceable::UnresolvedHeading(..)
                | Referenceable::UnresovledFile(..)
                | Referenceable::UnresovledIndexedBlock(..)
        )
    }
}

/// Vault references bucketed so that, for any referenceable, the references
/// that can match it are found without scanning the whole vault. Each bucket
/// is a superset of the true matches (callers still run `matches_reference`)
/// and keeps vault iteration order.
type RefBucket<'a> = Vec<(&'a Path, &'a Reference)>;

#[derive(Default)]
pub struct ReferenceIndex<'a> {
    /// File/heading/block links by [`link_candidate_key`].
    links: HashMap<String, RefBucket<'a>>,
    /// Tags by their first `/` segment (tag matching is by segment prefix).
    tags: HashMap<String, RefBucket<'a>>,
    /// Footnote references by (file, index); footnotes only match in-file.
    footnotes: HashMap<&'a Path, HashMap<String, RefBucket<'a>>>,
    /// Link references by (file, lowercased name); they only match in-file.
    link_refs: HashMap<&'a Path, HashMap<String, RefBucket<'a>>>,
}

impl<'a> ReferenceIndex<'a> {
    fn candidates<'s>(
        &'s self,
        referenceable: &Referenceable,
        root_dir: &Path,
    ) -> &'s [(&'a Path, &'a Reference)] {
        let bucket = match referenceable {
            Referenceable::File(..)
            | Referenceable::UnresovledFile(..)
            | Referenceable::Heading(..)
            | Referenceable::UnresolvedHeading(..)
            | Referenceable::IndexedBlock(..)
            | Referenceable::UnresovledIndexedBlock(..) => referenceable
                .link_candidate_key(root_dir)
                .and_then(|key| self.links.get(&key)),
            Referenceable::Tag(..) => referenceable
                .get_refname(root_dir)
                .and_then(|refname| self.tags.get(first_tag_segment(&refname))),
            Referenceable::Footnote(path, footnote) => self
                .footnotes
                .get(path.as_path())
                .and_then(|by_name| by_name.get(&footnote.index)),
            Referenceable::LinkRefDef(path, def) => self
                .link_refs
                .get(path.as_path())
                .and_then(|by_name| by_name.get(&def.link_ref_name.to_lowercase())),
        };
        bucket.map(Vec::as_slice).unwrap_or_default()
    }
}

fn first_tag_segment(tag: &str) -> &str {
    tag.split('/').next().unwrap_or(tag)
}

/// Bucket key used to narrow down which referenceables a link reference can
/// possibly match. It is the lowercased last path segment that
/// [`matches_path_or_file`] compares, so two things with different keys can
/// never match each other.
///
/// Returns `None` for references that are not file/heading/block links.
pub fn link_candidate_key(reference: &Reference) -> Option<String> {
    let file_ref_text = match reference {
        WikiFileLink(data) | MDFileLink(data) => &data.reference_text,
        WikiHeadingLink(.., file, _)
        | WikiIndexedBlockLink(.., file, _)
        | MDHeadingLink(.., file, _)
        | MDIndexedBlockLink(.., file, _) => file,
        Tag(_) | Footnote(_) | LinkRef(_) => return None,
    };

    if file_ref_text.contains('/') {
        let text = file_ref_text.replace(r"%20", " ").replace(r"\ ", " ");
        let text = text
            .strip_prefix("./")
            .or_else(|| text.strip_prefix('/'))
            .unwrap_or(&text);
        text.split(MAIN_SEPARATOR)
            .next_back()
            .map(|last| last.to_lowercase())
    } else {
        Some(file_ref_text.to_lowercase())
    }
}

impl Referenceable<'_> {
    /// The [`link_candidate_key`] counterpart for referenceables; `None` means
    /// no link reference can match this referenceable.
    pub fn link_candidate_key(&self, root_dir: &Path) -> Option<String> {
        self.get_refname(root_dir)?
            .link_file_key()
            .map(|key| key.to_lowercase())
    }
}

/// Whether a link's file part (`file_ref_text`, written in `reference_path`)
/// points at `referenceable`'s file. `./` and `../` links resolve against the
/// linking note's folder (#46); unresolved referenceables are named by the
/// raw link text and compared as before.
fn link_matches(
    root_dir: &Path,
    reference_path: &Path,
    file_ref_text: &str,
    referenceable: &Referenceable,
) -> bool {
    let resolved = matches!(
        referenceable,
        Referenceable::File(..) | Referenceable::Heading(..) | Referenceable::IndexedBlock(..)
    );
    match resolved
        .then(|| relative_link_path(root_dir, reference_path, file_ref_text))
        .flatten()
    {
        Some(vault_path) => referenceable
            .get_refname(root_dir)
            .and_then(|refname| refname.path)
            .is_some_and(|path| path == vault_path),
        None => matches_path_or_file(file_ref_text, referenceable.get_refname(root_dir)),
    }
}

/// The vault-relative path (no `.md`, `/`-separated) a `./` or `../` link
/// points at from `reference_path`; `None` for other links.
fn relative_link_path(
    root_dir: &Path,
    reference_path: &Path,
    file_ref_text: &str,
) -> Option<String> {
    let text = file_ref_text.replace("%20", " ").replace(r"\ ", " ");
    if !(text.starts_with("./") || text.starts_with("../")) {
        return None;
    }
    let base = reference_path.parent()?.strip_prefix(root_dir).ok()?;
    let mut parts: Vec<String> = base
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    for segment in text.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                // Outside the vault: nothing there can match.
                parts.pop()?;
            }
            segment => parts.push(segment.to_string()),
        }
    }
    Some(parts.join(&MAIN_SEPARATOR.to_string()))
}

fn matches_path_or_file(file_ref_text: &str, refname: Option<Refname>) -> bool {
    (|| {
        let refname = refname?;
        let refname_path = refname.path.clone()?; // this function should not be used for tags, ... only for heading, files, indexed blocks

        // Link paths use '/' on every platform; accept '\' in link text
        // from Windows-authored vaults, as refnames are normalized to '/'
        // (issue #274)
        let file_ref_text = file_ref_text.replace('\\', "/");

        if file_ref_text.contains('/') {
            let file_ref_text = file_ref_text.replace(r"%20", " ");
            let file_ref_text = file_ref_text.replace(r"\ ", " ");

            let chars: Vec<char> = file_ref_text.chars().collect();
            match chars.as_slice() {
                &['.', '/', ref path @ ..] | &['/', ref path @ ..] => {
                    Some(String::from_iter(path) == refname_path)
                }
                path => Some(String::from_iter(path) == refname_path),
            }
        } else {
            let last_segment = refname.link_file_key()?;

            Some(file_ref_text.to_lowercase() == last_segment.to_lowercase())
        }
    })()
    .is_some_and(|b| b)
}

// tests
#[cfg(test)]
mod vault_tests {
    use std::{collections::HashMap, path::Path, path::PathBuf};

    use itertools::Itertools;
    use tower_lsp::lsp_types::{ClientCapabilities, Position, Range};

    use crate::config::Settings;
    use crate::vault::{HeadingLevel, ReferenceData};
    use crate::vault::{MDLinkReferenceDefinition, Refname};

    use super::Reference::*;
    use super::{
        MDFile, MDFootnote, MDHeading, MDIndexedBlock, MDTag, Reference, Referenceable, Vault,
    };

    #[test]
    fn note_path_with_md_extension_keeps_dots() {
        use super::note_path_with_md_extension as md;
        assert_eq!(
            md(Path::new("/v/v1.2 notes")),
            PathBuf::from("/v/v1.2 notes.md")
        );
        assert_eq!(
            md(Path::new("/v/2026.12.15")),
            PathBuf::from("/v/2026.12.15.md")
        );
        assert_eq!(md(Path::new("/v/a.b.c")), PathBuf::from("/v/a.b.c.md"));
        assert_eq!(
            md(Path::new("/v/sub.dir/x.y")),
            PathBuf::from("/v/sub.dir/x.y.md")
        );
        assert_eq!(md(Path::new("/v/file.md")), PathBuf::from("/v/file.md"));
        assert_eq!(md(Path::new("/v/File.MD")), PathBuf::from("/v/File.MD"));
        assert_eq!(md(Path::new("/v/plain")), PathBuf::from("/v/plain.md"));
    }

    #[test]
    fn strip_md_extension_only_strips_md() {
        use super::strip_md_extension as strip;
        assert_eq!(strip("v1.2 notes.md"), "v1.2 notes");
        assert_eq!(strip("v1.2 notes"), "v1.2 notes");
        assert_eq!(strip("a.b.c"), "a.b.c");
        assert_eq!(strip("image.png"), "image.png");
        assert_eq!(strip(".md"), "");
    }

    /// Names whose last three bytes start inside a multi-byte character used to
    /// panic with "start byte index N is not a char boundary".
    #[test]
    fn md_extension_checks_multibyte_names() {
        use super::note_path_with_md_extension as md;
        use super::strip_md_extension as strip;
        let names = [
            "東京a",           // last char ASCII after a 3-byte CJK char
            "Reise 😀",        // 4-byte emoji (UTF-16 surrogate pair)
            "😀",              // emoji alone, 4 bytes
            "Ärger öé",        // 2-byte char after a 2-byte char
            "Résumé\u{301}",   // combining acute after é
            "e\u{301}\u{301}", // stacked combining marks
            "日本",            // 3-byte boundary case
            "é",               // shorter than ".md"
        ];
        for name in names {
            assert_eq!(strip(name), name, "{name:?}");
            assert_eq!(strip(&format!("{name}.md")), name, "{name:?}.md");
            assert_eq!(strip(&format!("{name}.MD")), name, "{name:?}.MD");
            assert_eq!(
                md(Path::new(&format!("/v/{name}"))),
                PathBuf::from(format!("/v/{name}.md")),
                "{name:?}"
            );
        }
        // A multi-byte char can never look like ".md".
        assert_eq!(strip("x.mé"), "x.mé");
    }

    #[test]
    fn dotted_note_names_are_not_attachments() {
        use super::has_non_markdown_extension as attachment;
        assert!(attachment("image.png"));
        assert!(attachment("folder/scan.PDF"));
        assert!(!attachment("v1.2 notes"));
        assert!(!attachment("2026.12.15"));
        assert!(!attachment("a.b.z"));
        assert!(!attachment("file.md"));
    }

    #[test]
    fn dotted_wiki_links_parse_with_full_name() {
        let text = "[[v1.2 notes]] [[2026.12.15]] [[a.b.z]] [[v1.2 notes.md]] [[image.png]]";
        let names = Reference::new(text, "test")
            .map(|reference| reference.data().reference_text.clone())
            .collect_vec();
        assert_eq!(
            names,
            vec!["v1.2 notes", "2026.12.15", "a.b.z", "v1.2 notes"]
        );
    }

    #[test]
    fn dotted_file_refname_keeps_full_name() {
        use super::get_obsidian_ref_path;
        assert_eq!(
            get_obsidian_ref_path(Path::new("/v"), Path::new("/v/sub/v1.2 notes.md")).as_deref(),
            Some("sub/v1.2 notes")
        );
    }

    fn test_settings() -> Settings {
        Settings::new(Path::new("."), &ClientCapabilities::default()).unwrap()
    }

    #[test]
    fn wiki_link_parsing() {
        let text = "This is a [[link]] [[link 2]]\n[[link 3]]";
        let parsed = Reference::new(text, "test").collect_vec();

        let expected = vec![
            WikiFileLink(ReferenceData {
                reference_text: "link".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 10,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 18,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 2".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 19,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 29,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 3".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 10,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_heading_parsing() {
        let text = "This is a [[link#heading]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![WikiHeadingLink(
            ReferenceData {
                reference_text: "link#heading".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 10,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 26,
                    },
                }
                .into(),
                ..ReferenceData::default()
            },
            "link".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_indexedblock_parsing() {
        let text = "This is a [[link#^index1]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![WikiIndexedBlockLink(
            ReferenceData {
                reference_text: "link#^index1".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 10,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 26,
                    },
                }
                .into(),
                ..ReferenceData::default()
            },
            "link".into(),
            "index1".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_parsin_with_display_text() {
        let text = "This is a [[link|but called different]] [[link 2|222]]\n[[link 3|333]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![
            WikiFileLink(ReferenceData {
                reference_text: "link".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 10,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 39,
                    },
                }
                .into(),
                display_text: Some("but called different".into()),
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 2".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 40,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 54,
                    },
                }
                .into(),
                display_text: Some("222".into()),
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 3".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 14,
                    },
                }
                .into(),
                display_text: Some("333".into()),
            }),
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_link_parsing() {
        let text = "Test text test text [link](path/to/link)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "path/to/link".into(),
            display_text: Some("link".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 20,
                },
                end: Position {
                    line: 0,
                    character: 40,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected);

        let text = "Test text test text [link](./path/to/link)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "./path/to/link".into(),
            display_text: Some("link".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 20,
                },
                end: Position {
                    line: 0,
                    character: 42,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected);

        let text = "Test text test text [link](./path/to/link.md)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "./path/to/link".into(),
            display_text: Some("link".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 20,
                },
                end: Position {
                    line: 0,
                    character: 45,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn advanced_md_link_parsing() {
        let text = "Test text test text [link](<path to/link>)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "path to/link".into(),
            display_text: Some("link".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 20,
                },
                end: Position {
                    line: 0,
                    character: 42,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected);

        let text = "Test text test text [link](<path/to/link.md#heading>)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDHeadingLink(
            ReferenceData {
                reference_text: "path/to/link#heading".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 20,
                    },
                    end: Position {
                        line: 0,
                        character: 53,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_heading_link_parsing() {
        let text = "Test text test text [link](path/to/link#heading)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDHeadingLink(
            ReferenceData {
                reference_text: "path/to/link#heading".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 20,
                    },
                    end: Position {
                        line: 0,
                        character: 48,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected);

        let text = "Test text test text [link](path/to/link.md#heading)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDHeadingLink(
            ReferenceData {
                reference_text: "path/to/link#heading".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 20,
                    },
                    end: Position {
                        line: 0,
                        character: 51,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_block_link_parsing() {
        let text = "Test text test text [link](path/to/link#^index1)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDIndexedBlockLink(
            ReferenceData {
                reference_text: "path/to/link#^index1".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 20,
                    },
                    end: Position {
                        line: 0,
                        character: 48,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "index1".into(),
        )];

        assert_eq!(parsed, expected);

        let text = "Test text test text [link](path/to/link.md#^index1)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDIndexedBlockLink(
            ReferenceData {
                reference_text: "path/to/link#^index1".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 20,
                    },
                    end: Position {
                        line: 0,
                        character: 51,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "index1".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_link_with_trailing_parentheses_parsing() {
        // [Issue 260](https://github.com/Feel-ix-343/markdown-oxide/issues/260) covers an issue with parentheses on a new line after a mdlink being parsed as another link.

        let text = r#"
            Buggy cross [link](path/to/link#^index1):

            (this causes bug)
        "#;

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDIndexedBlockLink(
            ReferenceData {
                reference_text: "path/to/link#^index1".into(),
                display_text: Some("link".into()),
                range: Range {
                    start: Position {
                        line: 1,
                        character: 24,
                    },
                    end: Position {
                        line: 1,
                        character: 52,
                    },
                }
                .into(),
            },
            "path/to/link".into(),
            "index1".into(),
        )];

        assert_eq!(parsed, expected);
    }

    #[test]
    fn footnote_link_parsing() {
        let text = "This is a footnote[^1]

[^1]: This is not";
        let parsed = Reference::new(text, "test.md").collect_vec();
        let expected = vec![Footnote(ReferenceData {
            reference_text: "^1".into(),
            range: tower_lsp::lsp_types::Range {
                start: tower_lsp::lsp_types::Position {
                    line: 0,
                    character: 18,
                },
                end: tower_lsp::lsp_types::Position {
                    line: 0,
                    character: 22,
                },
            }
            .into(),
            ..ReferenceData::default()
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn multi_footnote_link_parsing() {
        let text = "This is a footnote[^1][^2][^3]

[^1]: This is not
[^2]: This is not
[^3]: This is not";
        let parsed = Reference::new(text, "test.md").collect_vec();
        let expected = vec![
            Footnote(ReferenceData {
                reference_text: "^1".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 18,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 22,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            Footnote(ReferenceData {
                reference_text: "^2".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 22,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 26,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            Footnote(ReferenceData {
                reference_text: "^3".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 26,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 30,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn link_parsing_with_png() {
        let text = "This is a png [[link.png]] [[link|display.png]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        // [[link.png]] is filtered out because .png is a known non-markdown extension.
        // [[link|display.png]] is a valid link to note "link" with display text "display.png".
        let expected = vec![WikiFileLink(ReferenceData {
            reference_text: "link".into(),
            range: tower_lsp::lsp_types::Range {
                start: tower_lsp::lsp_types::Position {
                    line: 0,
                    character: 27,
                },
                end: tower_lsp::lsp_types::Position {
                    line: 0,
                    character: 47,
                },
            }
            .into(),
            display_text: Some("display.png".into()),
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_with_dot_in_filename() {
        // Issue #344: dots in filenames should not break link parsing
        let text = "Link to [[Dr. Smith]] and [[file.name]] and [[v2.0 Release]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![
            WikiFileLink(ReferenceData {
                reference_text: "Dr. Smith".into(),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 8,
                    },
                    end: Position {
                        line: 0,
                        character: 21,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "file.name".into(),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 26,
                    },
                    end: Position {
                        line: 0,
                        character: 39,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "v2.0 Release".into(),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 44,
                    },
                    end: Position {
                        line: 0,
                        character: 60,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_with_dot_in_filename_and_heading() {
        let text = "Link to [[file.name#heading]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![WikiHeadingLink(
            ReferenceData {
                reference_text: "file.name#heading".into(),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 8,
                    },
                    end: Position {
                        line: 0,
                        character: 29,
                    },
                }
                .into(),
                ..ReferenceData::default()
            },
            "file.name".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn wiki_link_with_dot_in_filename_and_md_extension() {
        // [[file.name.md]] should strip .md and produce reference_text "file.name"
        let text = "Link to [[file.name.md]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![WikiFileLink(ReferenceData {
            reference_text: "file.name".into(),
            range: Range {
                start: Position {
                    line: 0,
                    character: 8,
                },
                end: Position {
                    line: 0,
                    character: 24,
                },
            }
            .into(),
            ..ReferenceData::default()
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_link_with_dot_in_filename() {
        let text = "Link to [display](file.name)";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "file.name".into(),
            display_text: Some("display".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 8,
                },
                end: Position {
                    line: 0,
                    character: 28,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_link_with_dot_in_filename_and_heading() {
        let text = "Link to [display](file.name#heading)";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDHeadingLink(
            ReferenceData {
                reference_text: "file.name#heading".into(),
                display_text: Some("display".into()),
                range: Range {
                    start: Position {
                        line: 0,
                        character: 8,
                    },
                    end: Position {
                        line: 0,
                        character: 36,
                    },
                }
                .into(),
            },
            "file.name".into(),
            "heading".into(),
        )];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn md_link_with_dot_in_filename_and_md_extension() {
        let text = "Link to [display](file.name.md)";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "file.name".into(),
            display_text: Some("display".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 8,
                },
                end: Position {
                    line: 0,
                    character: 31,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn heading_parsing() {
        let text = r"# This is a heading

Some more text on the second line

Some text under it

some mroe text

more text


## This shoudl be a heading!";

        let parsed: Vec<_> = MDHeading::new(text).collect();

        let expected = vec![
            MDHeading {
                heading_text: "This is a heading".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 19,
                    },
                }
                .into(),
                ..Default::default()
            },
            MDHeading {
                heading_text: "This shoudl be a heading!".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 11,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 11,
                        character: 28,
                    },
                }
                .into(),
                level: HeadingLevel(2),
            },
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn seven_or_more_hashes_are_not_headings() {
        // Issue #487: CommonMark caps ATX openings at six `#`.
        let text = "####### Seven hashes\n# Real heading\n######## Eight hashes\n## Also real\n";
        let parsed: Vec<_> = MDHeading::new(text).collect();
        assert_eq!(
            parsed
                .iter()
                .map(|h| (h.level.0, h.heading_text.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "Real heading"), (2, "Also real")]
        );
        assert!(
            parsed.iter().all(|h| h.level.0 <= 6),
            "ATX heading level must be 1–6: {:?}",
            parsed
        );
    }

    #[test]
    fn headings_inside_blockquotes_and_list_items() {
        // Anchoring the ATX regex to line start (#487) must not drop
        // headings inside blockquotes / callouts or list items.
        let text = "> # Quoted\n> [!note]\n> ## In callout\n> > ### Nested quote\n- # In list\n    * ## Nested list\n1. # Ordered\n- > # Quote in list\n- - # Double marker\n- Parent\n  - Child\n\n    ## Continuation\n>####### Seven in quote\n- ####### Seven in list\n-- # Not a list marker\ntext # Midline\n";
        let parsed: Vec<_> = MDHeading::new(text)
            .map(|h| (h.level.0, h.heading_text))
            .collect();
        assert_eq!(
            parsed,
            vec![
                (1, "Quoted".to_string()),
                (2, "In callout".to_string()),
                (3, "Nested quote".to_string()),
                (1, "In list".to_string()),
                (2, "Nested list".to_string()),
                (1, "Ordered".to_string()),
                (1, "Quote in list".to_string()),
                (1, "Double marker".to_string()),
                (2, "Continuation".to_string()),
            ]
        );

        // The range starts at the `#` run so heading rename keeps the prefix.
        let quoted = MDHeading::new("> ## Quoted\n").next().unwrap();
        assert_eq!(
            quoted.range.start,
            Position {
                line: 0,
                character: 2
            }
        );
    }

    #[test]
    fn heading_parsing_skips_frontmatter_comments() {
        let text = r"---
title: Some frontmatter
# A comment
---

# The title

A paragraph.

## A Subheading

Another paragraph.";

        let parsed: Vec<_> = MDHeading::new(text).collect();

        let expected = vec![
            MDHeading {
                heading_text: "The title".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 5,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 5,
                        character: 11,
                    },
                }
                .into(),
                ..Default::default()
            },
            MDHeading {
                heading_text: "A Subheading".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 9,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 9,
                        character: 15,
                    },
                }
                .into(),
                level: HeadingLevel(2),
            },
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn indexed_block_parsing() {
        let text = r"# This is a heading

        Some more text on the second line fjasdkl fdkaslfjdaskl jfklas fjkldasj fkldsajfkld
        fasd fjkldasfjkldasfj kldasfj dklas
        afd asjklfdjasklfj dklasfjkdlasjfkldjasklfasd
        af djaskl
        f jdaskfjdklasfj kldsafjkldsa
        f jasdkfj dsaklfdsal ^12345

        Some text under it
        some mroe text
        more text";

        let parsed = MDIndexedBlock::new(text).collect_vec();

        assert_eq!(parsed[0].index, "12345")
    }

    #[test]
    fn test_linkable_reference() {
        let path = Path::new("/home/vault/test.md");
        let path_buf = path.to_path_buf();
        let md_file = MDFile::default();
        let linkable: Referenceable = Referenceable::File(&path_buf, &md_file);

        let root_dir = Path::new("/home/vault");
        let refname = linkable.get_refname(root_dir);

        assert_eq!(
            refname,
            Some(Refname {
                full_refname: "test".into(),
                path: "test".to_string().into(),
                ..Default::default()
            })
        )
    }

    #[test]
    fn test_linkable_reference_heading() {
        let path = Path::new("/home/vault/test.md");
        let path_buf = path.to_path_buf();
        let md_heading = MDHeading {
            heading_text: "Test Heading".into(),
            range: tower_lsp::lsp_types::Range::default().into(),
            ..Default::default()
        };
        let linkable: Referenceable = Referenceable::Heading(&path_buf, &md_heading);

        let root_dir = Path::new("/home/vault");
        let refname = linkable.get_refname(root_dir);

        assert_eq!(
            refname,
            Some(Refname {
                full_refname: "test#Test Heading".to_string(),
                path: Some("test".to_string()),
                infile_ref: Some("Test Heading".to_string())
            })
        )
    }

    #[test]
    fn test_linkable_reference_indexed_block() {
        let path = Path::new("/home/vault/test.md");
        let path_buf = path.to_path_buf();
        let md_indexed_block = MDIndexedBlock {
            index: "12345".into(),
            range: tower_lsp::lsp_types::Range::default().into(),
        };
        let linkable: Referenceable = Referenceable::IndexedBlock(&path_buf, &md_indexed_block);

        let root_dir = Path::new("/home/vault");
        let refname = linkable.get_refname(root_dir);

        assert_eq!(
            refname,
            Some(Refname {
                full_refname: "test#^12345".into(),
                path: Some("test".into()),
                infile_ref: "^12345".to_string().into()
            })
        )
    }

    #[test]
    fn parsing_special_text() {
        let text = "’’’󰌶 is a [[link]] [[link 2]]\n[[link 3]]";
        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![
            WikiFileLink(ReferenceData {
                reference_text: "link".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 10,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 18,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 2".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 19,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 0,
                        character: 29,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
            WikiFileLink(ReferenceData {
                reference_text: "link 3".into(),
                range: tower_lsp::lsp_types::Range {
                    start: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 0,
                    },
                    end: tower_lsp::lsp_types::Position {
                        line: 1,
                        character: 10,
                    },
                }
                .into(),
                ..ReferenceData::default()
            }),
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_comprehensive_tag_parsing() {
        let text = r##"# This is a heading

This is a #tag and another #tag/subtag

Chinese: #中文标签 #中文/子标签
Japanese: #テストtag #タグ/子タグ
Korean: #한국어 #한글/서브태그

Edge cases:
- Not a tag: word#notag [[link#not a tag]]
- Number start: #7invalid
- Special chars: #-/_/tag
- In quotes: "Text #引用中的标签 text"
- Complex: #MapOfContext/apworld

#正常标签
    "##;
        let expected: Vec<MDTag> = vec![
            MDTag {
                tag_ref: "tag".into(),
                range: Range {
                    start: Position {
                        line: 2,
                        character: 10,
                    },
                    end: Position {
                        line: 2,
                        character: 14,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "tag/subtag".into(),
                range: Range {
                    start: Position {
                        line: 2,
                        character: 27,
                    },
                    end: Position {
                        line: 2,
                        character: 38,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "中文标签".into(),
                range: Range {
                    start: Position {
                        line: 4,
                        character: 9,
                    },
                    end: Position {
                        line: 4,
                        character: 14,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "中文/子标签".into(),
                range: Range {
                    start: Position {
                        line: 4,
                        character: 15,
                    },
                    end: Position {
                        line: 4,
                        character: 22,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "テストtag".into(),
                range: Range {
                    start: Position {
                        line: 5,
                        character: 10,
                    },
                    end: Position {
                        line: 5,
                        character: 17,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "タグ/子タグ".into(),
                range: Range {
                    start: Position {
                        line: 5,
                        character: 18,
                    },
                    end: Position {
                        line: 5,
                        character: 25,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "한국어".into(),
                range: Range {
                    start: Position {
                        line: 6,
                        character: 8,
                    },
                    end: Position {
                        line: 6,
                        character: 12,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "한글/서브태그".into(),
                range: Range {
                    start: Position {
                        line: 6,
                        character: 13,
                    },
                    end: Position {
                        line: 6,
                        character: 21,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "-/_/tag".into(),
                range: Range {
                    start: Position {
                        line: 11,
                        character: 17,
                    },
                    end: Position {
                        line: 11,
                        character: 25,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "引用中的标签".into(),
                range: Range {
                    start: Position {
                        line: 12,
                        character: 19,
                    },
                    end: Position {
                        line: 12,
                        character: 26,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "MapOfContext/apworld".into(),
                range: Range {
                    start: Position {
                        line: 13,
                        character: 11,
                    },
                    end: Position {
                        line: 13,
                        character: 32,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "正常标签".into(),
                range: Range {
                    start: Position {
                        line: 15,
                        character: 0,
                    },
                    end: Position {
                        line: 15,
                        character: 5,
                    },
                }
                .into(),
            },
        ];

        let parsed = MDTag::new(text).collect_vec();
        assert_eq!(parsed, expected);
    }

    #[test]
    fn test_all_quote_types_in_tags() {
        // Test tags with all types of quotes (Chinese and English, single and double)
        let text = r##"
Chinese double quotes: #测试"引号"标签
English double quotes: #test"quotes"tag
English single quotes: #test'quotes'tag  
Curly single quotes: #test'quotes'tag
Mixed quotes: #混合"quotes'测试'标签"
Plain tag: #plaintext
    "##;
        let expected: Vec<MDTag> = vec![
            MDTag {
                tag_ref: "测试\"引号\"标签".into(),
                range: Range {
                    start: Position {
                        line: 1,
                        character: 23,
                    },
                    end: Position {
                        line: 1,
                        character: 32,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "test\"quotes\"tag".into(),
                range: Range {
                    start: Position {
                        line: 2,
                        character: 23,
                    },
                    end: Position {
                        line: 2,
                        character: 39,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "test'quotes'tag".into(),
                range: Range {
                    start: Position {
                        line: 3,
                        character: 23,
                    },
                    end: Position {
                        line: 3,
                        character: 39,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "test'quotes'tag".into(),
                range: Range {
                    start: Position {
                        line: 4,
                        character: 21,
                    },
                    end: Position {
                        line: 4,
                        character: 37,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "混合\"quotes'测试'标签\"".into(),
                range: Range {
                    start: Position {
                        line: 5,
                        character: 14,
                    },
                    end: Position {
                        line: 5,
                        character: 31,
                    },
                }
                .into(),
            },
            MDTag {
                tag_ref: "plaintext".into(),
                range: Range {
                    start: Position {
                        line: 6,
                        character: 11,
                    },
                    end: Position {
                        line: 6,
                        character: 21,
                    },
                }
                .into(),
            },
        ];
        let parsed = MDTag::new(text).collect_vec();

        assert_eq!(parsed, expected);
    }

    #[test]
    fn test_obsidian_footnote() {
        let text = "[^1]: This is a footnote";
        let parsed = MDFootnote::new(text).collect_vec();
        let expected = vec![MDFootnote {
            index: "^1".into(),
            footnote_text: "This is a footnote".into(),
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 24,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected);

        let text = r"# This is a heading

Referenced[^1]

[^1]: Footnote here

Continued

[^2]: Another footnote
[^a]:Third footnot3
";
        let parsed = MDFootnote::new(text).collect_vec();
        let expected = vec![
            MDFootnote {
                index: "^1".into(),
                footnote_text: "Footnote here".into(),
                range: Range {
                    start: Position {
                        line: 4,
                        character: 0,
                    },
                    end: Position {
                        line: 4,
                        character: 19,
                    },
                }
                .into(),
            },
            MDFootnote {
                index: "^2".into(),
                footnote_text: "Another footnote".into(),
                range: Range {
                    start: Position {
                        line: 8,
                        character: 0,
                    },
                    end: Position {
                        line: 8,
                        character: 22,
                    },
                }
                .into(),
            },
            MDFootnote {
                index: "^a".into(),
                footnote_text: "Third footnot3".into(),
                range: Range {
                    start: Position {
                        line: 9,
                        character: 0,
                    },
                    end: Position {
                        line: 9,
                        character: 19,
                    },
                }
                .into(),
            },
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn parse_link_ref_def() {
        let text = "[ab]: ohreally";

        let parsed = MDLinkReferenceDefinition::new(text).collect_vec();

        let expected = vec![MDLinkReferenceDefinition {
            link_ref_name: "ab".into(),
            url: "ohreally".into(),
            title: None,
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 14,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected);
    }

    #[test]
    fn wrapped_link_ref_defs_resolve() {
        let text = "See [Foo  Bar] and [ref], not [other].\n\n[ref]:\n  https://example.com/long\n  \"Title\"\n\n[foo\n bar]: /x\n";
        let path = PathBuf::from("/vault/note.md");
        let file = MDFile::new(&test_settings(), text, path.clone());

        let defs = &file.link_reference_definitions;
        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].link_ref_name, "ref");
        assert_eq!(defs[0].url, "https://example.com/long");
        assert_eq!(defs[0].title.as_deref(), Some("Title"));
        assert_eq!(
            *defs[0].range,
            Range {
                start: Position {
                    line: 2,
                    character: 0
                },
                end: Position {
                    line: 4,
                    character: 9
                },
            }
        );
        assert_eq!(defs[1].link_ref_name, "foo bar");
        assert_eq!(
            defs[1].range.start,
            Position {
                line: 6,
                character: 0
            }
        );

        let link_refs = file
            .references
            .iter()
            .filter(|r| matches!(r, LinkRef(..)))
            .collect_vec();
        // `[other]` has no definition, and the definitions' own labels are not references.
        assert_eq!(
            link_refs
                .iter()
                .map(|r| r.data().reference_text.as_str())
                .collect_vec(),
            vec!["Foo Bar", "ref"]
        );

        let root = Path::new("/vault");
        let ref_def = Referenceable::LinkRefDef(&path, &defs[0]);
        let foo_bar_def = Referenceable::LinkRefDef(&path, &defs[1]);
        assert!(link_refs[0].references(root, &path, &foo_bar_def));
        assert!(!link_refs[0].references(root, &path, &ref_def));
        assert!(link_refs[1].references(root, &path, &ref_def));
        // Definitions only resolve within their own file.
        assert!(!link_refs[1].references(root, Path::new("/vault/other.md"), &ref_def));
    }

    #[test]
    fn link_ref_def_in_code_fence_ignored() {
        let text = "See [ref].\n\n```\n[ref]:\n  https://example.com\n```\n";
        let file = MDFile::new(&test_settings(), text, PathBuf::from("/vault/note.md"));
        assert!(file.link_reference_definitions.is_empty());
        assert!(!file.references.iter().any(|r| matches!(r, LinkRef(..))));
    }

    #[test]
    fn parse_link_ref() {
        let text = "This is a [link]j\n\n[link]: linktext";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::LinkRef(ReferenceData {
            reference_text: "link".into(),
            range: Range {
                start: Position {
                    line: 0,
                    character: 10,
                },
                end: Position {
                    line: 0,
                    character: 16,
                },
            }
            .into(),
            ..ReferenceData::default()
        })];

        assert_eq!(parsed, expected);
    }
    #[test]
    fn parse_url_encoded_link() {
        let text = " [f](file%20with%20spaces)";

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: "file with spaces".into(),
            display_text: Some("f".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 1,
                },
                end: Position {
                    line: 0,
                    character: 26,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected);
    }
    #[test]
    fn test_frontmatter_tags_block_list() {
        let text = r"---
tags:
  - foo
  - bar
---

Some content here";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let tags = MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);

        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].tag_ref, "foo");
        assert_eq!(tags[1].tag_ref, "bar");
        // Verify ranges point to the correct lines in frontmatter
        assert_eq!(tags[0].range.start.line, 2);
        assert_eq!(tags[1].range.start.line, 3);
    }

    #[test]
    fn test_frontmatter_tags_inline_list() {
        let text = "---\ntags: [foo, bar]\n---\n\nSome content";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let tags = MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);

        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].tag_ref, "foo");
        assert_eq!(tags[1].tag_ref, "bar");
    }

    #[test]
    fn test_frontmatter_tags_single_string() {
        let text = "---\ntags: mytag\n---\n\nSome content";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let tags = MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);

        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].tag_ref, "mytag");
    }

    #[test]
    fn test_frontmatter_tags_not_duplicated_with_body_tags() {
        // Frontmatter tags and body #tags should both be captured independently
        let text = "---\ntags: [foo]\n---\n\nSome #bar content";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let frontmatter_tags =
            MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);
        let body_tags: Vec<MDTag> = MDTag::new(text).collect();

        assert_eq!(frontmatter_tags.len(), 1);
        assert_eq!(frontmatter_tags[0].tag_ref, "foo");

        // Body should have #bar (and possibly #tags from frontmatter line matched by regex)
        assert!(body_tags.iter().any(|t| t.tag_ref == "bar"));
    }

    #[test]
    fn test_frontmatter_tag_named_tag() {
        // Regression test: a tag literally named "tag" should not match the YAML key "tags:"
        let text = "---\ntags:\n  - tag\n  - foo\n---\n\nSome content";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let tags = MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);

        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].tag_ref, "tag");
        assert_eq!(tags[1].tag_ref, "foo");
        // "tag" should be on line 2 (the `- tag` line), NOT line 1 (the `tags:` key line)
        assert_eq!(tags[0].range.start.line, 2);
        assert_eq!(tags[1].range.start.line, 3);
    }

    #[test]
    fn test_frontmatter_no_tags() {
        let text = "---\naliases: [a1]\n---\n\nSome content";

        let metadata = crate::vault::metadata::MDMetadata::new(text).unwrap();
        let tags = MDTag::from_frontmatter(text, &ropey::Rope::from_str(text), &metadata);

        assert!(tags.is_empty());
    }

    #[test]
    fn indented_fenced_codeblock_in_list_is_not_a_wikilink() {
        // https://github.com/Feel-ix-343/markdown-oxide/issues/471
        // `references_in_codeblocks` defaults to false. An indented fence that is
        // part of a list item must still suppress wiki-link references inside it.
        let text = "# Title\n\n1. List item\n\n   ```toml\n   [[not_actually_a_wikilink_but_gives_unresolved_reference]]\n   ```\n\n2. Another list item\n";

        let parsed = MDFile::new(&test_settings(), text, PathBuf::from("list.md"));

        assert!(
            !parsed.references.iter().any(|reference| {
                matches!(
                    reference,
                    WikiFileLink(data)
                        if data.reference_text == "not_actually_a_wikilink_but_gives_unresolved_reference"
                )
            }),
            "indented list-item fence should hide wiki-link: {:?}",
            parsed.references
        );
    }

    #[test]
    fn unindented_fenced_codeblock_is_not_a_wikilink() {
        let text = "# Title\n\n1. List item\n\n```toml\n[[still_not_actually_a_wikilink_and_not_an_unresolved_reference]]\n```\n\n2. Another list item\n";

        let parsed = MDFile::new(&test_settings(), text, PathBuf::from("list.md"));

        assert!(!parsed.references.iter().any(|reference| {
            matches!(
                reference,
                WikiFileLink(data)
                    if data.reference_text == "still_not_actually_a_wikilink_and_not_an_unresolved_reference"
            )
        }));
    }

    /// Reference texts (links and tags) and tag names that `MDFile` indexes for `text`.
    fn indexed_refs_and_tags(text: &str) -> (Vec<String>, Vec<String>) {
        let parsed = MDFile::new(&test_settings(), text, PathBuf::from("fences.md"));
        let refs = parsed
            .references
            .iter()
            .map(|reference| reference.data().reference_text.clone())
            .collect();
        let tags = parsed.tags.iter().map(|tag| tag.tag_ref.clone()).collect();
        (refs, tags)
    }

    /// Asserts nothing inside the fences of `text` is indexed (every in-fence reference is
    /// spelled with `hidden`) and that each of `visible` is still indexed.
    #[track_caller]
    fn assert_fence_hides(text: &str, visible: &[&str]) {
        let (refs, tags) = indexed_refs_and_tags(text);
        assert!(
            !refs.iter().chain(tags.iter()).any(|r| r.contains("hidden")),
            "in-fence content was indexed: refs={refs:?} tags={tags:?}\n{text}"
        );
        for expected in visible {
            assert!(
                refs.iter().any(|r| r == expected),
                "expected {expected:?} to be indexed: refs={refs:?}\n{text}"
            );
        }
    }

    // https://github.com/Feel-ix-343/markdown-oxide/issues/471: the reported shape.
    #[test]
    fn list_item_fence_hides_links_and_tags() {
        assert_fence_hides(
            "- item [[before]]\n  ```python\n  x = \"[[hidden]]\"  # not a #hiddentag\n  [md](hidden.md)\n  ```\n- next [[after]] #realtag\n",
            &["before", "after", "#realtag"],
        );
    }

    #[test]
    fn ordered_list_item_fence_hides_links() {
        assert_fence_hides(
            "1. one\n   ```\n   [[hidden]] #hidden\n   ```\n2. two [[after]]\n10) ten\n    ```\n    [[hidden2]]\n    ```\n",
            &["after"],
        );
    }

    #[test]
    fn nested_list_item_fence_hides_links() {
        assert_fence_hides(
            "- outer\n  - inner [[before]]\n    ```js\n    // [[hidden]] #hidden\n    ```\n  - sibling [[after]]\n",
            &["before", "after"],
        );
    }

    #[test]
    fn fence_on_list_marker_line_hides_links() {
        assert_fence_hides("- ```\n  [[hidden]]\n  ```\n- [[after]]\n", &["after"]);
    }

    #[test]
    fn tilde_fences_hide_links() {
        assert_fence_hides(
            "~~~\n[[hidden]]\n~~~\n\n- item\n  ~~~~ sh\n  echo #hidden [[hidden2]]\n  ~~~~\n[[after]]\n",
            &["after"],
        );
    }

    #[test]
    fn long_backtick_fence_is_not_closed_by_shorter_fence() {
        assert_fence_hides(
            "- item\n  ````md\n  ```\n  [[hidden]]\n  ```\n  [[hidden2]] #hidden\n  ````\n[[after]]\n",
            &["after"],
        );
    }

    #[test]
    fn tilde_fence_is_not_closed_by_backticks() {
        assert_fence_hides("~~~\n```\n[[hidden]]\n~~~\n[[after]]\n", &["after"]);
    }

    #[test]
    fn fence_closed_at_different_indent() {
        // Opened inside a list item, closed flush left (and the reverse).
        assert_fence_hides(
            "- item\n  ```\n  [[hidden]]\n```\n[[after]]\n\n```\n[[hidden2]]\n    ```\n[[after2]]\n",
            &["after", "after2"],
        );
    }

    #[test]
    fn closer_must_be_bare_fence() {
        // "```python" inside a block is content, not a closer.
        assert_fence_hides("```\n```python\n[[hidden]]\n```\n[[after]]\n", &["after"]);
    }

    #[test]
    fn unclosed_top_level_fence_runs_to_end_of_file() {
        assert_fence_hides(
            "[[before]]\n```\n[[hidden]]\n\n#hidden [[hidden2]]\n",
            &["before"],
        );
    }

    #[test]
    fn unclosed_list_item_fence_ends_with_the_list_item() {
        assert_fence_hides(
            "- item\n  ```\n  [[hidden]]\n\n  #hidden\nOutside the list [[after]] #realtag\n",
            &["after", "#realtag"],
        );
    }

    #[test]
    fn blockquote_fence_hides_links() {
        assert_fence_hides(
            "> quote [[before]]\n> ```\n> [[hidden]] #hidden\n> ```\n> after fence [[after]]\n\n> - quoted list\n>   ~~~\n>   [[hidden2]]\n>   ~~~\n",
            &["before", "after"],
        );
    }

    #[test]
    fn unclosed_blockquote_fence_ends_with_the_blockquote() {
        assert_fence_hides("> ```\n> [[hidden]]\n\n[[after]]\n", &["after"]);
    }

    #[test]
    fn inline_triple_backticks_are_not_a_fence() {
        // "```code```" is inline code; it must not swallow the rest of the file.
        assert_fence_hides(
            "```inline [[hidden]]``` [[after]]\n[[after2]]\n",
            &["after", "after2"],
        );
    }

    #[test]
    fn links_adjacent_to_fences_are_indexed() {
        assert_fence_hides(
            "[[above]]\n```\n[[hidden]]\n```\n[[below]] #below\n- item [[item]]\n  ```\n  [[hidden2]]\n  ```\n  [[continuation]]\n",
            &["above", "below", "#below", "item", "continuation"],
        );
    }

    #[test]
    fn crlf_fences_hide_links() {
        assert_fence_hides(
            "- item\r\n  ```\r\n  [[hidden]]\r\n  ```\r\n[[after]]\r\n",
            &["after"],
        );
    }

    fn has_wiki_link(file: &MDFile, target: &str) -> bool {
        file.references.iter().any(
            |reference| matches!(reference, WikiFileLink(data) if data.reference_text == target),
        )
    }

    #[test]
    fn mdfile_indexes_all_lines_by_default() {
        let text = format!(
            "{}[[line 10k]]\n{}# Deep Heading\n[[line 50k]] ^deep\n",
            "plain line\n".repeat(9_999),
            "plain line\n".repeat(40_000)
        );

        let parsed = MDFile::new(&test_settings(), &text, PathBuf::from("long.md"));

        assert!(has_wiki_link(&parsed, "line 10k"));
        assert!(has_wiki_link(&parsed, "line 50k"));
        let heading = parsed
            .headings
            .iter()
            .find(|h| h.heading_text == "Deep Heading")
            .expect("heading past 10k lines is indexed");
        assert_eq!(heading.range.start.line, 50_000);
        let block = parsed
            .indexed_blocks
            .iter()
            .find(|b| b.index == "deep")
            .expect("block past 10k lines is indexed");
        assert_eq!(block.range.start.line, 50_001);
    }

    #[test]
    fn mdfile_respects_max_indexed_lines_setting() {
        let text = format!(
            "{}[[inside cap]]\n[[outside cap]]\n",
            "plain line\n".repeat(99)
        );
        let settings = Settings {
            max_indexed_lines: 100,
            ..test_settings()
        };

        let parsed = MDFile::new(&settings, &text, PathBuf::from("long.md"));

        assert!(has_wiki_link(&parsed, "inside cap"));
        assert!(!has_wiki_link(&parsed, "outside cap"));
    }

    #[test]
    fn max_indexed_lines_keeps_code_fences_cut_by_the_cap() {
        // The fence opens before the cap and closes after it: the link
        // inside it is still code, the one before it is not.
        let text = "[[before]]\n```\n[[in fence]] #fenced\n```\n[[after]]\n";
        let settings = Settings {
            max_indexed_lines: 3,
            ..test_settings()
        };

        let parsed = MDFile::new(&settings, text, PathBuf::from("cut.md"));

        assert!(has_wiki_link(&parsed, "before"));
        assert!(!has_wiki_link(&parsed, "in fence"));
        assert!(!has_wiki_link(&parsed, "after"));
        assert!(parsed.tags.is_empty(), "{:?}", parsed.tags);
        assert_eq!(parsed.indexed_line_limit, Some(3));
    }

    #[test]
    fn max_indexed_lines_keeps_frontmatter_cut_by_the_cap() {
        // A YAML comment inside frontmatter that the cap cuts off is not a
        // heading, and the frontmatter's tags and aliases are still read.
        let text = "---\n# yaml comment\ntags: [cut]\n---\n# Real heading\n";
        let settings = Settings {
            max_indexed_lines: 2,
            ..test_settings()
        };

        let parsed = MDFile::new(&settings, text, PathBuf::from("fm.md"));

        assert!(parsed.headings.is_empty(), "{:?}", parsed.headings);
        assert_eq!(
            parsed.tags.iter().map(|t| t.tag_ref.as_str()).collect_vec(),
            vec!["cut"]
        );
    }

    #[test]
    fn select_blocks_stops_at_max_indexed_lines() {
        let path = PathBuf::from("blocks.md");
        let text = "first paragraph\nsecond paragraph\nthird paragraph\n";
        let settings = Settings {
            max_indexed_lines: 2,
            ..test_settings()
        };
        let mut vault = Vault {
            md_files: HashMap::new().into(),
            ropes: HashMap::new().into(),
            root_dir: PathBuf::from("."),
        };

        Vault::update_vault(&settings, &mut vault, (&path, text));

        let blocks = vault
            .select_blocks()
            .into_iter()
            .map(|b| b.text)
            .collect_vec();
        assert_eq!(blocks, vec!["first paragraph", "second paragraph"]);
    }

    #[test]
    fn update_vault_keeps_full_text_in_rope() {
        let path = PathBuf::from("long.md");
        let text = format!(
            "{}[[inside cap]]\n[[outside cap]]\n",
            "plain line\n".repeat(99)
        );
        let settings = Settings {
            max_indexed_lines: 100,
            ..test_settings()
        };
        let mut vault = Vault {
            md_files: HashMap::new().into(),
            ropes: HashMap::new().into(),
            root_dir: PathBuf::from("."),
        };

        Vault::update_vault(&settings, &mut vault, (&path, &text));

        assert_eq!(vault.ropes.get(&path).unwrap().to_string(), text);
        assert!(!has_wiki_link(
            vault.md_files.get(&path).unwrap(),
            "outside cap"
        ));
    }

    #[test]
    fn codeblock_filtering_handles_overlapping_blocks() {
        // An inline code span inside a fenced block plus references inside
        // and outside both; only the outside ones should survive.
        let text = "[[before]]\n```\n[[fenced]] `inline` #fencedtag\n```\nx `[[inline]]` y [[after]] #realtag\n";

        let parsed = MDFile::new(&test_settings(), text, PathBuf::from("cb.md"));

        assert!(has_wiki_link(&parsed, "before"));
        assert!(has_wiki_link(&parsed, "after"));
        assert!(!has_wiki_link(&parsed, "fenced"));
        assert!(!has_wiki_link(&parsed, "inline"));
        let tags = parsed.tags.iter().map(|t| t.tag_ref.as_str()).collect_vec();
        assert_eq!(tags, vec!["realtag"]);
    }

    #[test]
    fn parse_weird_url_encoded_file_link() {
        let text = "[f](%D1%84%D0%B0%D0%B9%D0%BB%20with%20%C3%A9mojis%20%F0%9F%9A%80%20%26%20symbols%20%21%23%40%24%25%26%2A%28%29%2B%3D%7B%7D%7C%5C%22%5C%5C%3A%3B%3F)".into();

        let parsed = Reference::new(text, "test.md").collect_vec();

        let expected = vec![Reference::MDFileLink(ReferenceData {
            reference_text: r##"файл with émojis 🚀 & symbols !#@$%&*()+={}|\"\\:;?"##.into(),
            display_text: Some("f".into()),
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 147,
                },
            }
            .into(),
        })];

        assert_eq!(parsed, expected);
    }

    #[test]
    fn relative_dot_link_resolves_to_sibling_in_subfolder() {
        // issue #274: a file in a subfolder linking ./sibling must resolve
        // against its own directory, not the vault root
        let root_dir = Path::new("/vault");
        let target_path = PathBuf::from("/vault/sub/sibling.md");
        let target_file = MDFile::default();
        let target = Referenceable::File(&target_path, &target_file);
        let referencing = Path::new("/vault/sub/inner.md");

        let reference = Reference::new("[link](./sibling)", "inner.md")
            .next()
            .unwrap();
        assert!(target.matches_reference(root_dir, &reference, referencing));
        assert!(reference.references(root_dir, referencing, &target));

        // vault-root-relative links keep working from anywhere
        let root_relative = Reference::new("[[sub/sibling]]", "inner.md")
            .next()
            .unwrap();
        assert!(target.matches_reference(root_dir, &root_relative, referencing));
    }

    #[test]
    fn relative_parent_link_resolves_to_vault_root() {
        // issue #274: ../ from a subfolder file reaches a root file
        let root_dir = Path::new("/vault");
        let target_path = PathBuf::from("/vault/root_note.md");
        let target_file = MDFile::default();
        let target = Referenceable::File(&target_path, &target_file);

        let reference = Reference::new("[[../root_note]]", "inner.md")
            .next()
            .unwrap();
        assert!(target.matches_reference(root_dir, &reference, Path::new("/vault/sub/inner.md")));
    }

    #[test]
    fn relative_link_escaping_vault_stays_unresolved() {
        // ../ from a root-level file escapes the vault and must not resolve
        let root_dir = Path::new("/vault");
        let target_path = PathBuf::from("/vault/outside.md");
        let target_file = MDFile::default();
        let target = Referenceable::File(&target_path, &target_file);

        let reference = Reference::new("[link](../outside)", "inner.md")
            .next()
            .unwrap();
        assert!(!target.matches_reference(root_dir, &reference, Path::new("/vault/inner.md")));
    }

    #[test]
    fn backslash_link_text_matches_subfolder_file() {
        // issue #274 on Windows: link text with '\' separators must match a
        // file in a subfolder, whose refname is normalized to '/'
        let root_dir = Path::new("/vault");
        let target_path = PathBuf::from("/vault/sub/note.md");
        let target_file = MDFile::default();
        let target = Referenceable::File(&target_path, &target_file);

        let reference = Reference::new("[[sub\\note]]", "test.md").next().unwrap();
        assert!(target.matches_reference(root_dir, &reference, Path::new("/vault/test.md")));
    }

    #[test]
    fn relative_heading_link_resolves_to_sibling_heading() {
        // issue #274: a relative heading link resolves like a file link
        let root_dir = Path::new("/vault");
        let target_path = PathBuf::from("/vault/sub/sibling.md");
        let md_heading = MDHeading {
            heading_text: "My Heading".into(),
            range: tower_lsp::lsp_types::Range::default().into(),
            ..Default::default()
        };
        let target = Referenceable::Heading(&target_path, &md_heading);

        let reference = Reference::new("[[./sibling#My Heading]]", "inner.md")
            .next()
            .unwrap();
        assert!(target.matches_reference(root_dir, &reference, Path::new("/vault/sub/inner.md")));
    }

    #[test]
    fn vault_relative_links_in_subfolder_are_not_unresolved() {
        // issue #274 at the vault level: ./ and ../ links from a subfolder
        // file must not produce "Unresolved Reference" diagnostics, while a
        // genuinely missing target still does
        let root =
            std::env::temp_dir().join(format!("markdown-oxide-274-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("root_note.md"), "# Root Note\n").unwrap();
        std::fs::write(root.join("sub").join("sibling.md"), "# Sibling\n").unwrap();
        std::fs::write(
            root.join("sub").join("inner.md"),
            "[a](./sibling) [[../root_note]] [c](./missing)",
        )
        .unwrap();

        let settings = Settings::new(&root, &ClientCapabilities::default()).unwrap();
        let vault = Vault::construct_vault(&settings, &root).unwrap();
        let nodes = vault.select_referenceable_nodes(None);
        let unresolved_texts: Vec<&str> = nodes
            .iter()
            .filter_map(|node| match node {
                Referenceable::UnresovledFile(_, text) => Some(text.as_str()),
                _ => None,
            })
            .collect();

        assert!(
            !unresolved_texts.contains(&"./sibling"),
            "unexpected unresolved: {unresolved_texts:?}"
        );
        assert!(
            !unresolved_texts.contains(&"../root_note"),
            "unexpected unresolved: {unresolved_texts:?}"
        );
        assert!(
            unresolved_texts.contains(&"./missing"),
            "missing link should stay unresolved: {unresolved_texts:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
