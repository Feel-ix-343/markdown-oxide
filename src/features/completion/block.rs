//! Unindexed block completion (`main`'s unindexed_block_completer.rs): a link whose typed
//! text starts with a space (`[[ some text`, `[](  some text`) fuzzy-matches every non-empty
//! line of the vault. Picking a line without a block id inserts `   ^<id>` at its end via the
//! `apply_edits` command.

use std::collections::HashMap;

use nanoid::nanoid;
use nucleo_matcher::Utf32Str;
use rayon::prelude::*;
use tower_lsp::lsp_types::{
    Command, CompletionItem, CompletionItemKind, CompletionItemLabelDetails, Documentation,
    InsertTextFormat, MarkupContent, MarkupKind, Position, Range, TextEdit, Url, WorkspaceEdit,
};

use super::link::LinkCompleter;
use super::matcher::{self, score_sort_text, TopK};
use super::{Cx, MAX_ITEMS};
use crate::index::{FileEntry, FileId};
use crate::query::Target;

const ID_ALPHABET: [char; 16] = [
    'a', 'b', 'c', 'd', 'e', 'f', 'g', '1', '2', '3', '4', '5', '6', '7', '8', '9',
];

/// One non-empty line (`main`'s `Block`).
struct BlockLine<'v> {
    file: FileId,
    line: u32,
    /// The line, trimmed.
    text: &'v str,
}

/// Returns None when the typed text doesn't start with a space (the completer doesn't
/// construct and dispatch moves on).
pub(super) fn complete(cx: &Cx, lc: &LinkCompleter) -> Option<Vec<CompletionItem>> {
    let entered = lc.entered_refname();
    if !entered.starts_with(' ') {
        return None;
    }
    let new_id = nanoid!(5, &ID_ALPHABET);

    let vault = cx.ctx.vault;
    let files: Vec<(FileId, &FileEntry)> = vault.files().collect();
    let pos = cx.position();
    // The candidates: every non-empty line, trimmed, files in vault order, except the block
    // under the cursor (line `pos.line`, columns 0..=len). Index: (file << 32) | line.
    let lines = |fi: usize| {
        let (file, entry) = files[fi];
        let current = file == cx.file;
        entry
            .doc
            .text
            .split_inclusive('\n')
            .enumerate()
            .filter_map(move |(i, raw)| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return None;
                }
                if current && i as u32 == pos.line && pos.character as usize <= raw.chars().count()
                {
                    return None;
                }
                Some((((fi as u64) << 32) | i as u64, trimmed))
            })
    };

    // `main`'s fuzzy_match(..).take(20) (score, then line text) without collecting every line.
    // No atoms: every line matches with score 0 (then ordered by text).
    let pattern = matcher::pattern(&entered, &cx.ctx.settings.case_matching);
    let top: Vec<(u32, u64)> = (0..files.len())
        .into_par_iter()
        .fold(
            || TopK::new(MAX_ITEMS),
            |mut top, fi| {
                matcher::with_matcher(|m, buf| {
                    for (idx, text) in lines(fi) {
                        let score = match &pattern {
                            Some(p) => match p.score(Utf32Str::new(text, buf), m) {
                                Some(score) => score,
                                None => continue,
                            },
                            None => 0,
                        };
                        if top.wants(score) {
                            top.push(score, text, idx);
                        }
                    }
                });
                top
            },
        )
        .reduce(|| TopK::new(MAX_ITEMS), TopK::merge)
        .into_sorted();
    let matched = top.into_par_iter().filter_map(|(score, idx)| {
        let (fi, line) = ((idx >> 32) as usize, (idx & 0xffff_ffff) as usize);
        let (file, entry) = files[fi];
        let text = entry.doc.text.split_inclusive('\n').nth(line)?.trim();
        Some((
            BlockLine {
                file,
                line: line as u32,
                text,
            },
            score,
        ))
    });

    let wiki = matches!(lc, LinkCompleter::Wiki(_));
    let filter_text = lc.completion_filter_text(&entered);
    let display = format!("${{1:{}}}", entered.trim());
    let items = matched
        .filter_map(|(block, score)| {
            let (refname, partial) = partial_completion(cx, &block, &new_id, wiki)?;
            Some(CompletionItem {
                text_edit: Some(lc.completion_text_edit(cx, Some(&display), &refname)),
                filter_text: Some(filter_text.clone()),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                sort_text: Some(score_sort_text(score)),
                ..partial
            })
        })
        .collect();
    Some(items)
}

/// Is `file` the only note with its file name (stem, case-sensitive as on `main`)?
fn stem_is_unique(cx: &Cx, file: FileId) -> bool {
    let vault = cx.ctx.vault;
    let Some(stem) = vault.path(file).and_then(|p| p.file_stem()) else {
        return false;
    };
    let key = stem.to_string_lossy().to_lowercase();
    vault
        .files_by_key(&key)
        .iter()
        .filter(|&&f| vault.path(f).and_then(|p| p.file_stem()) == Some(stem))
        .nth(1)
        .is_none()
}

/// The refname to link to and the item without text edit / filter / sort text.
///
/// Wikilinks name the note by file name, like every other wikilink completion, unless
/// another note shares that name (#421); markdown links use its path from the vault root.
/// A markdown link with `link_filenames_only` carries no block id, so an unindexed block is
/// then linked without writing an id into it (#485).
fn partial_completion(
    cx: &Cx,
    block: &BlockLine,
    new_id: &str,
    wiki: bool,
) -> Option<(String, CompletionItem)> {
    let vault = cx.ctx.vault;
    let entry = vault.entry(block.file)?;
    let doc = &*entry.doc;
    let stem = entry.path.file_stem().and_then(|s| s.to_str());
    let path_ref: &str = match stem {
        Some(stem) if wiki && stem_is_unique(cx, block.file) => stem,
        _ => &entry.rel,
    };
    let needs_id = wiki || !cx.ctx.settings.link_filenames_only;
    let url = Url::from_file_path(&entry.path).ok()?;

    let indexed = doc
        .block_ids
        .iter()
        .position(|b| b.range.start.line == block.line);

    let item = match indexed {
        Some(idx) => CompletionItem {
            label: block.text.to_string(),
            documentation: super::super::ui::preview_target(
                cx.ctx,
                &Target::Block(block.file, idx),
            )
            .map(Documentation::MarkupContent),
            kind: Some(CompletionItemKind::REFERENCE),
            label_details: Some(CompletionItemLabelDetails {
                detail: Some("Indexed Block".to_string()),
                description: None,
            }),
            ..Default::default()
        },
        None => {
            // The previous, this (bold) and the next line.
            let value: String = (block.line as i64 - 1..=block.line as i64 + 1)
                .filter_map(|ln| {
                    let ln = usize::try_from(ln).ok()?;
                    let text = doc.line_with_eol(ln)?;
                    Some(if ln == block.line as usize {
                        format!("**{}**\n", text.trim())
                    } else {
                        text.to_string()
                    })
                })
                .collect();

            let documentation = Some(Documentation::MarkupContent(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }));
            if !needs_id {
                return Some((
                    path_ref.to_string(),
                    CompletionItem {
                        label: block.text.to_string(),
                        documentation,
                        kind: Some(CompletionItemKind::TEXT),
                        ..Default::default()
                    },
                ));
            }

            // Insert after the line's content (before its line ending).
            let end = doc
                .line(block.line as usize)
                .map_or(0, |l| l.chars().count()) as u32;
            let at = Position::new(block.line, end);
            let edit = WorkspaceEdit {
                changes: Some(HashMap::from([(
                    url,
                    vec![TextEdit {
                        range: Range { start: at, end: at },
                        new_text: format!("   ^{new_id}"),
                    }],
                )])),
                document_changes: None,
                change_annotations: None,
            };
            CompletionItem {
                label: block.text.to_string(),
                documentation,
                command: Some(Command {
                    title: "Insert Block Reference Into File".into(),
                    command: "apply_edits".into(),
                    arguments: Some(vec![serde_json::to_value(edit).ok()?]),
                }),
                kind: Some(CompletionItemKind::TEXT),
                label_details: None,
                ..Default::default()
            }
        }
    };

    let refname = match indexed {
        Some(idx) => format!("{}#^{}", path_ref, doc.block_ids[idx].index),
        None => format!("{path_ref}#^{new_id}"),
    };
    Some((refname, item))
}
