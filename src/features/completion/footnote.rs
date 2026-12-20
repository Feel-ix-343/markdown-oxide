//! Footnote completion after `[` (`main`'s footnote_completer.rs): the current file's
//! footnote definitions, unfiltered and unsorted (no sortText), first 20.

use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind, Documentation};

use super::{Cx, MAX_ITEMS};
use crate::query::{self, Preview, Target};

pub(super) fn complete(cx: &Cx) -> Option<Vec<CompletionItem>> {
    let ch = cx.ch();
    let prev = ch.checked_sub(1).and_then(|start| cx.chars.get(start..ch));
    if prev != Some(&['['][..]) {
        return None;
    }

    let vault = cx.ctx.vault;
    let items = query::targets_in_file(vault, cx.file)
        .into_iter()
        .filter_map(|t| match t {
            Target::Footnote(f, i) => Some((t, f, i)),
            _ => None,
        })
        .take(MAX_ITEMS)
        .filter_map(|(target, f, i)| {
            let index = vault.doc(f)?.footnotes.get(i)?.index.clone();
            let filter_text = match query::preview(vault, &target) {
                Some(Preview::Text(text)) => format!("{index}{text}"),
                _ => String::new(),
            };
            Some(CompletionItem {
                label: index,
                kind: Some(CompletionItemKind::REFERENCE),
                documentation: super::super::ui::preview_target(cx.ctx, &target)
                    .map(Documentation::MarkupContent),
                filter_text: Some(filter_text),
                ..Default::default()
            })
        })
        .collect();
    Some(items)
}
