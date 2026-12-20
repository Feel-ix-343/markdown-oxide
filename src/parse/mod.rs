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
use std::sync::Arc;

use rayon::iter::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator};

use crate::model::{
    BlockId, FootnoteDef, Heading, LinkRefDef, ParseOptions, ParsedDoc, RefKind, Reference, TagDef,
};
use crate::text::LineIndex;
use tower_lsp::lsp_types::Position;

pub use inline::{has_non_markdown_extension, normalize_label};

/// Texts at least this long are scanned with the independent passes running in parallel
/// (rayon), and their positions are converted in parallel chunks. Smaller files stay serial:
/// the bulk build already parses many files in parallel.
const PAR_PARSE_MIN: usize = 256 * 1024;

/// `(a(), b())`, run with `rayon::join` when `par`.
fn join<A: Send, B: Send>(
    par: bool,
    a: impl FnOnce() -> A + Send,
    b: impl FnOnce() -> B + Send,
) -> (A, B) {
    if par {
        rayon::join(a, b)
    } else {
        (a(), b())
    }
}

/// Parse a whole document. `file_stem` is used as the file part of links without one
/// (`[[#Heading]]`). Never panics, for any input.
pub fn parse(text: &str, file_stem: &str, opts: &ParseOptions) -> ParsedDoc {
    parse_shared(text.into(), file_stem, opts)
}

/// [`parse`] taking the text as an `Arc<str>`, which becomes `ParsedDoc::text` (no copy).
pub fn parse_shared(text_arc: Arc<str>, file_stem: &str, opts: &ParseOptions) -> ParsedDoc {
    let par = text_arc.len() >= PAR_PARSE_MIN;
    parse_impl(text_arc, file_stem, opts, par)
}

/// [`parse_shared`] with the parallel passes forced on or off (`par`); both give the same doc.
pub(crate) fn parse_impl(
    text_arc: Arc<str>,
    file_stem: &str,
    opts: &ParseOptions,
    par: bool,
) -> ParsedDoc {
    // `full` is the whole document (kept in `ParsedDoc::text` and its `LineIndex`); `text` is
    // the part that is scanned: the first `max_indexed_lines` lines (0 = all), main's setting.
    let full: &str = &text_arc;
    let text = indexed_prefix(full, opts.max_indexed_lines);

    // Frontmatter and metadata.
    let fm = frontmatter::locate(text);
    let body_start = fm.as_ref().map_or(0, |f| f.end);

    // Every scan is an independent pass over the whole text. The block scan (code, headings,
    // link reference definitions) is the longest; the inline scans and the positions of
    // their matches are computed alongside it. Matches are filtered against code afterwards.
    let (blocks, (lines, (raw_links, link_ranges), (body_tags, tag_ranges), rest)) = join(
        par,
        || block::scan(text, body_start),
        || {
            let (((lines, wiki), (md, body_tags)), (footnote_refs, (raw_block_ids, raw_footnotes))) =
                join(
                    par,
                    || {
                        join(
                            par,
                            || {
                                join(
                                    par,
                                    || LineIndex::new(full),
                                    || {
                                        chunked(text, par, link_split, |t, off| {
                                            let mut v = Vec::new();
                                            inline::wiki_links(t, file_stem, &mut v);
                                            shift_refs(&mut v, off);
                                            v
                                        })
                                    },
                                )
                            },
                            || {
                                join(
                                    par,
                                    || {
                                        chunked(text, par, link_split, |t, off| {
                                            let mut v = Vec::new();
                                            inline::md_links(t, file_stem, &mut v);
                                            shift_refs(&mut v, off);
                                            v
                                        })
                                    },
                                    || {
                                        chunked(text, par, line_split, |t, off| {
                                            let mut v = inline::tags(t);
                                            for (span, _) in &mut v {
                                                *span = span.start + off..span.end + off;
                                            }
                                            v
                                        })
                                    },
                                )
                            },
                        )
                    },
                    || {
                        join(
                            par,
                            || inline::footnote_refs(text),
                            || {
                                join(
                                    par,
                                    || inline::block_ids(text),
                                    || inline::footnote_defs(text),
                                )
                            },
                        )
                    },
                );
            // References in main's order: wiki, then md.
            let mut raw_links = wiki;
            raw_links.extend(md);
            let (link_ranges, tag_ranges) = join(
                par,
                || ranges(full, &lines, par, raw_links.iter().map(|r| &r.span)),
                || ranges(full, &lines, par, body_tags.iter().map(|t| &t.0)),
            );
            (
                lines,
                (raw_links, link_ranges),
                (body_tags, tag_ranges),
                (footnote_refs, raw_block_ids, raw_footnotes),
            )
        },
    );
    let (footnote_refs, raw_block_ids, raw_footnotes) = rest;
    let cursor = std::cell::RefCell::new(PosCursor::new(full, &lines));
    let pos = |span: &Range<usize>| cursor.borrow_mut().range(span);

    let metadata = fm
        .as_ref()
        .and_then(|fm| frontmatter::metadata(&text[fm.body.clone()]));
    let fm_tags = match (&fm, &metadata) {
        (Some(fm), Some(md)) => frontmatter::tag_spans(text, fm, &md.tags),
        _ => Vec::new(),
    };

    // Block structure and code.
    let mut code: Vec<Range<usize>> = blocks.fences;
    code.extend(blocks.code_spans.iter().cloned());
    code.sort_by_key(|r| (r.start, r.end));
    let in_code = |span: &Range<usize>| contained(&code, span);

    let link_ref_defs: Vec<_> = blocks
        .link_ref_defs
        .into_iter()
        .filter(|d| !in_code(&d.span))
        .collect();

    let refs_ok = |span: &Range<usize>| opts.references_in_codeblocks || !in_code(span);
    let embed = |span: &Range<usize>| text[..span.start].ends_with('!');

    // References, in main's order: wiki, md, tags, footnotes, link refs, frontmatter tags.
    // Fix (#269): a link that starts or ends inside a code span (`` `[[` and `]]` ``) is not a
    // link: code spans bind tighter than links. `main` only dropped links wholly in code.
    let link_ok = |span: &Range<usize>| {
        refs_ok(span) && (opts.references_in_codeblocks || !straddles(&code, span))
    };
    let (mut references, tag_refs) = join(
        par,
        || {
            par_zip_filter_map(par, raw_links, link_ranges, |(r, range)| {
                link_ok(&r.span).then(|| Reference {
                    kind: r.kind,
                    range,
                    embed: embed(&r.span),
                    text: r.text,
                    file: r.file,
                    infile: r.infile,
                    display: r.display,
                })
            })
        },
        || {
            // Tag uses follow `tags_in_codeblocks`, like the tags themselves (main 5727a02b;
            // links follow `references_in_codeblocks`).
            par_zip_filter_map(par, &body_tags, &tag_ranges, |((span, name), range)| {
                (opts.tags_in_codeblocks || !in_code(span)).then(|| Reference {
                    kind: RefKind::Tag,
                    text: format!("#{name}"),
                    file: String::new(),
                    infile: None,
                    display: None,
                    range: *range,
                    embed: embed(span),
                })
            })
        },
    );
    references.extend(tag_refs);
    let simple = |kind: RefKind, span: &Range<usize>, text_: String| Reference {
        kind,
        text: text_,
        file: String::new(),
        infile: None,
        display: None,
        range: pos(span),
        embed: embed(span),
    };
    for (span, index) in footnote_refs {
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
        .into_iter()
        .zip(tag_ranges)
        .filter(|((s, _), _)| opts.tags_in_codeblocks || !in_code(s))
        .map(|((_, name), range)| TagDef { name, range })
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

    let block_ids = raw_block_ids
        .into_iter()
        .filter(|(s, _)| !in_code(s))
        .map(|(span, index)| BlockId {
            range: pos(&span),
            index,
        })
        .collect();

    let footnotes = raw_footnotes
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
        text: text_arc.clone(),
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

/// The first `max_lines` lines of `text` (with their newlines); all of it for 0.
fn indexed_prefix(text: &str, max_lines: usize) -> &str {
    if max_lines == 0 {
        return text;
    }
    let newlines = text.bytes().enumerate().filter(|(_, b)| *b == b'\n');
    match newlines.map(|(i, _)| i).nth(max_lines - 1) {
        Some(idx) => &text[..idx + 1],
        None => text,
    }
}

/// `a.into_iter().zip(b).filter_map(f)`, on rayon threads when `par` (same order).
fn par_zip_filter_map<A, B, T, R, U>(
    par: bool,
    a: A,
    b: B,
    f: impl Fn((T, R)) -> Option<U> + Sync + Send,
) -> Vec<U>
where
    A: IntoParallelIterator<Item = T> + IntoIterator<Item = T>,
    B: IntoParallelIterator<Item = R> + IntoIterator<Item = R>,
    <A as IntoParallelIterator>::Iter: IndexedParallelIterator,
    <B as IntoParallelIterator>::Iter: IndexedParallelIterator,
    T: Send,
    R: Send,
    U: Send,
{
    if par {
        a.into_par_iter().zip(b).filter_map(f).collect()
    } else {
        a.into_iter().zip(b).filter_map(f).collect()
    }
}

/// Chunk size for [`chunked`] scans (tiny in unit tests, so that the random parse tests put
/// many chunk boundaries into small texts).
const SCAN_CHUNK: usize = if cfg!(test) { 48 } else { 128 * 1024 };

/// Run `scan(chunk, offset)` over chunks of `text` that start at offsets where `split(bytes,
/// offset)` holds, in parallel, and concatenate the results in order. With `!par`, one scan
/// of the whole text. `split` must only accept offsets that no match of `scan` can span, so
/// that both ways give the same matches.
fn chunked<T: Send>(
    text: &str,
    par: bool,
    split: fn(&[u8], usize) -> bool,
    scan: impl Fn(&str, usize) -> Vec<T> + Sync,
) -> Vec<T> {
    if !par || text.len() < 2 * SCAN_CHUNK {
        return scan(text, 0);
    }
    let b = text.as_bytes();
    let mut bounds = vec![0];
    let mut at = SCAN_CHUNK;
    while at < b.len() {
        match (at..b.len()).find(|&p| split(b, p)) {
            Some(p) => {
                bounds.push(p);
                at = p + SCAN_CHUNK;
            }
            None => break,
        }
    }
    bounds.push(b.len());
    use rayon::prelude::*;
    let parts: Vec<Vec<T>> = bounds
        .par_windows(2)
        .map(|w| scan(&text[w[0]..w[1]], w[0]))
        .collect();
    parts.into_iter().flatten().collect()
}

/// Line starts. Tags never span a line (the newline before one only serves as its leading
/// whitespace, which `\A` provides at a chunk start).
fn line_split(b: &[u8], p: usize) -> bool {
    p > 0 && b[p - 1] == b'\n'
}

/// A `[` not preceded by `[`. A wikilink or markdown link contains `[` only as its first
/// one or two bytes, so no match spans such an offset.
fn link_split(b: &[u8], p: usize) -> bool {
    b[p] == b'[' && p > 0 && b[p - 1] != b'['
}

fn shift_refs(v: &mut [inline::RawRef], off: usize) {
    if off > 0 {
        for r in v {
            r.span = r.span.start + off..r.span.end + off;
        }
    }
}

/// LSP ranges of `spans` (each in document order), in chunks on rayon threads when `par`.
fn ranges<'s>(
    text: &str,
    lines: &LineIndex,
    par: bool,
    spans: impl Iterator<Item = &'s Range<usize>>,
) -> Vec<tower_lsp::lsp_types::Range> {
    const CHUNK: usize = 4096;
    let spans: Vec<&Range<usize>> = spans.collect();
    if !par || spans.len() <= CHUNK {
        let mut c = PosCursor::new(text, lines);
        return spans.into_iter().map(|s| c.range(s)).collect();
    }
    use rayon::prelude::*;
    spans
        .par_chunks(CHUNK)
        .flat_map_iter(|chunk| {
            let mut c = PosCursor::new(text, lines);
            chunk.iter().map(|s| c.range(s)).collect::<Vec<_>>()
        })
        .collect()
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
