//! Tag completion (`main`'s tag_completer.rs).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    Documentation, Position, Range, TextEdit,
};

use super::matcher::{fuzzy_match, score_sort_text};
use super::{char_col, Cx, MAX_ITEMS};
use crate::query::{self, Target};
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
    let targets = query::all_targets(vault);
    let pos = cx.position();
    let mut seen = HashSet::new();
    let tags: Vec<(Target, &str)> = targets
        .iter()
        .filter_map(|t| match t {
            Target::Tag(f, i) => Some((t, *f, vault.doc(*f)?.tags.get(*i)?)),
            _ => None,
        })
        // The tag being typed (only in the current file; `main` compared positions across
        // every file).
        .filter(|(_, f, tag)| !(*f == cx.file && range_contains(&tag.range, pos)))
        .filter(|(_, _, tag)| seen.insert(tag.name.as_str()))
        .map(|(t, _, tag)| (t.clone(), tag.name.as_str()))
        .collect();

    let matched = fuzzy_match(&inputted, tags, |t| t.1, &cx.ctx.settings.case_matching);

    let items = matched
        .into_iter()
        .take(MAX_ITEMS)
        .map(|((target, name), score)| {
            let num_references = query::references_to(vault, &target).len();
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
