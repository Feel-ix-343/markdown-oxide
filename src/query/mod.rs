//! Semantic layer: Obsidian link resolution and backlinks on top of the index.
//! Owner: index worker. Rules: REWRITE.md "Query". Every function is index-driven: no
//! function may scan all references of the vault per call (except `all_targets`, which
//! iterates files once and is cached by generation).

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use tower_lsp::lsp_types::{Position, Range};

use crate::index::{link_key, normalize_path_link, slug};
use crate::index::{FileId, RefLoc, Vault};
use crate::model::{RefKind, Reference};
use crate::text::range_contains;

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
    UnresolvedFile {
        text: String,
    },
    UnresolvedHeading {
        file: String,
        heading: String,
    },
    /// `index` without `^`.
    UnresolvedBlock {
        file: String,
        index: String,
    },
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

// ---------------------------------------------------------------------------------------------
// Matching primitives (`main`'s `matches_path_or_file` and infile comparison)
// ---------------------------------------------------------------------------------------------

fn last_segment(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Unicode-lowercase equality without allocating.
pub fn eq_lower(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// `main`'s `matches_path_or_file(file_ref_text, refname)` where `refname_path` is the target's
/// refname path (a file's relative path, or an unresolved target's file text).
pub fn matches_path_or_file(file_ref: &str, refname_path: &str) -> bool {
    if file_ref.contains('/') {
        let norm = normalize_path_link(file_ref);
        let p = norm
            .strip_prefix("./")
            .or_else(|| norm.strip_prefix('/'))
            .unwrap_or(&norm);
        p == refname_path
    } else {
        eq_lower(file_ref, last_segment(refname_path))
    }
}

/// True for a link file part that starts with `./` or `../` (after `%20` / `\ ` normalization).
pub fn is_relative_link(file_part: &str) -> bool {
    let norm = normalize_path_link(file_part);
    norm.starts_with("./") || norm.starts_with("../")
}

/// The vault path (relative, no `.md`, `/`-separated) that a `./` or `../` link points at when
/// written in the file whose relative path is `from_rel` (#46: relative links resolve from the
/// linking note's folder). None for other links, and for links that climb out of the vault
/// (those then go through [`matches_path_or_file`], which matches nothing for `../`).
pub fn relative_link_path(from_rel: &str, file_part: &str) -> Option<String> {
    if !is_relative_link(file_part) {
        return None;
    }
    let norm = normalize_path_link(file_part);
    let mut parts: Vec<&str> = from_rel.split('/').collect();
    parts.pop(); // the linking note itself
    for segment in norm.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            segment => parts.push(segment),
        }
    }
    Some(parts.join("/"))
}

/// Whether a link's file part, written in the file with relative path `from_rel`, points at the
/// file with relative path `target_rel`. `./` and `../` links are resolved from the linking
/// note's folder and compared exactly, so `./X` does not also match a root `X` (#46); other
/// links use [`matches_path_or_file`]. Only for resolved targets: unresolved targets are
/// named by the raw link text and compared with [`matches_path_or_file`].
pub fn link_matches_file(from_rel: Option<&str>, file_part: &str, target_rel: &str) -> bool {
    match from_rel.and_then(|from| relative_link_path(from, file_part)) {
        Some(path) => path == target_rel,
        None => matches_path_or_file(file_part, target_rel),
    }
}

/// `slug(lowercase(s))`: the form in which heading / block infile refs are compared.
pub fn infile_key(s: &str) -> String {
    slug(&s.to_lowercase())
}

/// Link reference label comparison: case-insensitive with whitespace collapsed.
pub fn label_eq(a: &str, b: &str) -> bool {
    let mut x = a.split_whitespace();
    let mut y = b.split_whitespace();
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if eq_lower(p, q) => {}
            _ => return false,
        }
    }
}

fn is_infile_link(k: RefKind) -> bool {
    matches!(
        k,
        RefKind::WikiHeading | RefKind::WikiBlock | RefKind::MdHeading | RefKind::MdBlock
    )
}

/// Files a link file part, written in `from`, resolves to, sorted by path.
pub fn files_for_link(vault: &Vault, from: FileId, file_part: &str) -> Vec<FileId> {
    let from_rel = vault.entry(from).map(|e| e.rel.as_str());
    files_for_link_from(vault, from_rel, file_part)
}

/// [`files_for_link`] with the linking file given by its relative path (None: no relative
/// resolution, as for a link whose file is unknown).
pub fn files_for_link_from(vault: &Vault, from_rel: Option<&str>, file_part: &str) -> Vec<FileId> {
    let mut out: Vec<FileId> = vault
        .files_by_key(&link_key(file_part))
        .iter()
        .copied()
        .filter(|f| {
            vault
                .entry(*f)
                .is_some_and(|e| link_matches_file(from_rel, file_part, &e.rel))
        })
        .collect();
    if out.len() > 1 {
        out.sort_by(|a, b| vault.path(*a).cmp(&vault.path(*b)));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Positions
// ---------------------------------------------------------------------------------------------

/// The reference under the cursor in `file` (inclusive range containment).
pub fn reference_at(vault: &Vault, file: FileId, pos: Position) -> Option<(RefLoc, &Reference)> {
    let doc = vault.doc(file)?;
    doc.references
        .iter()
        .enumerate()
        .find(|(_, r)| range_contains(&r.range, pos))
        .map(|(i, r)| {
            (
                RefLoc {
                    file,
                    idx: i as u32,
                },
                r,
            )
        })
}

/// The target defined under the cursor (heading, block id, tag, footnote def, link ref def),
/// else `Target::File(file)` (`main`'s `select_referenceable_at_position`).
pub fn target_at(vault: &Vault, file: FileId, pos: Position) -> Target {
    let Some(doc) = vault.doc(file) else {
        return Target::File(file);
    };
    let hit = |r: &Range| range_contains(r, pos);
    if let Some(i) = doc.headings.iter().position(|h| hit(&h.range)) {
        return Target::Heading(file, i);
    }
    if let Some(i) = doc.block_ids.iter().position(|b| hit(&b.range)) {
        return Target::Block(file, i);
    }
    if let Some(i) = doc.tags.iter().position(|t| hit(&t.range)) {
        return Target::Tag(file, i);
    }
    if let Some(i) = doc.footnotes.iter().position(|f| hit(&f.range)) {
        return Target::Footnote(file, i);
    }
    if let Some(i) = doc.link_ref_defs.iter().position(|d| hit(&d.range)) {
        return Target::LinkRefDef(file, i);
    }
    Target::File(file)
}

/// All targets defined in one file, in `main`'s order: File, headings, blocks, tags,
/// footnotes, link ref defs.
pub fn targets_in_file(vault: &Vault, file: FileId) -> Vec<Target> {
    let mut out = Vec::new();
    push_targets_in_file(vault, file, &mut out);
    out
}

fn push_targets_in_file(vault: &Vault, file: FileId, out: &mut Vec<Target>) {
    let Some(doc) = vault.doc(file) else {
        return;
    };
    out.reserve(
        1 + doc.headings.len()
            + doc.block_ids.len()
            + doc.tags.len()
            + doc.footnotes.len()
            + doc.link_ref_defs.len(),
    );
    out.push(Target::File(file));
    out.extend((0..doc.headings.len()).map(|i| Target::Heading(file, i)));
    out.extend((0..doc.block_ids.len()).map(|i| Target::Block(file, i)));
    out.extend((0..doc.tags.len()).map(|i| Target::Tag(file, i)));
    out.extend((0..doc.footnotes.len()).map(|i| Target::Footnote(file, i)));
    out.extend((0..doc.link_ref_defs.len()).map(|i| Target::LinkRefDef(file, i)));
}

/// Every resolved target in the vault followed by the distinct unresolved link targets
/// (`main`'s `select_referenceable_nodes(None)`). Cached per vault generation.
///
/// Resolved targets come file by file in path order. Unresolved targets are built from every
/// distinct link reference text that is not one of `main`'s resolved refname strings (full
/// path, stem, `..#Heading`, `..#^id`, slugged heading forms -- case-sensitive, as on `main`),
/// sorted by text.
pub fn all_targets(vault: &Vault) -> Arc<Vec<Target>> {
    let mut cache = vault
        .targets_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((g, t)) = cache.as_ref() {
        if *g == vault.generation() {
            return t.clone();
        }
    }
    let t = Arc::new(compute_all_targets(vault));
    *cache = Some((vault.generation(), t.clone()));
    t
}

fn compute_all_targets(vault: &Vault) -> Vec<Target> {
    let mut files: Vec<(&Path, FileId)> = vault
        .files()
        .map(|(id, e)| (e.path.as_path(), id))
        .collect();
    files.sort_unstable();
    let unresolved = unresolved_targets(vault);
    let total: usize = files
        .iter()
        .filter_map(|(_, f)| vault.doc(*f))
        .map(|d| {
            1 + d.headings.len()
                + d.block_ids.len()
                + d.tags.len()
                + d.footnotes.len()
                + d.link_ref_defs.len()
        })
        .sum();
    let mut out = Vec::with_capacity(total + unresolved.len());
    for (_, f) in files {
        push_targets_in_file(vault, f, &mut out);
    }
    out.extend(unresolved);
    out
}

/// The distinct unresolved link targets (the tail of `all_targets`), sorted by text.
pub fn unresolved_targets(vault: &Vault) -> Vec<Target> {
    vault
        .unresolved_link_texts()
        .into_iter()
        .filter_map(|loc| unresolved_target_for(vault.reference(loc)?))
        .collect()
}

/// The unresolved target a link reference stands for (None for tags, footnotes, link refs).
pub fn unresolved_target_for(r: &Reference) -> Option<Target> {
    match r.kind {
        RefKind::WikiFile | RefKind::MdFile => Some(Target::UnresolvedFile {
            text: r.text.clone(),
        }),
        RefKind::WikiHeading | RefKind::MdHeading => Some(Target::UnresolvedHeading {
            file: r.file.clone(),
            heading: r.infile.clone().unwrap_or_default(),
        }),
        RefKind::WikiBlock | RefKind::MdBlock => Some(Target::UnresolvedBlock {
            file: r.file.clone(),
            index: r.infile.clone().unwrap_or_default(),
        }),
        RefKind::Tag | RefKind::Footnote | RefKind::LinkRef => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------------------------

/// Resolved targets only (no unresolved fallback).
pub fn resolve_resolved(vault: &Vault, file: FileId, reference: &Reference) -> Vec<Target> {
    let mut out = Vec::new();
    match reference.kind {
        RefKind::WikiFile | RefKind::MdFile => {
            out.extend(
                files_for_link(vault, file, &reference.file)
                    .into_iter()
                    .map(Target::File),
            );
        }
        RefKind::WikiHeading | RefKind::MdHeading | RefKind::WikiBlock | RefKind::MdBlock => {
            let key = infile_key(reference.infile.as_deref().unwrap_or(""));
            // Fix (#153): heading links resolve only to headings and block links only to
            // block ids; `main` matched both, so `[[#^x]]` also hit a heading `# x`.
            let is_block = matches!(reference.kind, RefKind::WikiBlock | RefKind::MdBlock);
            for f in files_for_link(vault, file, &reference.file) {
                let Some(doc) = vault.doc(f) else { continue };
                if !is_block {
                    for (i, h) in doc.headings.iter().enumerate() {
                        if infile_key(&h.text) == key {
                            out.push(Target::Heading(f, i));
                        }
                    }
                } else {
                    for (i, b) in doc.block_ids.iter().enumerate() {
                        if infile_key(&b.index) == key {
                            out.push(Target::Block(f, i));
                        }
                    }
                }
            }
        }
        RefKind::Tag => {
            let name = reference.text.strip_prefix('#').unwrap_or(&reference.text);
            let mut defs: Vec<(FileId, u32)> = vault.tag_defs(name).to_vec();
            defs.sort_by(|a, b| (vault.path(a.0), a.1).cmp(&(vault.path(b.0), b.1)));
            out.extend(defs.into_iter().map(|(f, i)| Target::Tag(f, i as usize)));
        }
        RefKind::Footnote => {
            if let Some(doc) = vault.doc(file) {
                for (i, d) in doc.footnotes.iter().enumerate() {
                    if d.index == reference.text {
                        out.push(Target::Footnote(file, i));
                    }
                }
            }
        }
        RefKind::LinkRef => {
            if let Some(doc) = vault.doc(file) {
                for (i, d) in doc.link_ref_defs.iter().enumerate() {
                    if label_eq(&d.label, &reference.text) {
                        out.push(Target::LinkRefDef(file, i));
                    }
                }
            }
        }
    }
    out
}

/// Whether a link (`kind` a link kind, with its file part and infile), written in the file
/// with relative path `from_rel`, resolves to some target by the rules of [`resolve_resolved`].
pub fn link_resolves(
    vault: &Vault,
    from_rel: Option<&str>,
    kind: RefKind,
    file: &str,
    infile: Option<&str>,
) -> bool {
    let files = files_for_link_from(vault, from_rel, file);
    match kind {
        RefKind::WikiFile | RefKind::MdFile => !files.is_empty(),
        RefKind::WikiHeading | RefKind::MdHeading | RefKind::WikiBlock | RefKind::MdBlock => {
            let key = infile_key(infile.unwrap_or(""));
            let is_block = matches!(kind, RefKind::WikiBlock | RefKind::MdBlock);
            files.into_iter().filter_map(|f| vault.doc(f)).any(|doc| {
                if is_block {
                    doc.block_ids.iter().any(|b| infile_key(&b.index) == key)
                } else {
                    doc.headings.iter().any(|h| infile_key(&h.text) == key)
                }
            })
        }
        RefKind::Tag | RefKind::Footnote | RefKind::LinkRef => false,
    }
}

/// Targets a reference points at (`main`'s `select_referenceables_for_reference`): resolved
/// targets; if a link resolves to nothing, exactly one unresolved target.
pub fn resolve(vault: &Vault, file: FileId, reference: &Reference) -> Vec<Target> {
    let out = resolve_resolved(vault, file, reference);
    if out.is_empty() {
        if let Some(t) = unresolved_target_for(reference) {
            return vec![t];
        }
    }
    out
}

/// The unresolved target `main` associated with a link (its `select_referenceables_for_reference`
/// filtered to unresolved ones): the link's own unresolved target when it resolves to nothing,
/// and also when its text is not one of `main`'s resolved refname strings although it resolves
/// (e.g. `[x](Note.md#definition)` for a heading "Definition": main's case-sensitive name set
/// made that an unresolved target too, which then shows up in completions).
pub fn unresolved_target_of_link(
    vault: &Vault,
    file: FileId,
    reference: &Reference,
) -> Option<Target> {
    if !reference.kind.is_link() {
        return None;
    }
    if resolve_resolved(vault, file, reference).is_empty()
        || !vault.is_resolved_name(&reference.text)
    {
        return unresolved_target_for(reference);
    }
    None
}

/// True if this is a link (file/heading/block) that resolves to nothing.
pub fn is_unresolved(vault: &Vault, file: FileId, reference: &Reference) -> bool {
    reference.kind.is_link() && resolve_resolved(vault, file, reference).is_empty()
}

/// Indices (into `references`) of the unresolved references of `file`, in order.
pub fn unresolved_in_file(vault: &Vault, file: FileId) -> Vec<usize> {
    let Some(doc) = vault.doc(file) else {
        return vec![];
    };
    // Large files (100k-line notes): check the references on rayon threads (same order).
    if doc.references.len() >= PAR_REFS_MIN {
        use rayon::prelude::*;
        return doc
            .references
            .par_iter()
            .enumerate()
            .filter(|(_, r)| is_unresolved(vault, file, r))
            .map(|(i, _)| i)
            .collect();
    }
    doc.references
        .iter()
        .enumerate()
        .filter(|(_, r)| is_unresolved(vault, file, r))
        .map(|(i, _)| i)
        .collect()
}

/// Per-file reference loops switch to rayon at this many references.
pub(crate) const PAR_REFS_MIN: usize = 4096;

// ---------------------------------------------------------------------------------------------
// Backlinks
// ---------------------------------------------------------------------------------------------

/// Links pointing at the target named by `refname_path` (+ `infile`). `resolved`: the target
/// is an existing file (or one of its headings / blocks), not an unresolved link text.
fn links_matching<'a>(
    vault: &'a Vault,
    refname_path: &'a str,
    infile: Option<(&'a str, bool)>,
    resolved: bool,
) -> impl Iterator<Item = RefLoc> + 'a {
    let key = last_segment(refname_path).to_lowercase();
    let infile = infile.map(|(s, block)| (infile_key(s), block));
    vault
        .link_refs_by_key(&key)
        .iter()
        .copied()
        .filter(move |loc| {
            let Some(r) = vault.reference(*loc) else {
                return false;
            };
            // Resolved targets resolve `./` / `../` links from the linking note (#46).
            let file_ok = |r: &Reference| match resolved {
                true => link_matches_file(
                    vault.entry(loc.file).map(|e| e.rel.as_str()),
                    &r.file,
                    refname_path,
                ),
                false => matches_path_or_file(&r.file, refname_path),
            };
            match &infile {
                // file / unresolved-file targets: every link kind
                None => r.kind.is_link() && file_ok(r),
                // Fix (#153): heading targets take heading links, block targets block links.
                Some((k, block)) => {
                    is_infile_link(r.kind)
                        && matches!(r.kind, RefKind::WikiBlock | RefKind::MdBlock) == *block
                        && file_ok(r)
                        && infile_key(r.infile.as_deref().unwrap_or("")) == *k
                }
            }
        })
}

/// References pointing at `target` (`main`'s `select_references_for_referenceable` with
/// `matches_reference`), sorted by file mtime, newest first (stable within a file).
pub fn references_to(vault: &Vault, target: &Target) -> Vec<RefLoc> {
    let mut out: Vec<RefLoc> = match target {
        Target::File(f) => match vault.entry(*f) {
            Some(e) => links_matching(vault, &e.rel, None, true).collect(),
            None => vec![],
        },
        Target::Heading(f, i) => match (
            vault.entry(*f),
            vault.doc(*f).and_then(|d| d.headings.get(*i)),
        ) {
            (Some(e), Some(h)) => {
                links_matching(vault, &e.rel, Some((&h.text, false)), true).collect()
            }
            _ => vec![],
        },
        Target::Block(f, i) => match (
            vault.entry(*f),
            vault.doc(*f).and_then(|d| d.block_ids.get(*i)),
        ) {
            (Some(e), Some(b)) => {
                links_matching(vault, &e.rel, Some((&b.index, true)), true).collect()
            }
            _ => vec![],
        },
        Target::Tag(f, i) => match vault.doc(*f).and_then(|d| d.tags.get(*i)) {
            Some(t) => vault.tag_refs(&t.name, true),
            None => vec![],
        },
        Target::Footnote(f, i) => match vault.doc(*f).and_then(|d| Some((d, d.footnotes.get(*i)?)))
        {
            Some((d, def)) => d
                .references
                .iter()
                .enumerate()
                .filter(|(_, r)| r.kind == RefKind::Footnote && r.text == def.index)
                .map(|(idx, _)| RefLoc {
                    file: *f,
                    idx: idx as u32,
                })
                .collect(),
            None => vec![],
        },
        Target::LinkRefDef(f, i) => match vault
            .doc(*f)
            .and_then(|d| Some((d, d.link_ref_defs.get(*i)?)))
        {
            Some((d, def)) => d
                .references
                .iter()
                .enumerate()
                .filter(|(_, r)| r.kind == RefKind::LinkRef && label_eq(&r.text, &def.label))
                .map(|(idx, _)| RefLoc {
                    file: *f,
                    idx: idx as u32,
                })
                .collect(),
            None => vec![],
        },
        Target::UnresolvedFile { text } => links_matching(vault, text, None, false).collect(),
        Target::UnresolvedHeading { file, heading } => {
            links_matching(vault, file, Some((heading, false)), false).collect()
        }
        Target::UnresolvedBlock { file, index } => {
            links_matching(vault, file, Some((index, true)), false).collect()
        }
    };
    sort_newest_first(vault, &mut out);
    out
}

/// Sort by file mtime (newest first), then path, then *reverse* reference order in the file.
/// `main` stable-sorted by mtime and then reversed the whole list, so within one file its
/// references come last-first (in its per-file order: wiki, md, tags, footnotes, link refs,
/// which `ParsedDoc::references` keeps). Files with equal mtimes were in HashMap order on
/// `main`; v2 breaks that tie by path. The mtimes are read from disk now, as on `main`
/// (see [`disk_mtimes`]).
pub fn sort_newest_first(vault: &Vault, locs: &mut [RefLoc]) {
    let mtimes = disk_mtimes(vault, locs.iter().map(|l| l.file));
    locs.sort_by(|a, b| {
        let key = |f: FileId| {
            let path = vault.entry(f).map(|e| e.path.as_path());
            (Reverse(mtimes.get(&f).copied()), path)
        };
        key(a.file).cmp(&key(b.file)).then(b.idx.cmp(&a.idx))
    });
}

/// Modification times of `files` (each stat'ed once), read from disk at request time like
/// `main`, which stat'ed backlink files on every request: a note re-stamped without a file
/// event still sorts by its new mtime. Falls back to the mtime cached in the index when the
/// file can't be stat'ed (an unsaved new buffer; `main` used the epoch / "newest" there).
pub fn disk_mtimes(
    vault: &Vault,
    files: impl IntoIterator<Item = FileId>,
) -> crate::index::HashMap<FileId, SystemTime> {
    let mut ids: Vec<FileId> = files.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    let stat = |f: &FileId| {
        let entry = vault.entry(*f)?;
        let mtime = std::fs::metadata(&entry.path)
            .and_then(|m| m.modified())
            .unwrap_or(entry.mtime);
        Some((*f, mtime))
    };
    if ids.len() >= PAR_STAT_MIN {
        use rayon::prelude::*;
        ids.par_iter().filter_map(stat).collect()
    } else {
        ids.iter().filter_map(stat).collect()
    }
}

/// [`disk_mtimes`] stats on rayon threads from this many files.
const PAR_STAT_MIN: usize = 64;

// ---------------------------------------------------------------------------------------------
// Names, ranges, paths, previews
// ---------------------------------------------------------------------------------------------

pub fn refname(vault: &Vault, target: &Target) -> Option<Refname> {
    let rel = |f: &FileId| vault.entry(*f).map(|e| e.rel.clone());
    Some(match target {
        Target::File(f) => {
            let r = rel(f)?;
            Refname {
                full: r.clone(),
                path: Some(r),
                infile: None,
            }
        }
        Target::Heading(f, i) => {
            let r = rel(f)?;
            let h = &vault.doc(*f)?.headings.get(*i)?.text;
            Refname {
                full: format!("{r}#{h}"),
                path: Some(r),
                infile: Some(h.clone()),
            }
        }
        Target::Block(f, i) => {
            let r = rel(f)?;
            let b = &vault.doc(*f)?.block_ids.get(*i)?.index;
            Refname {
                full: format!("{r}#^{b}"),
                path: Some(r),
                infile: Some(format!("^{b}")),
            }
        }
        Target::Tag(f, i) => {
            let t = &vault.doc(*f)?.tags.get(*i)?.name;
            Refname {
                full: format!("#{t}"),
                path: Some(t.clone()),
                infile: None,
            }
        }
        Target::Footnote(f, i) => Refname {
            full: vault.doc(*f)?.footnotes.get(*i)?.index.clone(),
            path: None,
            infile: None,
        },
        Target::LinkRefDef(f, i) => Refname {
            full: vault.doc(*f)?.link_ref_defs.get(*i)?.label.clone(),
            path: None,
            infile: None,
        },
        Target::UnresolvedFile { text } => Refname {
            full: text.clone(),
            path: Some(text.clone()),
            infile: None,
        },
        Target::UnresolvedHeading { file, heading } => Refname {
            full: format!("{file}#{heading}"),
            path: Some(file.clone()),
            infile: Some(heading.clone()),
        },
        Target::UnresolvedBlock { file, index } => Refname {
            full: format!("{file}#^{index}"),
            path: Some(file.clone()),
            infile: Some(format!("^{index}")),
        },
    })
}

/// Range of a target in its file (File -> 0:0..0:1, like `main`); None for unresolved.
pub fn target_range(vault: &Vault, target: &Target) -> Option<Range> {
    match target {
        Target::File(f) => {
            vault.entry(*f)?;
            Some(Range::new(Position::new(0, 0), Position::new(0, 1)))
        }
        Target::Heading(f, i) => Some(vault.doc(*f)?.headings.get(*i)?.range),
        Target::Block(f, i) => Some(vault.doc(*f)?.block_ids.get(*i)?.range),
        Target::Tag(f, i) => Some(vault.doc(*f)?.tags.get(*i)?.range),
        Target::Footnote(f, i) => Some(vault.doc(*f)?.footnotes.get(*i)?.range),
        Target::LinkRefDef(f, i) => Some(vault.doc(*f)?.link_ref_defs.get(*i)?.range),
        _ => None,
    }
}

/// Path of a target. Unresolved targets: `root/<file part>` (no extension, as `main`).
pub fn target_path(vault: &Vault, target: &Target) -> PathBuf {
    match target {
        Target::UnresolvedFile { text } => vault.root().join(text),
        Target::UnresolvedHeading { file, .. } | Target::UnresolvedBlock { file, .. } => {
            vault.root().join(file)
        }
        t => t
            .file_id()
            .and_then(|f| vault.path(f))
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    }
}

/// `main`'s `select_referenceable_preview` (single-line file -> Empty; heading: its line
/// through +10 lines; file: lines 0..=13; footnote / link ref def / block: its line(s)).
pub fn preview(vault: &Vault, target: &Target) -> Option<Preview> {
    let f = target.file_id()?;
    let doc = vault.doc(f)?;
    if doc.len_lines() == 1 {
        return Some(Preview::Empty);
    }
    let lines = |from: usize, to: usize| -> String {
        (from..=to).filter_map(|l| doc.line_with_eol(l)).collect()
    };
    match target {
        // #535: a link reference definition can wrap lines; preview all of them (on `main`
        // definitions were single-line, so this is its one-line preview).
        Target::LinkRefDef(..) => {
            let r = target_range(vault, target)?;
            Some(Preview::Text(lines(
                r.start.line as usize,
                r.end.line as usize,
            )))
        }
        Target::Footnote(..) | Target::Block(..) => {
            let r = target_range(vault, target)?;
            Some(Preview::Text(
                doc.line_with_eol(r.start.line as usize)?.to_string(),
            ))
        }
        Target::Heading(..) => {
            let r = target_range(vault, target)?;
            Some(Preview::Text(lines(
                r.start.line as usize,
                r.end.line as usize + 10,
            )))
        }
        Target::File(_) => Some(Preview::Text(lines(0, 13))),
        _ => None,
    }
}

/// Relative path (no `.md`, `/`-separated) of a path under the vault root
/// (`main`'s `get_obsidian_ref_path`).
pub fn rel_path(vault: &Vault, path: &std::path::Path) -> Option<String> {
    crate::index::rel_path_of(vault.root(), path)
}

#[cfg(test)]
pub(crate) mod tests;
