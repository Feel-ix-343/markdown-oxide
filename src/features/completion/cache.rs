//! Completion caches, kept in sync with the vault per file.
//!
//! Link and tag completion rank every target of the vault on every keystroke. Rebuilding the
//! candidate list (match strings, daily-note detection, tag first occurrences) per request cost
//! tens of ms on a 10k-note vault, and keying it on the vault generation would rebuild all of
//! it after every edit -- and "type a char, then complete" is the common flow. So the cache
//! mirrors the vault's files instead: one slot per `FileId` holding the file's doc `Arc` and
//! path. A request re-checks every slot (pointer + path compare, ~0.1 ms at 10k files, ~1 ms
//! at 50k) and, for an edited file, compares the old and new doc on what the caches depend on:
//!
//! - link inputs unchanged (links, headings, block ids, aliases; typing plain text or a tag,
//!   or an unclosed `[[a`): the link candidates are kept as they are;
//! - only links changed (autopaired `[[..]]` while typing): the file's candidates are
//!   rebuilt and the unresolved targets are recomputed for the link keys the file touches;
//! - headings, block ids or paths changed (link resolution changed): the unresolved targets
//!   are recomputed from the index;
//! - tag names changed: the first occurrences of those names are recomputed.
//!
//! The cache holds the docs it was built from, so a doc pointer can't be reused while cached:
//! equal pointers mean the same doc. Everything cached is a pure function of the set of
//! (`FileId`, path, doc) plus the settings it is keyed on, so it is exact for any vault,
//! including after the startup swap to a freshly built vault.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use super::link::{FileCands, LinkKey, LinkSnap, UnresolvedCand};
use super::tag::TagSnap;
use crate::index::{link_key, FileId, Vault};
use crate::model::{ParsedDoc, RefKind};

pub(super) struct FileSlot {
    pub doc: Arc<ParsedDoc>,
    pub path: PathBuf,
    /// Link candidates of this file (built lazily; valid for `State::link_key`).
    pub link: Option<Arc<FileCands>>,
}

#[derive(Default)]
pub(super) struct State {
    /// Indexed by `FileId`.
    pub slots: Vec<Option<FileSlot>>,
    live: usize,
    /// Live files in path order (`all_targets` order).
    pub order: Arc<Vec<FileId>>,
    /// Settings / date the per-file link candidates were built for.
    pub link_key: Option<LinkKey>,
    /// The unresolved candidates of the last link snapshot (sorted by text), reused entry by
    /// entry by the next one.
    pub unresolved: Option<Arc<Vec<UnresolvedCand>>>,
    /// Link keys whose unresolved texts may have changed since `unresolved` was built (the
    /// keys of the links of edited files, before and after the edit); None: anything may
    /// have changed (a path, heading or block id changed: link resolution itself changed).
    pub unresolved_dirty: Option<rustc_hash::FxHashSet<String>>,
    pub link: Option<Arc<LinkSnap>>,
    pub tags: Option<Arc<TagSnap>>,
    /// Tag names whose first occurrence may have moved since `tags` was built (the tags of
    /// edited files, before and after the edit).
    pub tags_dirty: HashSet<String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

/// The cache, synced with `vault`.
pub(super) fn synced(vault: &Vault) -> MutexGuard<'static, State> {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.sync(vault);
    st
}

/// Drop everything cached (tests: a from-scratch reference result).
#[cfg(test)]
pub(super) fn reset() {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = State::default();
}

impl State {
    fn sync(&mut self, vault: &Vault) {
        let mut link_changed = false;
        let mut paths_changed = false;
        let mut seen = 0usize;
        for (id, e) in vault.files() {
            seen += 1;
            let i = id.0 as usize;
            if self.slots.len() <= i {
                self.slots.resize_with(i + 1, || None);
            }
            let mut link = None;
            match self.slots[i].take() {
                Some(s)
                    if Arc::ptr_eq(&s.doc, &e.doc) && s.path.as_os_str() == e.path.as_os_str() =>
                {
                    self.slots[i] = Some(s);
                    continue;
                }
                // Same file, new text: keep what the edit didn't touch.
                Some(s) if s.path.as_os_str() == e.path.as_os_str() => {
                    if link_inputs_eq(&s.doc, &e.doc) {
                        link = s.link;
                    } else {
                        link_changed = true;
                        if !resolution_inputs_eq(&s.doc, &e.doc) {
                            self.unresolved_dirty = None;
                        } else if let Some(keys) = &mut self.unresolved_dirty {
                            for d in [&s.doc, &e.doc] {
                                for r in d.references.iter().filter(|r| r.kind.is_link()) {
                                    keys.insert(link_key(&r.file));
                                }
                            }
                        }
                    }
                    if !tag_inputs_eq(&s.doc, &e.doc) {
                        for t in s.doc.tags.iter().chain(&e.doc.tags) {
                            self.tags_dirty.insert(t.name.clone());
                        }
                    }
                }
                Some(_) => paths_changed = true,
                None => {
                    paths_changed = true;
                    self.live += 1;
                }
            }
            self.slots[i] = Some(FileSlot {
                doc: e.doc.clone(),
                path: e.path.clone(),
                link,
            });
        }
        if seen != self.live {
            // Removed files.
            for (i, s) in self.slots.iter_mut().enumerate() {
                if s.is_some() && vault.entry(FileId(i as u32)).is_none() {
                    *s = None;
                    self.live -= 1;
                    paths_changed = true;
                }
            }
        }
        if paths_changed {
            let mut files: Vec<(&std::path::Path, FileId)> = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| Some((s.as_ref()?.path.as_path(), FileId(i as u32))))
                .collect();
            files.sort_unstable();
            self.order = Arc::new(files.into_iter().map(|(_, f)| f).collect());
        }
        if paths_changed || link_changed {
            self.link = None;
        }
        if paths_changed {
            self.unresolved_dirty = None;
        }
        if paths_changed {
            self.tags = None;
        }
        if self.tags.is_none() {
            self.tags_dirty.clear();
        }
    }

    /// Rank of each file in path order, indexed by `FileId` (`u32::MAX`: no such file).
    pub fn ranks(&self) -> Vec<u32> {
        let mut rank = vec![u32::MAX; self.slots.len()];
        for (r, f) in self.order.iter().enumerate() {
            rank[f.0 as usize] = r as u32;
        }
        rank
    }
}

/// Do two versions of a file give the same link candidates and the same unresolved targets?
/// They depend on the file's path (checked by the caller) and on: link references (their
/// texts are the unresolved candidates; first occurrences decide the target fields), heading
/// texts and block ids (link resolution and candidates), aliases (candidates).
fn link_inputs_eq(a: &ParsedDoc, b: &ParsedDoc) -> bool {
    fn links(d: &ParsedDoc) -> impl Iterator<Item = (RefKind, &str, &str, Option<&str>)> {
        d.references.iter().filter(|r| r.kind.is_link()).map(|r| {
            (
                r.kind,
                r.text.as_str(),
                r.file.as_str(),
                r.infile.as_deref(),
            )
        })
    }
    fn aliases(d: &ParsedDoc) -> &[String] {
        d.metadata.as_ref().map_or(&[], |m| m.aliases.as_slice())
    }
    resolution_inputs_eq(a, b) && aliases(a) == aliases(b) && links(a).eq(links(b))
}

/// Do two versions of a file resolve links the same way? (`Vault::is_resolved_name` looks at
/// a file's path, heading texts and block ids.)
fn resolution_inputs_eq(a: &ParsedDoc, b: &ParsedDoc) -> bool {
    a.headings.len() == b.headings.len()
        && a.headings
            .iter()
            .zip(&b.headings)
            .all(|(x, y)| x.text == y.text)
        && a.block_ids.len() == b.block_ids.len()
        && a.block_ids
            .iter()
            .zip(&b.block_ids)
            .all(|(x, y)| x.index == y.index)
}

/// Same tag names in the same order (tag first occurrences are (file, index into `tags`)).
fn tag_inputs_eq(a: &ParsedDoc, b: &ParsedDoc) -> bool {
    a.tags.len() == b.tags.len() && a.tags.iter().zip(&b.tags).all(|(x, y)| x.name == y.name)
}
