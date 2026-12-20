//! Incremental vault index. Owner: index worker. See REWRITE.md "Index".
//!
//! Design:
//! - Files live in `Vec<Option<FileEntry>>` slots addressed by `FileId`; freed slots are reused.
//! - Every inverted index is patched per file: a file's *contribution* (its keys) is computed
//!   from `(rel, doc)` by [`Contrib::compute`] (pure, so it can run on rayon threads during the
//!   bulk build), added on insert and re-derived from the old doc and removed on replace/remove.
//!   Updates therefore cost O(references and targets in the file) plus the length of the
//!   posting lists the file touches (`Vec::retain`).
//! - `generation` is bumped by every mutation; query-level caches (`all_targets`) key on it.

pub mod bench;
mod walk;

use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::config::Settings;
use crate::model::{ParseOptions, ParsedDoc, RefKind};

pub use walk::{discover, discover_with};

/// Hash maps of the index: Fx hashing (non-cryptographic; keys are local vault data).
pub(crate) type HashMap<K, V> = rustc_hash::FxHashMap<K, V>;
pub(crate) type HashSet<K> = rustc_hash::FxHashSet<K>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// A reference location: file + index into that file's `ParsedDoc::references`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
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

/// Unresolved-target bookkeeping that the query layer also caches.
pub(crate) type TargetsCache = Mutex<Option<(u64, Arc<Vec<crate::query::Target>>)>>;

#[derive(Debug, Default)]
pub struct Vault {
    root: PathBuf,
    opts: ParseOptions,
    generation: u64,
    slots: Vec<Option<FileEntry>>,
    free: Vec<u32>,
    live: usize,
    by_path: HashMap<PathBuf, FileId>,
    by_key: HashMap<String, Vec<FileId>>,
    by_rel: HashMap<String, Vec<FileId>>,
    link_refs: HashMap<String, Vec<RefLoc>>,
    tag_refs: BTreeMap<String, Vec<RefLoc>>,
    /// Tag targets: name -> (file, index into `doc.tags`).
    tag_defs: BTreeMap<String, Vec<(FileId, u32)>>,
    /// Link-reference (`[label]`) text -> number of uses (for `ref_text_count`).
    linkref_counts: HashMap<String, u32>,
    pub(crate) targets_cache: TargetsCache,
    unresolved: Mutex<UnresolvedCache>,
    /// Link keys (groups) holding a path link whose raw last segment differs from its key
    /// (`%20` / `\ `); those groups are re-checked after every mutation.
    odd_groups: HashMap<String, u32>,
    /// Set while `walk::assemble` merges: skip per-file dirty marking.
    bulk: bool,
    /// Sorted contributions of the indexed large files (`index_size >= PAR_INDEX_MIN`), so that
    /// replacing or removing one does not re-derive its old keys. Always equal to
    /// `Contrib::compute_sorted` of the file's current doc; files without an entry are
    /// recomputed.
    big_contribs: HashMap<FileId, Contrib>,
}

/// Lowercase key of a link's file part, as stored in `link_refs`: for path links (`/`) the
/// last segment after `%20`/`\ ` normalization, otherwise the whole file part.
pub fn link_key(file_part: &str) -> String {
    let mut s = String::new();
    push_link_key(&mut s, file_part);
    s
}

/// Append [`link_key`]`(file_part)` to `out` (no allocation unless the key is non-ASCII or
/// needs `%20` / `\ ` normalization).
pub(crate) fn push_link_key(out: &mut String, file_part: &str) {
    let norm;
    let part = if file_part.contains('/') {
        norm = normalize_path_link(file_part);
        norm.rsplit('/').next().unwrap_or("")
    } else {
        file_part
    };
    push_lowercase(out, part);
}

/// Append `s.to_lowercase()` to `out`.
fn push_lowercase(out: &mut String, s: &str) {
    if s.is_ascii() {
        let start = out.len();
        out.push_str(s);
        // ASCII-only range, so this keeps `out` valid UTF-8.
        out[start..].make_ascii_lowercase();
    } else {
        // Full Unicode rules (e.g. final sigma) need the whole string.
        out.push_str(&s.to_lowercase());
    }
}

/// `%20` and `\ ` -> space (`main`'s path-link normalization; no prefix stripping).
pub fn normalize_path_link(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains("%20") || s.contains("\\ ") {
        std::borrow::Cow::Owned(s.replace("%20", " ").replace("\\ ", " "))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// Relative refname path of `path` under `root`: no `.md`, `/`-separated
/// (`main`'s `get_obsidian_ref_path`, but only a `.md` extension is stripped -- #540).
pub fn rel_path_of(root: &Path, path: &Path) -> Option<String> {
    let diff = pathdiff::diff_paths(path, root)?;
    let mut out = String::new();
    for (i, c) in diff.components().enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(c.as_os_str().to_str()?);
    }
    if let Some(s) = out.strip_suffix(".md") {
        out.truncate(s.len());
    }
    Some(out)
}

pub(crate) fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn last_segment(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Link class for "used N times": a wikilink and a markdown link of the same class (file,
/// heading, block) count as one kind.
fn link_class(k: RefKind) -> u8 {
    match k {
        RefKind::WikiFile | RefKind::MdFile => 0,
        RefKind::WikiHeading | RefKind::MdHeading => 1,
        RefKind::WikiBlock | RefKind::MdBlock => 2,
        RefKind::Tag => 3,
        RefKind::Footnote => 4,
        RefKind::LinkRef => 5,
    }
}

/// `main`'s heading-slug: spaces -> `-`.
pub fn slug(s: &str) -> String {
    s.replace(' ', "-")
}

#[derive(Debug, Default)]
struct UnresolvedCache {
    /// Groups are built lazily on the first `unresolved_link_texts` call (and again after a
    /// bulk build); until then mutations do no bookkeeping.
    built: bool,
    /// Groups whose text summary must be rebuilt from `link_refs`.
    rescan: HashSet<String>,
    /// Groups whose texts' resolution status must be re-evaluated.
    recheck: HashSet<String>,
    groups: HashMap<String, Group>,
}

/// text -> (uses, first RefLoc)
type GroupTexts = HashMap<String, (u32, RefLoc)>;

/// Distinct link texts of one link key.
#[derive(Debug, Default)]
struct Group {
    texts: GroupTexts,
    /// representatives of the unresolved texts
    unresolved: Vec<RefLoc>,
}

/// `slug(a) == slug(b)` without allocating.
pub fn slug_eq(a: &str, b: &str) -> bool {
    let f = |c: char| if c == ' ' { '-' } else { c };
    a.len() == b.len() && a.chars().map(f).eq(b.chars().map(f))
}

/// Keys one file contributes to the inverted indexes. Pure function of (rel, doc).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Contrib {
    key: String,
    rel_lower: String,
    link_keys: Vec<Posting>,
    odd_keys: Vec<String>,
    tag_refs: Vec<Posting>,
    tag_defs: Vec<Posting>,
    linkref_texts: Vec<String>,
}

/// One posting of a [`Contrib`]: `idx` under `key` (`hash` is the key's Fx hash).
#[derive(Debug, PartialEq)]
struct Posting {
    hash: u64,
    key: String,
    idx: u32,
}

impl Posting {
    fn new(key: String, idx: u32) -> Posting {
        Posting {
            hash: rustc_hash::FxBuildHasher.hash_one(key.as_str()),
            key,
            idx,
        }
    }
    /// The order of runs: by hash, then key (so equal keys are adjacent and comparisons
    /// rarely touch the strings).
    fn run_cmp(&self, other: &Posting) -> std::cmp::Ordering {
        self.hash
            .cmp(&other.hash)
            .then_with(|| self.key.cmp(&other.key))
    }
    fn same_key(&self, other: &Posting) -> bool {
        self.hash == other.hash && self.key == other.key
    }
}

/// Sort postings by `(hash, key, idx)`: each key's postings become one run, in `idx` order.
fn sort_postings(v: &mut [Posting]) {
    // `idx` is unique, so the unstable sorts are deterministic.
    v.sort_unstable_by_key(|p| (p.hash, p.idx));
    // Distinct keys with the same hash: order them by key within the hash group.
    for g in v.chunk_by_mut(|a, b| a.hash == b.hash) {
        if g.len() > 1 && g.iter().any(|p| p.key != g[0].key) {
            g.sort_unstable_by(|a, b| (&a.key, a.idx).cmp(&(&b.key, b.idx)));
        }
    }
}

/// The per-file (not per-posting) part of a [`Contrib`].
#[derive(Debug, Default)]
pub(crate) struct FileKeys {
    key: String,
    rel_lower: String,
    odd_keys: Vec<String>,
    linkref_texts: Vec<String>,
}

impl FileKeys {
    pub(crate) fn compute(path: &Path, rel: &str, doc: &ParsedDoc) -> FileKeys {
        let mut c = FileKeys {
            key: file_stem(path).to_lowercase(),
            rel_lower: rel.to_lowercase(),
            ..Default::default()
        };
        for r in &doc.references {
            match r.kind {
                RefKind::Tag | RefKind::Footnote => {}
                RefKind::LinkRef => c.linkref_texts.push(r.text.clone()),
                _ => {
                    if r.file.contains('/') {
                        let k = link_key(&r.file);
                        if k != last_segment(&r.file).to_lowercase() {
                            c.odd_keys.push(k);
                        }
                    }
                }
            }
        }
        c
    }
}

/// The posting keys of `doc`, each group in order: `link(file_part, idx)` for every link
/// reference (its key is `link_key(file_part)`), `tag_ref(name, idx)` for every tag reference
/// (name without `#`), and `tag_def(name, idx)` for every entry of `doc.tags`. `idx` indexes
/// `doc.references` resp. `doc.tags`. Shared by [`Contrib::compute`] and the parallel bulk
/// build so that both derive the same keys.
pub(crate) fn visit_posting_keys(
    doc: &ParsedDoc,
    mut link: impl FnMut(&str, u32),
    mut tag_ref: impl FnMut(&str, u32),
    mut tag_def: impl FnMut(&str, u32),
) {
    for (i, r) in doc.references.iter().enumerate() {
        let i = i as u32;
        match r.kind {
            RefKind::Tag => tag_ref(r.text.strip_prefix('#').unwrap_or(&r.text), i),
            RefKind::LinkRef | RefKind::Footnote => {}
            _ => link(&r.file, i),
        }
    }
    for (i, t) in doc.tags.iter().enumerate() {
        tag_def(&t.name, i as u32);
    }
}

/// Files with at least this many references and tags are re-indexed with the independent
/// steps (old/new contributions, the three posting maps) running on rayon threads. Unit tests
/// use a tiny threshold so that the randomized index tests cover the parallel path.
const PAR_INDEX_MIN: usize = if cfg!(test) { 6 } else { 4096 };

/// `(a(), b())`, run with `rayon::join` when `par`.
fn join<A: Send, B: Send>(
    par: bool,
    a: impl FnOnce() -> A + Send,
    b: impl FnOnce() -> B + Send,
) -> (A, B) {
    if par {
        rayon::join(a, b)
    } else {
        (a(), b())
    }
}

fn index_size(doc: &ParsedDoc) -> usize {
    doc.references.len() + doc.tags.len()
}

impl Contrib {
    /// [`Contrib::compute`] with every posting group sorted by [`sort_postings`], so that each
    /// key's postings form one run (see [`replace_runs`]).
    fn compute_sorted(path: &Path, rel: &str, doc: &ParsedDoc) -> Contrib {
        let mut c = Contrib::compute(path, rel, doc);
        c.sort_runs();
        c
    }
    fn sort_runs(&mut self) {
        sort_postings(&mut self.link_keys);
        sort_postings(&mut self.tag_refs);
        sort_postings(&mut self.tag_defs);
    }

    pub(crate) fn compute(path: &Path, rel: &str, doc: &ParsedDoc) -> Contrib {
        let f = FileKeys::compute(path, rel, doc);
        let mut c = Contrib {
            key: f.key,
            rel_lower: f.rel_lower,
            odd_keys: f.odd_keys,
            linkref_texts: f.linkref_texts,
            ..Default::default()
        };
        visit_posting_keys(
            doc,
            |file, i| c.link_keys.push(Posting::new(link_key(file), i)),
            |name, i| c.tag_refs.push(Posting::new(name.to_string(), i)),
            |name, i| c.tag_defs.push(Posting::new(name.to_string(), i)),
        );
        c
    }
}

fn remove_from_vec<T: PartialEq>(v: &mut Vec<T>, pred: impl Fn(&T) -> bool) {
    v.retain(|x| !pred(x));
}

impl Vault {
    /// Empty vault rooted at `root`.
    pub fn new(root: &Path, opts: ParseOptions) -> Vault {
        Vault {
            root: root.to_path_buf(),
            opts,
            ..Default::default()
        }
    }
    /// Walk + parallel parse + build indexes (startup).
    pub fn build(root: &Path, settings: &Settings) -> Vault {
        Self::build_with_progress(root, settings, &|_, _| {})
    }
    /// `build`, reporting `(files_done, total)` about every 2% of the files (and at the end).
    pub fn build_with_progress(
        root: &Path,
        settings: &Settings,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Vault {
        let paths = discover(root, settings);
        Self::build_from_paths(root, ParseOptions::from_settings(settings), paths, progress)
    }
    /// Parallel read + parse of `paths` (one rayon task per file), then a serial index build.
    /// Unreadable files are skipped.
    pub fn build_from_paths(
        root: &Path,
        opts: ParseOptions,
        paths: Vec<PathBuf>,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Vault {
        walk::build_from_paths(root, opts, paths, progress)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn parse_options(&self) -> ParseOptions {
        self.opts
    }
    /// Monotonic counter bumped by every mutation (for caches).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Parse `text` and insert/replace `path`. mtime is read from disk if the file exists,
    /// else `SystemTime::now()`.
    pub fn upsert(&mut self, path: &Path, text: &str) -> FileId {
        let doc = crate::parse::parse(text, &file_stem(path), &self.opts);
        let mtime = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or_else(|_| SystemTime::now());
        self.insert_parsed(path, doc, mtime)
    }
    /// Insert an already parsed doc (lets the caller parse outside a write lock).
    pub fn insert_parsed(&mut self, path: &Path, doc: ParsedDoc, mtime: SystemTime) -> FileId {
        let rel = rel_path_of(&self.root, path).unwrap_or_else(|| file_stem(path));
        self.insert_impl(path.to_path_buf(), rel, Arc::new(doc), mtime, None)
    }

    pub(crate) fn insert_with_contrib(
        &mut self,
        path: PathBuf,
        rel: String,
        doc: Arc<ParsedDoc>,
        mtime: SystemTime,
        contrib: Contrib,
    ) -> FileId {
        self.insert_impl(path, rel, doc, mtime, Some(contrib))
    }

    /// Insert or replace `path` (`contrib`: its contribution, if already computed). Replacing
    /// patches each posting list once per key the old or new doc uses (one splice of the
    /// file's run), not once per reference. For large files the independent steps overlap:
    /// the new contribution is derived while the old one is unindexed, and the posting lists
    /// are patched while the per-file keys are updated.
    fn insert_impl(
        &mut self,
        path: PathBuf,
        rel: String,
        doc: Arc<ParsedDoc>,
        mtime: SystemTime,
        contrib: Option<Contrib>,
    ) -> FileId {
        self.generation += 1;
        let existing = self
            .by_path
            .get(&path)
            .copied()
            .filter(|id| self.entry(*id).is_some());
        let old_size = existing.and_then(|id| self.doc(id)).map_or(0, index_size);
        let par = old_size + index_size(&doc) >= PAR_INDEX_MIN;
        let new_contrib = || {
            let mut c = contrib.unwrap_or_else(|| Contrib::compute(&path, &rel, &doc));
            c.sort_runs();
            c
        };
        let (contrib, (id, old)) = join(par, new_contrib, || match existing {
            Some(id) => {
                let old = match self.big_contribs.remove(&id) {
                    Some(c) => c,
                    None => {
                        let e = self.entry(id).expect("existing entry");
                        Contrib::compute_sorted(&e.path, &e.rel, &e.doc)
                    }
                };
                self.remove_file_keys(id, &old);
                (id, Some(old))
            }
            None => (self.allocate_id(&path), None),
        });
        let entry = FileEntry {
            path,
            rel,
            key: contrib.key.clone(),
            mtime,
            doc,
        };
        let big = index_size(&entry.doc) >= PAR_INDEX_MIN;
        let mut maps = self.take_posting_maps();
        let (old_entry, ()) = join(
            par,
            || {
                let old_entry = self.slots[id.0 as usize].replace(entry);
                self.add_file_keys(id, &contrib);
                old_entry
            },
            || maps.replace(id, old.as_ref(), &contrib),
        );
        self.put_posting_maps(maps);
        if big {
            self.big_contribs.insert(id, contrib);
        }
        drop_entry(old_entry);
        drop_big(old);
        id
    }

    /// FileId for a path not in the vault yet (reusing a free slot), registered in `by_path`.
    /// A path that is registered with an empty slot (not reachable through the public API)
    /// keeps its id.
    fn allocate_id(&mut self, path: &Path) -> FileId {
        if let Some(&id) = self.by_path.get(path) {
            return id;
        }
        let id = match self.free.pop() {
            Some(i) => FileId(i),
            None => {
                self.slots.push(None);
                FileId(self.slots.len() as u32 - 1)
            }
        };
        self.by_path.insert(path.to_path_buf(), id);
        self.live += 1;
        id
    }

    pub(crate) fn mark_all_dirty(&mut self) {
        let u = self.unresolved.get_mut().unwrap_or_else(|e| e.into_inner());
        *u = UnresolvedCache::default();
    }

    /// Patch the unresolved-text groups for `id`'s links being added or removed (the doc must
    /// still be in its slot), and schedule re-checks for the groups whose resolution may
    /// change: the file's own key and every key it links to.
    fn mark_dirty(&mut self, id: FileId, c: &Contrib, adding: bool) {
        if self.bulk {
            return;
        }
        let u = self.unresolved.get_mut().unwrap_or_else(|e| e.into_inner());
        if !u.built {
            return;
        }
        let Some(doc) = self
            .slots
            .get(id.0 as usize)
            .and_then(|s| s.as_ref())
            .map(|e| &e.doc)
        else {
            return;
        };
        if !u.recheck.contains(&c.key) {
            u.recheck.insert(c.key.clone());
        }
        for k in self.odd_groups.keys() {
            if !u.recheck.contains(k) {
                u.recheck.insert(k.clone());
            }
        }
        // `link_keys` is grouped by key (`Contrib::sort_runs`): handle one key's run at a time,
        // in reference order within the run (as a per-reference pass would).
        for run in c.link_keys.chunk_by(Posting::same_key) {
            let k = &run[0].key;
            let refs = run.iter().filter_map(|p| {
                let r = doc.references.get(p.idx as usize)?;
                Some((
                    r,
                    RefLoc {
                        file: id,
                        idx: p.idx,
                    },
                ))
            });
            if !u.recheck.contains(k) {
                u.recheck.insert(k.clone());
            }
            if u.rescan.contains(k) {
                continue;
            }
            if adding {
                if !u.groups.contains_key(k) {
                    u.groups.insert(k.clone(), Group::default());
                }
                let g = u.groups.get_mut(k).expect("just inserted");
                for (r, loc) in refs {
                    match g.texts.get_mut(&r.text) {
                        Some(e) => {
                            e.0 += 1;
                            if loc < e.1 {
                                e.1 = loc;
                            }
                        }
                        None => {
                            g.texts.insert(r.text.clone(), (1, loc));
                        }
                    }
                }
            } else {
                let mut refs = refs.peekable();
                let rescan = match u.groups.get_mut(k) {
                    None => refs.peek().is_some(),
                    // The first reference that needs a rescan stops the run: the group is then
                    // rebuilt from `link_refs` anyway.
                    Some(g) => refs.any(|(r, _)| match g.texts.get_mut(&r.text) {
                        None => true,
                        Some(e) if e.0 > 1 => {
                            e.0 -= 1;
                            e.1.file == id
                        }
                        Some(_) => {
                            g.texts.remove(&r.text);
                            false
                        }
                    }),
                };
                if rescan {
                    u.rescan.insert(k.clone());
                }
            }
        }
    }

    /// Index `id`'s contribution (the doc must already be in its slot).
    fn add_contrib(&mut self, id: FileId, mut c: Contrib) {
        c.sort_runs();
        self.add_file_keys(id, &c);
        self.replace_postings(id, None, &c);
        if self.doc(id).is_some_and(|d| index_size(d) >= PAR_INDEX_MIN) {
            self.big_contribs.insert(id, c);
        }
    }

    /// The per-file (non-posting) part of indexing `c` (the doc must be in its slot).
    fn add_file_keys(&mut self, id: FileId, c: &Contrib) {
        for k in &c.odd_keys {
            *self.odd_groups.entry(k.clone()).or_default() += 1;
        }
        self.mark_dirty(id, c, true);
        self.by_key.entry(c.key.clone()).or_default().push(id);
        self.by_rel.entry(c.rel_lower.clone()).or_default().push(id);
        for t in &c.linkref_texts {
            *self.linkref_counts.entry(t.clone()).or_default() += 1;
        }
    }

    /// Remove `id`'s contributions from every index (the slot stays occupied).
    fn unindex(&mut self, id: FileId) {
        let Some(e) = self.slots.get(id.0 as usize).and_then(|s| s.as_ref()) else {
            return;
        };
        let c = match self.big_contribs.remove(&id) {
            Some(c) => c,
            None => Contrib::compute_sorted(&e.path, &e.rel, &e.doc),
        };
        self.remove_file_keys(id, &c);
        self.replace_postings(id, Some(&c), &Contrib::default());
        drop_big(Some(c));
    }

    /// The per-file (non-posting) part of removing `c`, `id`'s current contribution (the doc
    /// must still be in its slot).
    fn remove_file_keys(&mut self, id: FileId, c: &Contrib) {
        self.mark_dirty(id, c, false);
        for k in &c.odd_keys {
            if let Some(n) = self.odd_groups.get_mut(k) {
                *n -= 1;
                if *n == 0 {
                    self.odd_groups.remove(k);
                }
            }
        }
        fn drop_id<K: std::hash::Hash + Eq, S: BuildHasher>(
            m: &mut std::collections::HashMap<K, Vec<FileId>, S>,
            k: &K,
            id: FileId,
        ) {
            if let Some(v) = m.get_mut(k) {
                remove_from_vec(v, |x| *x == id);
                if v.is_empty() {
                    m.remove(k);
                }
            }
        }
        drop_id(&mut self.by_key, &c.key, id);
        drop_id(&mut self.by_rel, &c.rel_lower, id);
        for t in &c.linkref_texts {
            if let Some(n) = self.linkref_counts.get_mut(t) {
                *n -= 1;
                if *n == 0 {
                    self.linkref_counts.remove(t);
                }
            }
        }
    }

    /// Replace `id`'s postings from `old` (its indexed contribution, if any) with those of
    /// `new` (both sorted by `Contrib::sort_runs`): one splice per key.
    fn replace_postings(&mut self, id: FileId, old: Option<&Contrib>, new: &Contrib) {
        let mut maps = self.take_posting_maps();
        maps.replace(id, old, new);
        self.put_posting_maps(maps);
    }

    fn take_posting_maps(&mut self) -> PostingMaps {
        PostingMaps {
            link_refs: std::mem::take(&mut self.link_refs),
            tag_refs: std::mem::take(&mut self.tag_refs),
            tag_defs: std::mem::take(&mut self.tag_defs),
        }
    }

    fn put_posting_maps(&mut self, m: PostingMaps) {
        self.link_refs = m.link_refs;
        self.tag_refs = m.tag_refs;
        self.tag_defs = m.tag_defs;
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        let Some(id) = self.by_path.remove(path) else {
            return false;
        };
        self.generation += 1;
        self.unindex(id);
        self.slots[id.0 as usize] = None;
        self.free.push(id.0);
        self.live -= 1;
        true
    }

    /// Move `from` to `to`, keeping its FileId. The text is re-parsed with the new stem (links
    /// without a file part, `[[#h]]`, take the file's stem). An existing `to` is replaced.
    pub fn rename(&mut self, from: &Path, to: &Path) -> Option<FileId> {
        let id = *self.by_path.get(from)?;
        if from == to {
            return Some(id);
        }
        if self.by_path.contains_key(to) {
            self.remove(to);
        }
        self.generation += 1;
        self.unindex(id);
        let old = self.slots[id.0 as usize].take()?;
        self.by_path.remove(from);
        self.by_path.insert(to.to_path_buf(), id);
        // Only links without a file part depend on the stem (their `file` is the old stem);
        // re-parse only when some reference could be one of those.
        let (old_stem, new_stem) = (file_stem(from), file_stem(to));
        let doc = if old_stem != new_stem
            && old
                .doc
                .references
                .iter()
                .any(|r| r.kind.is_link() && r.file == old_stem)
        {
            Arc::new(crate::parse::parse(&old.doc.text, &new_stem, &self.opts))
        } else {
            old.doc.clone()
        };
        let rel = rel_path_of(&self.root, to).unwrap_or_else(|| file_stem(to));
        let contrib = Contrib::compute(to, &rel, &doc);
        self.slots[id.0 as usize] = Some(FileEntry {
            path: to.to_path_buf(),
            rel,
            key: contrib.key.clone(),
            mtime: old.mtime,
            doc,
        });
        self.add_contrib(id, contrib);
        Some(id)
    }

    pub fn file_id(&self, path: &Path) -> Option<FileId> {
        self.by_path.get(path).copied()
    }
    pub fn entry(&self, id: FileId) -> Option<&FileEntry> {
        self.slots.get(id.0 as usize)?.as_ref()
    }
    pub fn doc(&self, id: FileId) -> Option<&ParsedDoc> {
        self.entry(id).map(|e| &*e.doc)
    }
    /// Shared handle to a doc (cheap clone; lets callers drop the vault lock).
    pub fn doc_arc(&self, id: FileId) -> Option<Arc<ParsedDoc>> {
        self.entry(id).map(|e| e.doc.clone())
    }
    pub fn path(&self, id: FileId) -> Option<&Path> {
        self.entry(id).map(|e| e.path.as_path())
    }
    /// All live files (unspecified but stable order between mutations).
    pub fn files(&self) -> Box<dyn Iterator<Item = (FileId, &FileEntry)> + '_> {
        Box::new(
            self.slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.as_ref().map(|e| (FileId(i as u32), e))),
        )
    }
    pub fn len(&self) -> usize {
        self.live
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Files whose lowercased stem == `key` (already lowercased).
    pub fn files_by_key(&self, key: &str) -> &[FileId] {
        self.by_key.get(key).map(|v| v.as_slice()).unwrap_or(&[])
    }
    /// File whose lowercased relative path (no `.md`) == `rel_lower`. If several files differ
    /// only by case, the first indexed one; see `files_by_rel`.
    pub fn file_by_rel(&self, rel_lower: &str) -> Option<FileId> {
        self.by_rel.get(rel_lower)?.first().copied()
    }
    /// All files whose lowercased relative path == `rel_lower`.
    pub fn files_by_rel(&self, rel_lower: &str) -> &[FileId] {
        self.by_rel
            .get(rel_lower)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }
    /// Link references (any link kind) whose file part's last `/` segment, lowercased, == `key`.
    /// Sorted by RefLoc (FileId, then position).
    /// (For path links the segment is taken after `%20` / `\ ` normalization; see [`link_key`].)
    pub fn link_refs_by_key(&self, key: &str) -> &[RefLoc] {
        self.link_refs.get(key).map(|v| v.as_slice()).unwrap_or(&[])
    }
    /// Tag references whose tag (no `#`) == `name` exactly, or starts with `name/` when
    /// `include_children`.
    pub fn tag_refs(&self, name: &str, include_children: bool) -> Vec<RefLoc> {
        let mut out: Vec<RefLoc> = self.tag_refs.get(name).cloned().unwrap_or_default();
        if include_children {
            let prefix = format!("{name}/");
            for (k, v) in self.tag_refs.range(prefix.clone()..) {
                if !k.starts_with(&prefix) {
                    break;
                }
                out.extend_from_slice(v);
            }
        }
        out
    }
    /// All distinct tag names used as tag targets (TagDefs) in the vault, sorted.
    pub fn tag_names(&self) -> Vec<&str> {
        self.tag_defs.keys().map(|s| s.as_str()).collect()
    }
    /// Tag targets with exactly this name: (file, index into `doc.tags`).
    pub fn tag_defs(&self, name: &str) -> &[(FileId, u32)] {
        self.tag_defs.get(name).map(|v| v.as_slice()).unwrap_or(&[])
    }
    /// How many references of the same "class" (RefKind, with footnotes counted per file) use
    /// exactly this reference text. Mirrors `main`'s "Unresolved Reference used N times".
    pub fn ref_text_count(&self, kind: crate::model::RefKind, text: &str, file: FileId) -> u32 {
        if kind == RefKind::Footnote {
            return self
                .doc(file)
                .map(|d| {
                    d.references
                        .iter()
                        .filter(|r| r.kind == RefKind::Footnote && r.text == text)
                        .count() as u32
                })
                .unwrap_or(0);
        }
        match kind {
            RefKind::LinkRef => self.linkref_counts.get(text).copied().unwrap_or(0),
            RefKind::Tag => {
                let name = text.strip_prefix('#').unwrap_or(text);
                self.tag_refs.get(name).map(|v| v.len() as u32).unwrap_or(0)
            }
            _ => {
                // link texts are `file`, `file#Heading` or `file#^id`; file parts have no `#`
                let file_part = text.split_once('#').map(|x| x.0).unwrap_or(text);
                self.link_refs_by_key(&link_key(file_part))
                    .iter()
                    .filter(|l| {
                        // Wikilinks and markdown links of the same class (file, heading,
                        // block) count together, as find-references does.
                        self.reference(**l).is_some_and(|r| {
                            link_class(r.kind) == link_class(kind) && r.text == text
                        })
                    })
                    .count() as u32
            }
        }
    }
    /// Distinct link reference texts in the vault with one representative RefLoc each
    /// (first occurrence), for computing unresolved targets.
    ///
    /// "First" = lowest `RefLoc` (FileId, then position). Order of the returned vec is
    /// unspecified. Scans every link reference (O(links in vault)); for the unresolved subset
    /// use the incrementally maintained [`Vault::unresolved_link_texts`].
    pub fn distinct_link_texts(&self) -> Vec<RefLoc> {
        let mut best: HashMap<&str, RefLoc> = HashMap::default();
        for locs in self.link_refs.values() {
            for l in locs {
                let Some(r) = self.reference(*l) else {
                    continue;
                };
                best.entry(r.text.as_str())
                    .and_modify(|b| {
                        if *l < *b {
                            *b = *l
                        }
                    })
                    .or_insert(*l);
            }
        }
        best.into_values().collect()
    }
    /// One representative RefLoc (first occurrence) per distinct link text that does not
    /// resolve (see `is_resolved_name`), sorted by text. This is the
    /// basis of the unresolved targets. Maintained incrementally: link texts are grouped by
    /// link key and only groups touched since the last call are re-checked (in parallel).
    pub fn unresolved_link_texts(&self) -> Vec<RefLoc> {
        use rayon::prelude::*;
        let mut guard = self.unresolved.lock().unwrap_or_else(|e| e.into_inner());
        let u = &mut *guard;
        let check = |g: &mut Group| {
            g.unresolved = g
                .texts
                .iter()
                .filter(|(t, _)| !self.is_resolved_name(t))
                .map(|(_, (_, l))| *l)
                .collect();
        };
        if !u.built {
            u.groups = self
                .link_refs
                .par_iter()
                .map(|(k, _)| {
                    let mut g = Group {
                        texts: self.group_texts(k),
                        unresolved: vec![],
                    };
                    check(&mut g);
                    (k.clone(), g)
                })
                .collect();
            u.built = true;
            u.rescan.clear();
            u.recheck.clear();
        } else {
            let rescan: Vec<String> = u.rescan.drain().collect();
            let rebuilt: Vec<(String, GroupTexts)> = rescan
                .into_par_iter()
                .with_min_len(16)
                .map(|k| {
                    let t = self.group_texts(&k);
                    (k, t)
                })
                .collect();
            for (k, texts) in rebuilt {
                u.recheck.insert(k.clone());
                u.groups.insert(
                    k,
                    Group {
                        texts,
                        unresolved: vec![],
                    },
                );
            }
            let recheck = std::mem::take(&mut u.recheck);
            // (tiny threshold in unit tests so that the randomized tests cover both paths)
            if recheck.len() >= if cfg!(test) { 3 } else { 256 } {
                // Many groups (after editing a large file): check them on rayon threads.
                u.groups
                    .par_iter_mut()
                    .filter(|(k, g)| !g.texts.is_empty() && recheck.contains(*k))
                    .for_each(|(_, g)| check(g));
                for k in &recheck {
                    if u.groups.get(k).is_some_and(|g| g.texts.is_empty()) {
                        u.groups.remove(k);
                    }
                }
            } else {
                for k in recheck {
                    if let Some(g) = u.groups.get_mut(&k) {
                        if g.texts.is_empty() {
                            u.groups.remove(&k);
                        } else {
                            check(g);
                        }
                    }
                }
            }
        }
        let mut out: Vec<(&str, RefLoc)> = u
            .groups
            .values()
            .flat_map(|g| g.unresolved.iter())
            .filter_map(|l| Some((self.reference(*l)?.text.as_str(), *l)))
            .collect();
        // (text, RefLoc) pairs are distinct, so any sort gives the same order.
        out.par_sort_unstable();
        out.into_iter().map(|(_, l)| l).collect()
    }

    fn group_texts(&self, key: &str) -> GroupTexts {
        let mut texts: GroupTexts = HashMap::default();
        for l in self.link_refs_by_key(key) {
            let Some(r) = self.reference(*l) else {
                continue;
            };
            match texts.get_mut(&r.text) {
                Some(e) => {
                    e.0 += 1;
                    if *l < e.1 {
                        e.1 = *l;
                    }
                }
                None => {
                    texts.insert(r.text.clone(), (1, *l));
                }
            }
        }
        texts
    }

    /// True if a link with the text `name` resolves (main 83709466: a link is unresolved only
    /// when no target matches it by the rules go-to-definition uses -- case-insensitive names,
    /// heading slugs, `./` / `../` paths from the linking note; `main` used to compare the raw
    /// text with a case-sensitive set of refname strings). Relative links (resolved from each
    /// linking note's folder) and percent-encoded markdown anchors depend on the link, so such
    /// a text counts as resolved only if every link with it resolves (main lists the text as
    /// unresolved once per folder where it fails; v2 lists it once). A text no link uses is
    /// read as a wikilink without a linking note.
    pub fn is_resolved_name(&self, name: &str) -> bool {
        let (f, h) = match name.split_once('#') {
            Some((f, h)) => (f, Some(h)),
            None => (name, None),
        };
        let per_link = crate::query::is_relative_link(f) || h.is_some_and(|h| h.contains('%'));
        if per_link {
            let mut links = self
                .link_refs_by_key(&link_key(f))
                .iter()
                .filter(|l| self.reference(**l).is_some_and(|r| r.text == name))
                .peekable();
            if links.peek().is_some() {
                return links.all(|l| self.link_loc_resolves(*l));
            }
        }
        let (kind, infile) = match h {
            None => (RefKind::WikiFile, None),
            Some(h) => match h.strip_prefix('^') {
                Some(id) => (RefKind::WikiBlock, Some(id)),
                None => (RefKind::WikiHeading, Some(h)),
            },
        };
        crate::query::link_resolves(self, None, kind, f, infile)
    }

    /// Whether the link reference at `loc` resolves (see [`Vault::is_resolved_name`]).
    fn link_loc_resolves(&self, loc: RefLoc) -> bool {
        let Some(r) = self.reference(loc) else {
            return false;
        };
        let from = self.entry(loc.file).map(|e| e.rel.as_str());
        crate::query::link_resolves(self, from, r.kind, &r.file, r.infile.as_deref())
    }
    pub fn reference(&self, loc: RefLoc) -> Option<&crate::model::Reference> {
        self.doc(loc.file)?.references.get(loc.idx as usize)
    }

    /// Panics if an internal invariant is broken (posting lists sorted and pointing at live
    /// references of the right kind; counts consistent). For tests.
    #[doc(hidden)]
    pub fn check_invariants(&self) {
        for (k, v) in &self.link_refs {
            assert!(
                v.windows(2).all(|w| w[0] < w[1]),
                "link_refs[{k}] not sorted"
            );
            for l in v {
                let r = self.reference(*l).expect("dangling link RefLoc");
                assert!(r.kind.is_link() && link_key(&r.file) == *k);
            }
        }
        for (k, v) in &self.tag_refs {
            assert!(
                v.windows(2).all(|w| w[0] < w[1]),
                "tag_refs[{k}] not sorted"
            );
            for l in v {
                let r = self.reference(*l).expect("dangling tag RefLoc");
                assert!(r.kind == RefKind::Tag && r.text[1..] == **k);
            }
        }
        for (k, v) in &self.tag_defs {
            assert!(
                v.windows(2).all(|w| w[0] < w[1]),
                "tag_defs[{k}] not sorted"
            );
            for (f, i) in v {
                assert_eq!(self.doc(*f).unwrap().tags[*i as usize].name, *k);
            }
        }
        for (k, v) in &self.by_key {
            for f in v {
                assert_eq!(self.entry(*f).unwrap().key, *k);
            }
        }
        for (id, c) in &self.big_contribs {
            let e = self
                .entry(*id)
                .expect("cached contribution of a removed file");
            assert!(index_size(&e.doc) >= PAR_INDEX_MIN);
            assert!(
                *c == Contrib::compute_sorted(&e.path, &e.rel, &e.doc),
                "stale contribution"
            );
        }
        assert_eq!(self.by_path.len(), self.live);
        assert_eq!(self.slots.iter().filter(|s| s.is_some()).count(), self.live);
        assert_eq!(self.slots.len(), self.live + self.free.len());
    }

    /// Index snapshot with every posting list sorted, for consistency tests and debugging.
    #[doc(hidden)]
    pub fn debug_snapshot(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let path_of = |f: &FileId| {
            self.path(*f)
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        };
        let loc = |l: &RefLoc| (path_of(&l.file), l.idx);
        let mut files: Vec<_> = self
            .files()
            .map(|(_, e)| {
                (
                    e.path.display().to_string(),
                    e.rel.clone(),
                    e.key.clone(),
                    e.doc.text.clone(),
                )
            })
            .collect();
        files.sort();
        writeln!(s, "files {files:?}").ok();
        let mut m: Vec<_> = self
            .by_key
            .iter()
            .map(|(k, v)| (k.clone(), sorted(v.iter().map(path_of))))
            .collect();
        m.sort();
        writeln!(s, "by_key {m:?}").ok();
        let mut m: Vec<_> = self
            .by_rel
            .iter()
            .map(|(k, v)| (k.clone(), sorted(v.iter().map(path_of))))
            .collect();
        m.sort();
        writeln!(s, "by_rel {m:?}").ok();
        let mut m: Vec<_> = self
            .link_refs
            .iter()
            .map(|(k, v)| (k.clone(), sorted(v.iter().map(loc))))
            .collect();
        m.sort();
        writeln!(s, "link_refs {m:?}").ok();
        let m: Vec<_> = self
            .tag_refs
            .iter()
            .map(|(k, v)| (k.clone(), sorted(v.iter().map(loc))))
            .collect();
        writeln!(s, "tag_refs {m:?}").ok();
        let m: Vec<_> = self
            .tag_defs
            .iter()
            .map(|(k, v)| (k.clone(), sorted(v.iter().map(|(f, i)| (path_of(f), *i)))))
            .collect();
        writeln!(s, "tag_defs {m:?}").ok();
        let mut m: Vec<_> = self.linkref_counts.iter().collect();
        m.sort();
        writeln!(s, "linkref_counts {m:?}").ok();
        writeln!(s, "len {}", self.len()).ok();
        s
    }
}

fn sorted<T: Ord>(it: impl Iterator<Item = T>) -> Vec<T> {
    let mut v: Vec<T> = it.collect();
    v.sort();
    v
}

#[cfg(test)]
pub(crate) mod tests;

/// Posting-list entries: kept sorted by (file, position) so that a file's entries are one
/// contiguous run (binary-search removal, append-mostly insertion).
trait HasFile: Ord + Copy {
    fn file(&self) -> FileId;
}
impl HasFile for RefLoc {
    fn file(&self) -> FileId {
        self.file
    }
}
impl HasFile for (FileId, u32) {
    fn file(&self) -> FileId {
        self.0
    }
}

/// The range of `id`'s run in the sorted posting list `v` (empty at its insertion point when
/// `id` has no entries).
fn file_run<V: HasFile>(v: &[V], id: FileId) -> std::ops::Range<usize> {
    let lo = v.partition_point(|y| y.file() < id);
    let hi = lo + v[lo..].partition_point(|y| y.file() == id);
    lo..hi
}

/// Posting-list maps (HashMap / BTreeMap of sorted Vec).
trait PostingMap<V> {
    fn list_mut(&mut self, k: &str) -> Option<&mut Vec<V>>;
    fn insert_list(&mut self, k: &str, v: Vec<V>);
    fn remove_list(&mut self, k: &str);
}
impl<V: HasFile, S: BuildHasher> PostingMap<V> for std::collections::HashMap<String, Vec<V>, S> {
    fn list_mut(&mut self, k: &str) -> Option<&mut Vec<V>> {
        self.get_mut(k)
    }
    fn insert_list(&mut self, k: &str, v: Vec<V>) {
        self.insert(k.to_string(), v);
    }
    fn remove_list(&mut self, k: &str) {
        self.remove(k);
    }
}
impl<V: HasFile> PostingMap<V> for BTreeMap<String, Vec<V>> {
    fn list_mut(&mut self, k: &str) -> Option<&mut Vec<V>> {
        self.get_mut(k)
    }
    fn insert_list(&mut self, k: &str, v: Vec<V>) {
        self.insert(k.to_string(), v);
    }
    fn remove_list(&mut self, k: &str) {
        self.remove(k);
    }
}

/// Replace file `id`'s postings in `m`: `old` are the postings it has now, `new` the ones it
/// gets, both sorted by [`sort_postings`]. Each key touched costs one lookup and one splice of
/// the file's (contiguous) run; keys left empty are removed.
fn replace_runs<V: HasFile, M: PostingMap<V>>(
    m: &mut M,
    id: FileId,
    old: &[Posting],
    new: &[Posting],
    mk: impl Fn(u32) -> V,
) {
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        let first = match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a.run_cmp(b).is_le() => a,
            (Some(_), Some(b)) => b,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        while i < old.len() && old[i].same_key(first) {
            i += 1;
        }
        let j0 = j;
        while j < new.len() && new[j].same_key(first) {
            j += 1;
        }
        let k = first.key.as_str();
        let run = new[j0..j].iter().map(|x| mk(x.idx));
        match m.list_mut(k) {
            Some(v) => {
                let r = file_run(v, id);
                v.splice(r, run);
                if v.is_empty() {
                    m.remove_list(k);
                }
            }
            None if j > j0 => m.insert_list(k, run.collect()),
            None => {}
        }
    }
}

/// The posting-list maps of a [`Vault`], moved out so that they can be patched on another
/// thread while the rest of the vault is updated.
struct PostingMaps {
    link_refs: HashMap<String, Vec<RefLoc>>,
    tag_refs: BTreeMap<String, Vec<RefLoc>>,
    tag_defs: BTreeMap<String, Vec<(FileId, u32)>>,
}

impl PostingMaps {
    /// Replace `id`'s postings from `old` (its indexed contribution, if any) with those of
    /// `new` (both sorted by `Contrib::sort_runs`): one splice per key.
    fn replace(&mut self, id: FileId, old: Option<&Contrib>, new: &Contrib) {
        let empty = Contrib::default();
        let old = old.unwrap_or(&empty);
        let par =
            old.link_keys.len() + old.tag_refs.len() + new.link_keys.len() + new.tag_refs.len()
                >= PAR_INDEX_MIN;
        let loc = |idx| RefLoc { file: id, idx };
        let PostingMaps {
            link_refs,
            tag_refs,
            tag_defs,
        } = self;
        join(
            par,
            || replace_runs(link_refs, id, &old.link_keys, &new.link_keys, loc),
            || {
                join(
                    par,
                    || replace_runs(tag_refs, id, &old.tag_refs, &new.tag_refs, loc),
                    || replace_runs(tag_defs, id, &old.tag_defs, &new.tag_defs, |i| (id, i)),
                )
            },
        );
    }
}

/// Drop a contribution; a large one is freed on a rayon thread.
fn drop_big(c: Option<Contrib>) {
    if let Some(c) = c {
        if c.link_keys.len() + c.tag_refs.len() + c.tag_defs.len() >= PAR_INDEX_MIN {
            rayon::spawn(move || drop(c));
        }
    }
}

/// Drop a replaced file entry; a large doc (many small allocations) is freed on a rayon
/// thread so that the caller (holding the vault write lock) need not wait for it.
fn drop_entry(e: Option<FileEntry>) {
    if let Some(e) = e {
        if index_size(&e.doc) >= PAR_INDEX_MIN {
            rayon::spawn(move || drop(e));
        }
    }
}
