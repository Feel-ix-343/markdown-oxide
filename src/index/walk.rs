//! Vault discovery and the parallel startup build.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use rayon::prelude::*;

use super::{file_stem, rel_path_of, Contrib, Vault};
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
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(root)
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
        .collect();
    out.sort_unstable();
    out
}

pub(crate) struct Loaded {
    path: PathBuf,
    rel: String,
    doc: Arc<ParsedDoc>,
    mtime: SystemTime,
    contrib: Contrib,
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
    let contrib = Contrib::compute(&path, &rel, &doc);
    Some(Loaded {
        path,
        rel,
        doc: Arc::new(doc),
        mtime,
        contrib,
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

/// Parallel phase: read + parse + per-file index keys, one rayon task per file.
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
    paths
        .into_par_iter()
        .map(|p| {
            let r = load(root, &opts, p);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(step) && n != total {
                progress(n, total);
            }
            r
        })
        .collect()
}

/// Serial phase: merge per-file results into a fresh vault.
pub(crate) fn assemble(root: &Path, opts: ParseOptions, loaded: Vec<Option<Loaded>>) -> Vault {
    let total = loaded.len();
    let mut vault = Vault::new(root, opts);
    vault.slots.reserve(total);
    vault.by_path.reserve(total);
    vault.by_key.reserve(total);
    vault.by_rel.reserve(total);
    vault.bulk = true;
    for l in loaded.into_iter().flatten() {
        vault.insert_with_contrib(l.path, l.rel, l.doc, l.mtime, l.contrib);
    }
    vault.bulk = false;
    vault.mark_all_dirty();
    vault
}
