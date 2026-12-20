//! Vault discovery and the parallel startup build.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use std::collections::BTreeMap;
use std::hash::BuildHasher;

use rayon::prelude::*;

use super::{
    file_stem, push_link_key, rel_path_of, visit_posting_keys, Contrib, FileEntry, FileId,
    FileKeys, HashMap, RefLoc, Vault,
};
use crate::config::Settings;
use crate::model::{ParseOptions, ParsedDoc};

/// All `.md` files under `root`, skipping hidden entries (`.name`), `logseq` and directories
/// named in `settings.excluded_folders` (by directory name). The root itself is always
/// allowed, even if hidden. Sorted by path.
pub fn discover(root: &Path, settings: &Settings) -> Vec<PathBuf> {
    discover_with(root, &settings.excluded_folders)
}

/// `discover` with an explicit excluded-folder list.
pub fn discover_with(root: &Path, excluded_folders: &[String]) -> Vec<PathBuf> {
    if root.is_dir() {
        let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let out = walk_dir(root, excluded_folders, &Ancestors::Root(&real));
        debug_assert!(out.is_sorted());
        out
    } else {
        let mut out = discover_walkdir(root, excluded_folders);
        out.sort_unstable();
        out
    }
}

/// Real (canonical) paths of the directories being walked, innermost first: a symlinked
/// directory whose target is one of them would loop and is skipped (as `walkdir` reports a
/// loop with `follow_links`).
enum Ancestors<'a> {
    Root(&'a Path),
    Dir(&'a Path, &'a Ancestors<'a>),
}

impl Ancestors<'_> {
    fn real(&self) -> &Path {
        match self {
            Ancestors::Root(p) | Ancestors::Dir(p, _) => p,
        }
    }

    fn contains(&self, real: &Path) -> bool {
        match self {
            Ancestors::Root(p) => *p == real,
            Ancestors::Dir(p, up) => *p == real || up.contains(real),
        }
    }
}

/// Parallel directory walk (one rayon task per directory), same rules as
/// [`discover_walkdir`]: symlinks are followed like main does since #522 (a symlinked
/// directory is walked unless it points back at a directory being walked; a broken link is
/// skipped), and an entry whose type cannot be read is skipped.
///
/// The result is already in `Path` order (sorting 50k `PathBuf`s, compared component by
/// component, took longer than the walk): every directory's entries are sorted by name, and a
/// subdirectory's files take that directory's place. All paths are `dir.join(name)` with
/// plain names, so this is exactly the component-wise order.
fn walk_dir(dir: &Path, excluded_folders: &[String], up: &Ancestors) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // (name, is_dir, real path of a symlinked directory)
    let mut entries: Vec<(std::ffi::OsString, bool, Option<PathBuf>)> = Vec::new();
    for e in rd.flatten() {
        let Ok(mut ft) = e.file_type() else {
            continue;
        };
        let mut link_target = None;
        if ft.is_symlink() {
            // Follow the link (#522); a broken link is skipped.
            let Ok(meta) = std::fs::metadata(e.path()) else {
                continue;
            };
            ft = meta.file_type();
            if ft.is_dir() {
                let Ok(real) = std::fs::canonicalize(e.path()) else {
                    continue;
                };
                if up.contains(&real) {
                    continue;
                }
                link_target = Some(real);
            }
        }
        let name = e.file_name();
        if let Some(n) = name.to_str() {
            if ft.is_dir() && excluded_folders.iter().any(|x| x == n) {
                continue;
            }
            if n.starts_with('.') || n == "logseq" {
                continue;
            }
        }
        if ft.is_dir() {
            entries.push((name, true, link_target));
        } else if Path::new(&name).extension().and_then(|x| x.to_str()) == Some("md") {
            entries.push((name, false, None));
        }
    }
    entries.sort_unstable();
    let mut subs: Vec<Vec<PathBuf>> = entries
        .par_iter()
        .filter(|e| e.1)
        .map(|(name, _, link_target)| {
            let real = link_target.clone().unwrap_or_else(|| up.real().join(name));
            walk_dir(
                &dir.join(name),
                excluded_folders,
                &Ancestors::Dir(&real, up),
            )
        })
        .collect::<Vec<_>>();
    let mut out = Vec::with_capacity(entries.len() + subs.iter().map(|s| s.len()).sum::<usize>());
    let mut subs = subs.drain(..);
    for (name, is_dir, _) in entries {
        if is_dir {
            out.extend(subs.next().expect("one walk per directory"));
        } else {
            out.push(dir.join(name));
        }
    }
    out
}

/// Serial `walkdir` discovery (the reference rules; used when `root` is not a directory).
/// Unsorted.
fn discover_walkdir(root: &Path, excluded_folders: &[String]) -> Vec<PathBuf> {
    // Follow symlinked folders (#522); walkdir reports symlink loops (and broken links) as
    // errors, which `flatten` skips.
    walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| {
            if e.path() == root {
                return true;
            }
            let Some(name) = e.file_name().to_str() else {
                return true;
            };
            if e.file_type().is_dir() && excluded_folders.iter().any(|x| x == name) {
                return false;
            }
            !(name.starts_with('.') || name == "logseq")
        })
        .flatten()
        .filter(|e| {
            !e.file_type().is_dir() && e.path().extension().and_then(|x| x.to_str()) == Some("md")
        })
        .map(|e| e.into_path())
        .collect()
}

pub(crate) struct Loaded {
    path: PathBuf,
    rel: String,
    doc: Arc<ParsedDoc>,
    mtime: SystemTime,
    keys: FileKeys,
}

impl Loaded {
    /// A loaded file from an already parsed doc (tests).
    #[cfg(test)]
    pub(crate) fn new(root: &Path, path: PathBuf, doc: ParsedDoc, mtime: SystemTime) -> Loaded {
        let rel = rel_path_of(root, &path).unwrap_or_else(|| file_stem(&path));
        let keys = FileKeys::compute(&path, &rel, &doc);
        Loaded {
            path,
            rel,
            doc: Arc::new(doc),
            mtime,
            keys,
        }
    }
}

/// The serial `walkdir` discovery, sorted (tests: reference for the parallel walk).
#[cfg(test)]
pub(crate) fn discover_reference(root: &Path, excluded_folders: &[String]) -> Vec<PathBuf> {
    let mut out = discover_walkdir(root, excluded_folders);
    out.sort_unstable();
    out
}

fn load(root: &Path, opts: &ParseOptions, path: PathBuf) -> Option<Loaded> {
    let mut f = std::fs::File::open(&path).ok()?;
    let meta = f.metadata().ok();
    let mut text = String::with_capacity(meta.as_ref().map(|m| m.len() as usize + 1).unwrap_or(0));
    f.read_to_string(&mut text).ok()?;
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let doc = crate::parse::parse(&text, &file_stem(&path), opts);
    let rel = rel_path_of(root, &path).unwrap_or_else(|| file_stem(&path));
    let keys = FileKeys::compute(&path, &rel, &doc);
    Some(Loaded {
        path,
        rel,
        doc: Arc::new(doc),
        mtime,
        keys,
    })
}

pub(super) fn build_from_paths(
    root: &Path,
    opts: ParseOptions,
    paths: Vec<PathBuf>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vault {
    let total = paths.len();
    let loaded = load_all(root, opts, paths, progress);
    let v = assemble(root, opts, loaded);
    progress(total, total);
    v
}

/// Parallel phase: read + parse + per-file keys, one rayon task per file. Result `i` belongs to
/// `paths[i]`.
///
/// Files much larger than average are started first, each as its own task, so that a few
/// huge notes do not end up at the tail of some thread's queue and stretch the phase.
pub(crate) fn load_all(
    root: &Path,
    opts: ParseOptions,
    paths: Vec<PathBuf>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<Option<Loaded>> {
    let total = paths.len();
    let step = (total / 50).max(1);
    let done = AtomicUsize::new(0);
    progress(0, total);
    let tick = || {
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(step) && n != total {
            progress(n, total);
        }
    };
    let sizes: Vec<u64> = paths
        .par_iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .collect();
    let sum: u64 = sizes.iter().sum();
    let big_from = (sum / (rayon::current_num_threads() as u64 * 8).max(1)).max(256 * 1024);
    let mut big: Vec<usize> = (0..total).filter(|&i| sizes[i] >= big_from).collect();
    big.sort_by_key(|&i| std::cmp::Reverse(sizes[i]));
    let is_big = |i: usize| sizes[i] >= big_from;

    let big_out: std::sync::Mutex<Vec<(usize, Option<Loaded>)>> = Default::default();
    let mut out: Vec<Option<Loaded>> = Vec::new();
    rayon::scope(|s| {
        for &i in &big {
            let (paths, big_out, opts, tick) = (&paths, &big_out, &opts, &tick);
            s.spawn(move |_| {
                let r = load(root, opts, paths[i].clone());
                tick();
                big_out
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((i, r));
            });
        }
        out = paths
            .par_iter()
            .enumerate()
            .map(|(i, p)| {
                if is_big(i) {
                    return None;
                }
                let r = load(root, &opts, p.clone());
                tick();
                r
            })
            .collect();
    });
    for (i, r) in big_out.into_inner().unwrap_or_else(|e| e.into_inner()) {
        out[i] = r;
    }
    out
}

/// Merge per-file results into a fresh vault. File ids follow the order of `loaded` (skipping
/// `None`), exactly as inserting the files one by one would assign them, and the result is the
/// same index as [`assemble_serial`]. Three independent parts run in parallel: `by_path`; the
/// other per-file maps (`by_key`, `by_rel`, ...; one entry per file, filled serially); and the
/// posting maps (one entry per reference) via a parallel group-by, [`par_group`].
pub(crate) fn assemble(root: &Path, opts: ParseOptions, loaded: Vec<Option<Loaded>>) -> Vault {
    let loaded: Vec<Loaded> = loaded.into_iter().flatten().collect();
    let n = loaded.len();
    if n >= u32::MAX as usize {
        return assemble_serial(root, opts, loaded);
    }
    let mut paths = Vec::with_capacity(n);
    let mut rest = Vec::with_capacity(n);
    let mut keys = Vec::with_capacity(n);
    for l in loaded {
        paths.push(l.path);
        rest.push((l.rel, l.mtime, l.doc));
        keys.push(l.keys);
    }
    let docs: Vec<&ParsedDoc> = rest.iter().map(|r| &*r.2).collect();
    let ref_loc = |file: FileId, idx: u32| RefLoc { file, idx };
    let mut vault = Vault::new(root, opts);
    let v = &mut vault;
    let ((by_path, entry_keys), (links, (tag_refs, tag_defs))) = rayon::join(
        || {
            rayon::join(
                || {
                    let mut m: HashMap<PathBuf, FileId> =
                        HashMap::with_capacity_and_hasher(n, Default::default());
                    for (i, p) in paths.iter().enumerate() {
                        m.insert(p.clone(), FileId(i as u32));
                    }
                    m
                },
                || {
                    v.by_key.reserve(n);
                    v.by_rel.reserve(n);
                    let mut entry_keys = Vec::with_capacity(n);
                    for (i, k) in keys.into_iter().enumerate() {
                        let id = FileId(i as u32);
                        for o in k.odd_keys {
                            *v.odd_groups.entry(o).or_default() += 1;
                        }
                        entry_keys.push(k.key.clone());
                        v.by_key.entry(k.key).or_default().push(id);
                        v.by_rel.entry(k.rel_lower).or_default().push(id);
                        for t in k.linkref_texts {
                            *v.linkref_counts.entry(t).or_default() += 1;
                        }
                    }
                    entry_keys
                },
            )
        },
        || {
            rayon::join(
                || {
                    into_hash_map(par_group(&docs, ref_loc, |doc, e| {
                        visit_posting_keys(
                            doc,
                            |f, i| e.push_with(i, |a| push_link_key(a, f)),
                            |_, _| {},
                            |_, _| {},
                        )
                    }))
                },
                || {
                    rayon::join(
                        || {
                            into_btree(par_group(&docs, ref_loc, |doc, e| {
                                visit_posting_keys(doc, |_, _| {}, |t, i| e.push(t, i), |_, _| {})
                            }))
                        },
                        || {
                            into_btree(par_group(
                                &docs,
                                |f, i| (f, i),
                                |doc, e| {
                                    visit_posting_keys(
                                        doc,
                                        |_, _| {},
                                        |_, _| {},
                                        |t, i| e.push(t, i),
                                    )
                                },
                            ))
                        },
                    )
                },
            )
        },
    );
    drop(docs);
    if by_path.len() != n {
        // Duplicate paths (a later one replaces an earlier one): keep one-by-one semantics.
        let loaded = paths
            .into_iter()
            .zip(rest)
            .map(|(path, (rel, mtime, doc))| Loaded {
                keys: FileKeys::default(),
                path,
                rel,
                mtime,
                doc,
            })
            .collect();
        return assemble_serial(root, opts, loaded);
    }
    vault.by_path = by_path;
    vault.slots.reserve_exact(n);
    for ((path, (rel, mtime, doc)), key) in paths.into_iter().zip(rest).zip(entry_keys) {
        vault.slots.push(Some(FileEntry {
            path,
            rel,
            key,
            mtime,
            doc,
        }));
    }
    vault.live = n;
    vault.generation = n as u64;
    vault.link_refs = links;
    vault.tag_refs = tag_refs;
    vault.tag_defs = tag_defs;
    vault.mark_all_dirty();
    vault
}

/// Serial merge: insert the files one by one (the incremental code path). `Loaded::keys` is
/// not used (each file's contribution is recomputed).
pub(crate) fn assemble_serial(root: &Path, opts: ParseOptions, loaded: Vec<Loaded>) -> Vault {
    let total = loaded.len();
    let mut vault = Vault::new(root, opts);
    vault.slots.reserve(total);
    vault.by_path.reserve(total);
    vault.by_key.reserve(total);
    vault.by_rel.reserve(total);
    vault.bulk = true;
    for l in loaded {
        let contrib = Contrib::compute(&l.path, &l.rel, &l.doc);
        vault.insert_with_contrib(l.path, l.rel, l.doc, l.mtime, contrib);
    }
    vault.bulk = false;
    vault.mark_all_dirty();
    vault
}

const SHARDS: usize = 64;

/// Key shard: bits 32.. of the Fx hash, independent of the bits hashbrown uses inside each
/// shard map (low bits for the bucket, top 7 bits for the control byte).
fn shard_of(k: &str) -> usize {
    (rustc_hash::FxBuildHasher.hash_one(k) >> 32) as usize % SHARDS
}

/// One posting of a chunk: key bytes `arena[start..start + len]`, file, position.
struct Pending {
    start: u32,
    len: u32,
    file: FileId,
    idx: u32,
}

/// Collects the keys of one chunk of files: key text goes into one arena string (so no
/// per-posting allocation), postings into one bucket per key shard.
struct Emitter {
    arena: String,
    buckets: Vec<Vec<Pending>>,
    file: FileId,
}

impl Emitter {
    fn push(&mut self, key: &str, idx: u32) {
        self.push_with(idx, |a| a.push_str(key));
    }
    /// Append a posting whose key `write` appends to the arena.
    fn push_with(&mut self, idx: u32, write: impl FnOnce(&mut String)) {
        let start = self.arena.len();
        write(&mut self.arena);
        let key = &self.arena[start..];
        let p = Pending {
            start: start as u32,
            len: key.len() as u32,
            file: self.file,
            idx,
        };
        self.buckets[shard_of(key)].push(p);
    }
}

/// Parallel group-by over the posting keys of `docs` (file id = position in `docs`): `visit`
/// emits each doc's `(key, idx)` pairs in posting order. Returns one map per key shard with
/// every key's postings `mk(file, idx)`, ordered by file, then by emit order within the file
/// -- the same sorted lists that one-by-one `sorted_insert`s produce.
///
/// Pass 1 splits the files into chunks and buckets each chunk's postings by key shard, with
/// the key text in a per-chunk arena; pass 2 builds each shard's map from its buckets, chunk
/// by chunk, allocating one `String` per distinct key. Both passes run on rayon.
fn par_group<V: Send>(
    docs: &[&ParsedDoc],
    mk: impl Fn(FileId, u32) -> V + Sync,
    visit: impl Fn(&ParsedDoc, &mut Emitter) + Sync,
) -> Vec<HashMap<String, Vec<V>>> {
    let chunk = docs
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(32);
    let chunks: Vec<(String, Vec<Vec<Pending>>)> = docs
        .par_chunks(chunk)
        .enumerate()
        .map(|(ci, files)| {
            let mut e = Emitter {
                arena: String::new(),
                buckets: (0..SHARDS).map(|_| Vec::new()).collect(),
                file: FileId(0),
            };
            for (j, doc) in files.iter().enumerate() {
                e.file = FileId((ci * chunk + j) as u32);
                visit(doc, &mut e);
            }
            assert!(e.arena.len() <= u32::MAX as usize, "key arena over 4 GiB");
            (e.arena, e.buckets)
        })
        .collect();
    // Transpose to [shard][chunk] (moves Vec headers only).
    let mut arenas = Vec::with_capacity(chunks.len());
    let mut by_shard: Vec<Vec<Vec<Pending>>> = (0..SHARDS)
        .map(|_| Vec::with_capacity(chunks.len()))
        .collect();
    for (arena, buckets) in chunks {
        arenas.push(arena);
        for (s, b) in buckets.into_iter().enumerate() {
            by_shard[s].push(b);
        }
    }
    let arenas = &arenas;
    by_shard
        .into_par_iter()
        .map(|parts| {
            let mut m: HashMap<String, Vec<V>> = HashMap::default();
            for (part, arena) in parts.into_iter().zip(arenas) {
                for p in part {
                    let key = &arena[p.start as usize..(p.start + p.len) as usize];
                    let v = mk(p.file, p.idx);
                    match m.get_mut(key) {
                        Some(list) => list.push(v),
                        None => {
                            m.insert(key.to_owned(), vec![v]);
                        }
                    }
                }
            }
            m
        })
        .collect()
}

fn into_hash_map<V>(shards: Vec<HashMap<String, V>>) -> HashMap<String, V> {
    let total = shards.iter().map(|m| m.len()).sum();
    let mut out: HashMap<String, V> = HashMap::with_capacity_and_hasher(total, Default::default());
    for m in shards {
        out.extend(m);
    }
    out
}

fn into_btree<V: Send>(shards: Vec<HashMap<String, V>>) -> BTreeMap<String, V> {
    let mut all: Vec<(String, V)> = shards.into_iter().flatten().collect();
    all.par_sort_unstable_by(|a, b| a.0.cmp(&b.0));
    // Sorted, distinct keys: `from_iter` bulk-builds the tree.
    all.into_iter().collect()
}
