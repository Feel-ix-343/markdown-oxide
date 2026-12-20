//! textDocument/completion. Owner: completion worker.
//! Dispatch order (first completer that constructs wins), as on `main`:
//! unindexed block (md), unindexed block (wiki), md link, wiki link, tag, footnote, callout.
//!
//! A completer that constructs wins even when it yields no items (an empty list stops the
//! dispatch, as on `main`). Every completer keeps the first 20 candidates after matching
//! and only then builds the `CompletionItem`s (documentation included).
//!
//! Speed: link and tag candidates are cached and kept in sync with the vault per file
//! (`cache`), so a keystroke rebuilds only what the edit touched. Matching scores every
//! candidate in parallel and keeps the best 20 with a bounded selection (`matcher::TopK`)
//! that orders exactly like `main`'s sort (score, then match string) followed by `take(20)`.

use std::path::Path;

use tower_lsp::lsp_types::{CompletionItem, CompletionList, CompletionResponse, Position};

use super::Ctx;
use crate::index::FileId;
use crate::model::ParsedDoc;

mod block;
mod cache;
mod callout;
mod footnote;
mod link;
mod matcher;
mod tag;
#[cfg(test)]
mod tests;

/// Maximum number of items per response (`main`'s `take(20)`).
const MAX_ITEMS: usize = 20;

/// Everything a completer needs about the request.
pub(super) struct Cx<'a> {
    pub ctx: &'a Ctx<'a>,
    pub path: &'a Path,
    pub file: FileId,
    pub doc: &'a ParsedDoc,
    pub line: u32,
    /// Cursor column (chars).
    pub character: u32,
    /// The cursor line including its trailing newline (`main`'s `select_line`).
    pub line_str: &'a str,
    /// `line_str` as chars (`main` indexed lines as `Vec<char>`).
    pub chars: Vec<char>,
}

impl Cx<'_> {
    pub fn position(&self) -> Position {
        Position {
            line: self.line,
            character: self.character,
        }
    }
    pub fn in_code(&self) -> bool {
        self.doc.in_code(self.position())
    }
    pub fn ch(&self) -> usize {
        self.character as usize
    }
}

pub fn completion(ctx: &Ctx, path: &Path, pos: Position) -> Option<CompletionResponse> {
    let file = ctx.file(path)?;
    let doc = ctx.vault.doc(file)?;
    let line_str = doc.line_with_eol(pos.line as usize)?;
    let cx = Cx {
        ctx,
        path,
        file,
        doc,
        line: pos.line,
        character: pos.character,
        line_str,
        chars: line_str.chars().collect(),
    };

    let items = run(&cx)?;
    Some(CompletionResponse::List(CompletionList {
        is_incomplete: true,
        items,
    }))
}

fn run(cx: &Cx) -> Option<Vec<CompletionItem>> {
    let md = link::MdLink::construct(cx);
    let wiki = link::WikiLink::construct(cx);

    if let Some(md) = &md {
        if let Some(items) = block::complete(cx, &link::LinkCompleter::Md(md)) {
            return Some(items);
        }
    }
    if let Some(wiki) = &wiki {
        if let Some(items) = block::complete(cx, &link::LinkCompleter::Wiki(wiki)) {
            return Some(items);
        }
    }
    if let Some(md) = &md {
        return Some(link::complete(cx, &link::LinkCompleter::Md(md)));
    }
    if let Some(wiki) = &wiki {
        return Some(link::complete(cx, &link::LinkCompleter::Wiki(wiki)));
    }
    tag::complete(cx)
        .or_else(|| footnote::complete(cx))
        .or_else(|| callout::complete(cx))
}

/// Byte offset in `s` -> char column.
pub(super) fn char_col(s: &str, byte: usize) -> u32 {
    s.get(..byte).map_or(0, |p| p.chars().count()) as u32
}
