//! One-pass, CommonMark-aware scanner. Owner: parser worker. See REWRITE.md.
//!
//! - `frontmatter`: YAML frontmatter location, aliases/tags and tag ranges.
//! - `block`: line scanner for fenced code, ATX headings, link reference definitions and
//!   inline code spans.
//! - `inline`: wikilinks, markdown links, tags, footnotes, link refs, block ids.
//!
//! All scanning is on byte offsets; positions are computed once at the end with the
//! document's single `LineIndex`.

mod block;
mod frontmatter;
mod inline;

#[cfg(test)]
mod tests;

use std::ops::Range;

use crate::model::{
    BlockId, FootnoteDef, Heading, LinkRefDef, ParseOptions, ParsedDoc, RefKind, Reference, TagDef,
};
use crate::text::LineIndex;
use tower_lsp::lsp_types::Position;

pub use inline::{has_non_markdown_extension, normalize_label};

/// Parse a whole document. `file_stem` is used as the file part of links without one
/// (`[[#Heading]]`). Never panics, for any input.
pub fn parse(text: &str, file_stem: &str, opts: &ParseOptions) -> ParsedDoc {
    let lines = LineIndex::new(text);
    let cursor = std::cell::RefCell::new(PosCursor::new(text, &lines));
    let pos = |span: &Range<usize>| cursor.borrow_mut().range(span);

    // Frontmatter and metadata.
    let fm = frontmatter::locate(text);
    let metadata = fm
        .as_ref()
        .and_then(|fm| frontmatter::metadata(&text[fm.body.clone()]));
    let fm_tags = match (&fm, &metadata) {
        (Some(fm), Some(md)) => frontmatter::tag_spans(text, fm, &md.tags),
        _ => Vec::new(),
    };

    // Block structure and code.
    let blocks = block::scan(text, fm.as_ref().map_or(0, |f| f.end));
    let mut code: Vec<Range<usize>> = blocks.fences;
    code.extend(blocks.code_spans.iter().cloned());
    code.sort_by_key(|r| (r.start, r.end));
    let in_code = |span: &Range<usize>| contained(&code, span);

    // References, in main's order: wiki, md, tags, footnotes, link refs, frontmatter tags.
    let mut raw_refs = Vec::new();
    inline::wiki_links(text, file_stem, &mut raw_refs);
    inline::md_links(text, file_stem, &mut raw_refs);
    let body_tags = inline::tags(text);
    let link_ref_defs: Vec<_> = blocks
        .link_ref_defs
        .into_iter()
        .filter(|d| !in_code(&d.span))
        .collect();

    let refs_ok = |span: &Range<usize>| opts.references_in_codeblocks || !in_code(span);
    let embed = |span: &Range<usize>| text[..span.start].ends_with('!');

    let mut references: Vec<Reference> = Vec::with_capacity(raw_refs.len() + body_tags.len());
    // Fix (#269): a link that starts or ends inside a code span (`` `[[` and `]]` ``) is not a
    // link: code spans bind tighter than links. `main` only dropped links wholly in code.
    let link_ok = |span: &Range<usize>| {
        refs_ok(span) && (opts.references_in_codeblocks || !straddles(&code, span))
    };
    for r in raw_refs.into_iter().filter(|r| link_ok(&r.span)) {
        references.push(Reference {
            kind: r.kind,
            range: pos(&r.span),
            embed: embed(&r.span),
            text: r.text,
            file: r.file,
            infile: r.infile,
            display: r.display,
        });
    }
    let simple = |kind: RefKind, span: &Range<usize>, text_: String| Reference {
        kind,
        text: text_,
        file: String::new(),
        infile: None,
        display: None,
        range: pos(span),
        embed: embed(span),
    };
    for (span, name) in body_tags.iter().filter(|(s, _)| refs_ok(s)) {
        references.push(simple(RefKind::Tag, span, format!("#{name}")));
    }
    for (span, index) in inline::footnote_refs(text) {
        if refs_ok(&span) {
            references.push(simple(RefKind::Footnote, &span, index));
        }
    }
    for (span, label) in inline::link_refs(text, &link_ref_defs) {
        if refs_ok(&span) {
            references.push(simple(RefKind::LinkRef, &span, label));
        }
    }
    for (span, name) in &fm_tags {
        references.push(simple(RefKind::Tag, span, format!("#{name}")));
    }

    // Targets.
    let mut tags: Vec<TagDef> = body_tags
        .iter()
        .filter(|(s, _)| opts.tags_in_codeblocks || !in_code(s))
        .map(|(span, name)| TagDef {
            name: name.clone(),
            range: pos(span),
        })
        .collect();
    tags.extend(fm_tags.iter().map(|(span, name)| TagDef {
        name: name.clone(),
        range: pos(span),
    }));

    let headings = blocks
        .headings
        .into_iter()
        .filter(|h| !in_code(&h.span))
        .map(|h| Heading {
            range: pos(&h.span),
            text: h.text,
            level: h.level,
        })
        .collect();

    let block_ids = inline::block_ids(text)
        .into_iter()
        .filter(|(s, _)| !in_code(s))
        .map(|(span, index)| BlockId {
            range: pos(&span),
            index,
        })
        .collect();

    let footnotes = inline::footnote_defs(text)
        .into_iter()
        .filter(|(s, _, _)| !in_code(s))
        .map(|(span, index, text_)| FootnoteDef {
            range: pos(&span),
            index,
            text: text_,
        })
        .collect();

    let link_ref_defs = link_ref_defs
        .into_iter()
        .map(|d| LinkRefDef {
            range: pos(&d.span),
            label: d.label,
            url: d.url,
            title: d.title,
        })
        .collect();

    let code_ranges = code.iter().map(pos).collect();
    drop(cursor);

    ParsedDoc {
        text: text.into(),
        headings,
        block_ids,
        tags,
        footnotes,
        link_ref_defs,
        references,
        metadata,
        code_ranges,
        lines,
    }
}

/// Byte offset -> Position conversion that is cheap for offsets visited in increasing order
/// (each group of results is in document order): it continues counting chars from the last
/// offset when the next one is on the same line, and otherwise binary-searches the line.
struct PosCursor<'a> {
    text: &'a str,
    lines: &'a LineIndex,
    off: usize,
    line: usize,
    line_end: usize,
    col: u32,
}

impl<'a> PosCursor<'a> {
    fn new(text: &'a str, lines: &'a LineIndex) -> Self {
        let line_end = lines.line_span(0).map_or(text.len(), |s| s.end);
        PosCursor {
            text,
            lines,
            off: 0,
            line: 0,
            line_end,
            col: 0,
        }
    }

    fn position(&mut self, off: usize) -> Position {
        let off = off.min(self.text.len());
        // `line_end` includes the newline; an offset equal to it belongs to the next line.
        let same_line =
            off >= self.off && (off < self.line_end || self.line_end == self.text.len());
        if !same_line {
            self.line = self.lines.line_of(off);
            let span = self
                .lines
                .line_span(self.line)
                .unwrap_or(off..self.text.len());
            self.off = span.start;
            self.line_end = span.end;
            self.col = 0;
        }
        let seg = self.text.get(self.off..off).unwrap_or("");
        self.col += if seg.is_ascii() {
            seg.len()
        } else {
            seg.chars().count()
        } as u32;
        self.off = off;
        Position::new(self.line as u32, self.col)
    }

    fn range(&mut self, span: &Range<usize>) -> tower_lsp::lsp_types::Range {
        let start = self.position(span.start);
        let end = self.position(span.end);
        tower_lsp::lsp_types::Range { start, end }
    }
}

/// True if `span` lies within one of the sorted, non-overlapping `code` spans (inclusive).
fn contained(code: &[Range<usize>], span: &Range<usize>) -> bool {
    let idx = code.partition_point(|c| c.start <= span.start);
    // Spans are disjoint except in degenerate cases; check a few candidates to the left.
    code[..idx]
        .iter()
        .rev()
        .take(2)
        .any(|c| c.start <= span.start && span.end <= c.end)
}

/// True if `span` partly overlaps one of the sorted `code` spans (overlaps it without lying
/// wholly inside it).
fn straddles(code: &[Range<usize>], span: &Range<usize>) -> bool {
    let idx = code.partition_point(|c| c.start < span.end);
    let mut overlaps = false;
    // Code spans are disjoint and sorted, so their ends are sorted too: stop at the first one
    // that ends before `span`.
    for c in code[..idx].iter().rev() {
        if c.end <= span.start {
            break;
        }
        if c.start <= span.start && span.end <= c.end {
            return false;
        }
        overlaps = true;
    }
    overlaps
}

/// `main`'s heading slug: spaces -> `-`.
pub fn heading_to_slug(heading: &str) -> String {
    heading.replace(' ', "-")
}
