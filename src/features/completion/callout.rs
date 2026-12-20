//! Callout completion on `>` lines (`main`'s callout_completer.rs).

use std::sync::LazyLock;

use regex::Regex;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    InsertTextFormat, Position, Range, TextEdit,
};

use super::{Cx, MAX_ITEMS};

static PARTIAL_CALLOUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?<preceding>(> *)+)").unwrap());

/// (name, label detail), in `main`'s order.
const CALLOUTS: [(&str, Option<&str>); 27] = [
    ("note", None),
    ("abstract", None),
    ("summary", Some("alias of Abstract")),
    ("tldr", Some("alias of Abstract")),
    ("info", None),
    ("todo", None),
    ("tip", None),
    ("hint", Some("alias of Tip")),
    ("important", Some("alias of Tip")),
    ("success", None),
    ("check", Some("alias of Success")),
    ("done", Some("alias of Success")),
    ("question", None),
    ("help", Some("alias of Question")),
    ("faq", Some("alias of Question")),
    ("warning", None),
    ("caution", Some("alias of Warning")),
    ("attention", Some("alias of Warning")),
    ("failure", None),
    ("fail", Some("alias of Failure")),
    ("missing", Some("alias of Failure")),
    ("danger", None),
    ("error", Some("alias of Danger")),
    ("bug", None),
    ("example", None),
    ("quote", None),
    ("cite", Some("alias of Quote")),
];

pub(super) fn complete(cx: &Cx) -> Option<Vec<CompletionItem>> {
    if !cx.ctx.settings.callout_completions {
        return None;
    }
    let caps = PARTIAL_CALLOUT.captures(cx.line_str)?;
    let preceding = caps.name("preceding")?.as_str();
    let nested_level = preceding.matches('>').count();
    let prefix = "> ".repeat(nested_level);

    // NOTE: `main` applied its generic take(20) here too, so the last seven callouts
    // (missing .. cite) are never offered. Kept for parity.
    let items = CALLOUTS
        .iter()
        .take(MAX_ITEMS)
        .map(|(name, detail)| CompletionItem {
            label: name.to_string(),
            label_details: detail.map(|d| CompletionItemLabelDetails {
                detail: Some(d.to_string()),
                description: None,
            }),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            kind: Some(CompletionItemKind::SNIPPET),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range: Range {
                    start: Position::new(cx.line, 0),
                    end: Position::new(cx.line, cx.character),
                },
                new_text: format!("{prefix}[!{name}] ${{1:Title}}\n{prefix}${{2:Description}}"),
            })),
            filter_text: Some(format!("{preceding}{name}")),
            ..Default::default()
        })
        .collect();
    Some(items)
}
