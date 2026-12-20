//! Tag completion (`main`'s tag_completer.rs).

use std::sync::{Arc, LazyLock};

use rayon::prelude::*;
use regex::Regex;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    Documentation, Position, Range, TextEdit,
};

use super::matcher::{fuzzy_match, score_sort_text};
use super::{cache, char_col, Cx, MAX_ITEMS};
use crate::index::{FileId, Vault};
use crate::query::Target;
use crate::text::range_contains;

static PARTIAL_TAG_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\#(?<text>[a-zA-Z0-9/_-]*)").unwrap());

pub(super) fn complete(cx: &Cx) -> Option<Vec<CompletionItem>> {
    if !cx.ctx.settings.tags_in_codeblocks && cx.in_code() {
        return None;
    }
    // The cursor sits after the char it looks at: `#tag|` is column 4, the tag ends at 3.
    // (`main` underflowed at column 0.)
    let preceding = cx.character.checked_sub(1)?;
    let line = cx.line_str;
    let (full_range, inputted) = PARTIAL_TAG_REGEX.captures_iter(line).find_map(|caps| {
        let full = caps.get(0)?;
        let text = caps.name("text")?;
        let (start, end) = (char_col(line, full.start()), char_col(line, full.end()));
        (preceding >= start && preceding < end).then(|| ((start, end), text.as_str().to_string()))
    })?;

    let vault = cx.ctx.vault;
    let snap = tag_snapshot(vault);
    let pos = cx.position();
    // The tag being typed (only in the current file; `main` compared positions across every
    // file) is not a candidate.
    let excluded: Vec<u32> = cx
        .doc
        .tags
        .iter()
        .enumerate()
        .filter(|(_, t)| range_contains(&t.range, pos))
        .map(|(i, _)| i as u32)
        .collect();
    let is_excluded = |f: FileId, i: u32| f == cx.file && excluded.contains(&i);

    // Distinct names in first-occurrence order.
    let mut firsts: Vec<(u32, u32, FileId, &str)> = snap
        .firsts
        .iter()
        .map(|t| (t.rank, t.idx, t.file, t.name.as_str()))
        .collect();
    if firsts.iter().any(|t| is_excluded(t.2, t.1)) {
        let ranks = cache::synced(vault).ranks();
        firsts = firsts
            .into_iter()
            .filter_map(|t| {
                if !is_excluded(t.2, t.1) {
                    return Some(t);
                }
                // The next occurrence of this name, if any.
                vault
                    .tag_defs(t.3)
                    .iter()
                    .filter(|(f, i)| !is_excluded(*f, *i))
                    .filter_map(|&(f, i)| Some((*ranks.get(f.0 as usize)?, i, f, t.3)))
                    .filter(|t| t.0 != u32::MAX)
                    .min()
            })
            .collect();
        firsts.sort_unstable();
    }
    let tags: Vec<(Target, &str)> = firsts
        .into_iter()
        .map(|(_, i, f, name)| (Target::Tag(f, i as usize), name))
        .collect();

    let matched = fuzzy_match(&inputted, tags, |t| t.1, &cx.ctx.settings.case_matching);

    // Items (previews list backlinks: thousands of references for a popular tag) in parallel.
    let mut matched = matched;
    matched.truncate(MAX_ITEMS);
    let items = matched
        .into_par_iter()
        .map(|((target, name), score)| {
            // = `query::references_to(vault, &target).len()`, without sorting the references.
            let num_references = vault.tag_refs(name, true).len();
            CompletionItem {
                label: name.to_string(),
                kind: Some(CompletionItemKind::KEYWORD),
                filter_text: Some(format!("#{name}")),
                documentation: super::super::ui::preview_target(cx.ctx, &target)
                    .map(Documentation::MarkupContent),
                label_details: Some(CompletionItemLabelDetails {
                    detail: Some(match num_references {
                        1 => "1 reference".to_string(),
                        n => format!("{n} references"),
                    }),
                    description: None,
                }),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    new_text: format!("#{name}"),
                    range: Range {
                        start: Position::new(cx.line, full_range.0),
                        end: Position::new(cx.line, full_range.1),
                    },
                })),
                sort_text: Some(score_sort_text(score)),
                ..Default::default()
            }
        })
        .collect();
    Some(items)
}

/// The first occurrence of a tag name (in `all_targets` order: files in path order, then
/// position in the file).
#[derive(Clone)]
pub(super) struct TagFirst {
    rank: u32,
    idx: u32,
    file: FileId,
    name: String,
}

/// Every distinct tag name of the vault at its first occurrence, in that order.
pub(super) struct TagSnap {
    firsts: Vec<TagFirst>,
}

fn tag_snapshot(vault: &Vault) -> Arc<TagSnap> {
    let mut st = cache::synced(vault);
    if let Some(snap) = &st.tags {
        if st.tags_dirty.is_empty() {
            return snap.clone();
        }
    }
    let ranks = st.ranks();
    let first = |name: &str| -> Option<TagFirst> {
        let (rank, idx, file) = vault
            .tag_defs(name)
            .iter()
            .filter_map(|&(f, i)| Some((*ranks.get(f.0 as usize)?, i, f)))
            .filter(|t| t.0 != u32::MAX)
            .min()?;
        Some(TagFirst {
            rank,
            idx,
            file,
            name: name.to_string(),
        })
    };
    let mut firsts: Vec<TagFirst> = match &st.tags {
        // Only the names of edited files can have moved.
        Some(snap) => {
            let dirty = &st.tags_dirty;
            let mut v: Vec<TagFirst> = snap
                .firsts
                .iter()
                .filter(|t| !dirty.contains(&t.name))
                .cloned()
                .collect();
            v.extend(dirty.iter().filter_map(|n| first(n)));
            v
        }
        None => vault
            .tag_names()
            .par_iter()
            .filter_map(|name| first(name))
            .collect(),
    };
    firsts.sort_unstable_by_key(|t| (t.rank, t.idx));
    let snap = Arc::new(TagSnap { firsts });
    st.tags = Some(snap.clone());
    st.tags_dirty.clear();
    snap
}
