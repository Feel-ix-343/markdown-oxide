//! Block-level line scanner: fenced code blocks, ATX headings, link reference definitions and
//! inline code spans (which never cross a line), in one forward pass over the lines.
//!
//! Everything here works on byte offsets; `mod.rs` converts to LSP positions.

use std::ops::Range;

#[cfg(test)]
use once_cell::sync::Lazy;
#[cfg(test)]
use regex::Regex;

/// Maximum link label length allowed by CommonMark.
const MAX_LABEL_LEN: usize = 999;

#[derive(Debug, Default)]
pub(crate) struct Blocks {
    /// Fenced code blocks: from the opening fence characters to the end of the closing fence
    /// characters (or the end of the last line of the block when unclosed).
    pub fences: Vec<Range<usize>>,
    /// Inline code spans outside fenced blocks (main's `` `[^`\n]+?` ``), backticks included.
    pub code_spans: Vec<Range<usize>>,
    pub headings: Vec<RawHeading>,
    pub link_ref_defs: Vec<RawLinkRefDef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawHeading {
    /// From the first `#` to the end of the heading text (trailing whitespace excluded).
    pub span: Range<usize>,
    pub level: u8,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawLinkRefDef {
    /// From the opening `[` to the end of the destination or title.
    pub span: Range<usize>,
    /// Label with internal whitespace collapsed to single spaces.
    pub label: String,
    pub url: String,
    pub title: Option<String>,
}

/// An open fenced code block.
struct OpenFence {
    ch: u8,
    len: usize,
    /// Number of `>` markers in front of the opening fence.
    quote_depth: usize,
    /// Column (after blockquote markers) of the opening fence. Non-zero means the fence lives
    /// inside a list item (or is indented) and ends with the first non-blank line indented
    /// less than this.
    column: usize,
    start: usize,
}

/// Scan `text` line by line. Lines that start before `body_start` (the frontmatter) are only
/// scanned for code spans.
pub(crate) fn scan(text: &str, body_start: usize) -> Blocks {
    let bytes = text.as_bytes();
    let mut out = Blocks::default();
    let mut open: Option<OpenFence> = None;
    let mut prev_line_end = 0usize;
    // Lines before this offset belong to a link reference definition already parsed.
    let mut skip_until = 0usize;

    let mut line_start = 0usize;
    loop {
        let next_nl = memchr(b'\n', &bytes[line_start..]).map(|i| line_start + i);
        let raw_end = next_nl.unwrap_or(bytes.len());
        let mut line_end = raw_end;
        if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let line = &text[line_start..line_end];

        let in_body = line_start >= body_start;
        let mut fenced = false;

        if in_body && line_start >= skip_until {
            let (quote_depth, after_quotes) = strip_blockquote_markers(line);
            let content = after_quotes.trim_start_matches([' ', '\t']);
            let indent = after_quotes.len() - content.len();

            let mut closed_here = false;
            if let Some(fence) = &open {
                let left_quote = fence.quote_depth > 0 && quote_depth < fence.quote_depth;
                if !left_quote && is_fence_close(content, fence.ch, fence.len) {
                    let close_len = content.bytes().take_while(|&b| b == fence.ch).count();
                    let close_end = line_end - content.len() + close_len;
                    out.fences.push(fence.start..close_end);
                    open = None;
                    closed_here = true;
                    fenced = true;
                } else if left_quote
                    || (fence.column > 0 && !content.is_empty() && indent < fence.column)
                {
                    // The container ended, and the fence with it; this line is outside.
                    out.fences.push(fence.start..prev_line_end.max(fence.start));
                    open = None;
                } else {
                    fenced = true;
                }
            }

            if open.is_none() && !closed_here {
                let (marker_len, after_marker) = strip_list_markers(content);
                if let Some((ch, len)) = fence_open(after_marker) {
                    open = Some(OpenFence {
                        ch,
                        len,
                        quote_depth,
                        column: indent + marker_len,
                        start: line_start + (line.len() - after_marker.len()),
                    });
                    fenced = true;
                }
            }

            if !fenced {
                if let Some(h) = heading(line, line_start) {
                    out.headings.push(h);
                } else {
                    let ind = line.bytes().take_while(|&b| b == b' ').count();
                    if ind <= 3 && bytes.get(line_start + ind) == Some(&b'[') {
                        if let Some(def) = parse_def(text, line_start + ind) {
                            skip_until = end_of_line(bytes, def.span.end) + 1;
                            out.link_ref_defs.push(def);
                        }
                    }
                }
            }
        }

        if !fenced {
            code_spans(line, line_start, &mut out.code_spans);
        }

        prev_line_end = line_end;
        match next_nl {
            // A trailing newline does not start another (empty) line of content.
            Some(nl) if nl + 1 < bytes.len() => line_start = nl + 1,
            _ => break,
        }
    }

    if let Some(fence) = open {
        out.fences.push(fence.start..prev_line_end.max(fence.start));
    }
    out
}

fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&b| b == needle)
}

/// main's short code span: a backtick, one or more non-backtick chars (lazily), a backtick.
fn code_spans(line: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            if b.get(i + 1).is_some_and(|&c| c != b'`') {
                if let Some(j) = memchr(b'`', &b[i + 1..]) {
                    let end = i + 1 + j + 1;
                    out.push(base + i..base + end);
                    i = end;
                    continue;
                }
                // No closing backtick on this line: nothing further can match either.
                return;
            }
        }
        i += 1;
    }
}

/// Strips leading `>` blockquote markers (each with optional surrounding spaces/tabs).
fn strip_blockquote_markers(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        match trimmed.strip_prefix('>') {
            Some(after) => {
                depth += 1;
                rest = after.strip_prefix(' ').unwrap_or(after);
            }
            None => return (depth, rest),
        }
    }
}

/// Strips leading list markers (`-`, `*`, `+`, `1.`, `1)`) followed by whitespace, so that a
/// fence on the list item's own line (`- ```py`) is recognized.
fn strip_list_markers(content: &str) -> (usize, &str) {
    let mut rest = content;
    loop {
        let b = rest.as_bytes();
        let marker_len = match b.first() {
            Some(b'-' | b'*' | b'+') => 1,
            Some(b'0'..=b'9') => {
                let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
                match b.get(digits) {
                    Some(b'.' | b')') if digits <= 9 => digits + 1,
                    _ => break,
                }
            }
            _ => break,
        };
        let after = &rest[marker_len..];
        let trimmed = after.trim_start_matches([' ', '\t']);
        if trimmed.len() == after.len() {
            break;
        }
        rest = trimmed;
    }
    (content.len() - rest.len(), rest)
}

/// `Some((fence char, fence length))` if `content` opens a fence.
fn fence_open(content: &str) -> Option<(u8, usize)> {
    let ch = *content.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = content.bytes().take_while(|&b| b == ch).count();
    if len < 3 {
        return None;
    }
    // A backtick fence's info string can't contain backticks ("```code```" is inline code).
    if ch == b'`' && content.as_bytes()[len..].contains(&b'`') {
        return None;
    }
    Some((ch, len))
}

fn is_fence_close(content: &str, ch: u8, open_len: usize) -> bool {
    let len = content.bytes().take_while(|&b| b == ch).count();
    len >= open_len && content[len..].trim().is_empty()
}

/// ATX heading: optional `>` / list-item container prefixes, up to three spaces, 1-6 `#`,
/// one space, text. Same matches as the #487 pattern
/// `^(?: {0,3}> ?)*(?:[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+)? {0,3}(?<starter>#{1,6}) (?<text>.+)`
/// (kept as `HEADING_RE` for the equivalence test), with ASCII digits for list markers.
fn heading(line: &str, base: usize) -> Option<RawHeading> {
    let (starter, level, text_start) = heading_parts(line)?;
    let raw = &line[text_start..];
    let trimmed_end = raw.trim_end();
    let text = trimmed_end.trim_start();
    if text.is_empty() {
        return None;
    }
    Some(RawHeading {
        span: base + starter..base + text_start + trimmed_end.len(),
        level,
        text: text.to_string(),
    })
}

/// `(offset of the # run, level, offset of the heading text)`.
pub(crate) fn heading_parts(line: &str) -> Option<(usize, u8, usize)> {
    let b = line.as_bytes();
    // Cheap reject: the `#` run must follow only container/indent characters.
    let first = b.iter().find(|c| {
        !matches!(
            c,
            b' ' | b'\t' | b'>' | b'-' | b'*' | b'+' | b'.' | b')' | b'0'..=b'9'
        )
    });
    if first != Some(&b'#') {
        return None;
    }
    let spaces = |from: usize, max: usize| {
        b[from..]
            .iter()
            .take(max)
            .take_while(|&&c| c == b' ')
            .count()
    };
    let blanks = |from: usize| {
        b[from..]
            .iter()
            .take_while(|&&c| c == b' ' || c == b'\t')
            .count()
    };

    // Blockquote markers.
    let mut p = 0;
    loop {
        let s = spaces(p, 3);
        if b.get(p + s) != Some(&b'>') {
            break;
        }
        p += s + 1;
        if b.get(p) == Some(&b' ') {
            p += 1;
        }
    }

    // Optional list marker.
    let q = p + blanks(p);
    let marker = match b.get(q) {
        Some(b'-' | b'*' | b'+') => Some(q + 1),
        Some(c) if c.is_ascii_digit() => {
            let digits = b[q..].iter().take_while(|c| c.is_ascii_digit()).count();
            (digits <= 9 && matches!(b.get(q + digits), Some(b'.' | b')')))
                .then_some(q + digits + 1)
        }
        _ => None,
    };
    if let Some(m) = marker {
        let ws = blanks(m);
        if ws > 0 {
            if let Some(h) = hash_run(b, m + ws) {
                return Some(h);
            }
        }
    }
    hash_run(b, p + spaces(p, 3))
}

/// `#{1,6} .+` at `at`.
fn hash_run(b: &[u8], at: usize) -> Option<(usize, u8, usize)> {
    let n = b[at.min(b.len())..]
        .iter()
        .take_while(|&&c| c == b'#')
        .count();
    if !(1..=6).contains(&n) || b.get(at + n) != Some(&b' ') || at + n + 1 >= b.len() {
        return None;
    }
    Some((at, n as u8, at + n + 1))
}

#[cfg(test)]
pub(crate) static HEADING_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?: {0,3}> ?)*(?:[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+)? {0,3}(?<starter>#{1,6}) (?<text>.+)")
        .expect("heading regex")
});

// ---------------------------------------------------------------------------------------
// Link reference definitions (CommonMark 4.7)
// ---------------------------------------------------------------------------------------

/// Collapse runs of whitespace to single spaces and trim.
pub(crate) fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for part in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

/// Index of the `\n` ending the line containing `pos`, or `bytes.len()`.
fn end_of_line(bytes: &[u8], pos: usize) -> usize {
    let pos = pos.min(bytes.len());
    memchr(b'\n', &bytes[pos..]).map_or(bytes.len(), |p| pos + p)
}

fn is_blank(line: &[u8]) -> bool {
    line.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

/// Fence opener as seen from paragraph continuation (up to three spaces of indent).
fn para_fence_open(line: &[u8]) -> bool {
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let Some(&ch) = rest.first() else {
        return false;
    };
    if ch != b'`' && ch != b'~' {
        return false;
    }
    let n = rest.iter().take_while(|&&b| b == ch).count();
    n >= 3 && !(ch == b'`' && rest[n..].contains(&b'`'))
}

/// Whether the line starting at `pos` ends the paragraph a definition lives in: blank line,
/// code fence, ATX heading or block quote.
fn line_ends_paragraph(bytes: &[u8], pos: usize) -> bool {
    let line = &bytes[pos..end_of_line(bytes, pos)];
    if is_blank(line) || para_fence_open(line) {
        return true;
    }
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    if rest.first() == Some(&b'>') {
        return true;
    }
    let hashes = rest.iter().take_while(|&&b| b == b'#').count();
    (1..=6).contains(&hashes)
        && rest
            .get(hashes)
            .is_none_or(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

fn skip_spaces(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

/// If `i` is at a line ending (`\n` or `\r\n`), the index just after it.
fn at_line_ending(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes.get(i) {
        Some(b'\n') => Some(i + 1),
        Some(b'\r') if bytes.get(i + 1) == Some(&b'\n') => Some(i + 2),
        _ => None,
    }
}

/// Parse a definition whose `[` is at `start`.
pub(crate) fn parse_def(text: &str, start: usize) -> Option<RawLinkRefDef> {
    let bytes = text.as_bytes();
    let len = bytes.len();

    let label_start = start + 1;
    let mut i = label_start;
    let mut has_content = false;
    loop {
        if i >= len || i - label_start > MAX_LABEL_LEN {
            return None;
        }
        match bytes[i] {
            b'\\' => {
                has_content = true;
                i += if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) {
                    2
                } else {
                    1
                };
            }
            b'[' => return None,
            b']' => break,
            b'\n' => {
                if i + 1 >= len || line_ends_paragraph(bytes, i + 1) {
                    return None;
                }
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            _ => {
                has_content = true;
                i += 1;
            }
        }
    }
    let label = text.get(label_start..i)?;
    if !has_content || label.starts_with('^') {
        // `[^x]:` is a footnote definition.
        return None;
    }
    i += 1;
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;

    i = skip_spaces(bytes, i);
    if let Some(next) = at_line_ending(bytes, i) {
        if next >= len || line_ends_paragraph(bytes, next) {
            return None;
        }
        i = skip_spaces(bytes, next);
    }

    let (url, dest_end) = parse_destination(text, i)?;

    let after_dest = skip_spaces(bytes, dest_end);
    let (title, end) = if after_dest >= len || at_line_ending(bytes, after_dest).is_some() {
        let next_line_title = at_line_ending(bytes, after_dest)
            .filter(|&next| next < len && !line_ends_paragraph(bytes, next))
            .and_then(|next| parse_title_to_line_end(text, skip_spaces(bytes, next)));
        match next_line_title {
            Some((title, title_end)) => (Some(title), title_end),
            None => (None, dest_end),
        }
    } else {
        if after_dest == dest_end {
            return None;
        }
        let (title, title_end) = parse_title_to_line_end(text, after_dest)?;
        (Some(title), title_end)
    };

    Some(RawLinkRefDef {
        span: start..end,
        label: collapse_whitespace(label),
        url,
        title,
    })
}

fn parse_destination(text: &str, i: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(i) == Some(&b'<') {
        let mut j = i + 1;
        loop {
            match bytes.get(j)? {
                b'>' => return Some((text.get(i + 1..j)?.to_string(), j + 1)),
                b'<' | b'\n' => return None,
                b'\\' if bytes.get(j + 1).is_some_and(u8::is_ascii_punctuation) => j += 2,
                _ => j += 1,
            }
        }
    }

    let mut j = i;
    let mut depth = 0usize;
    while let Some(&b) = bytes.get(j) {
        match b {
            b'\\' if bytes.get(j + 1).is_some_and(u8::is_ascii_punctuation) => j += 2,
            b'(' => {
                depth += 1;
                j += 1;
            }
            b')' if depth == 0 => break,
            b')' => {
                depth -= 1;
                j += 1;
            }
            b if b.is_ascii_whitespace() || b.is_ascii_control() => break,
            _ => j += 1,
        }
    }
    if j == i || depth != 0 {
        return None;
    }
    Some((text.get(i..j)?.to_string(), j))
}

/// A title at `i` followed only by whitespace to the end of its line.
fn parse_title_to_line_end(text: &str, i: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let open = *bytes.get(i)?;
    let close = match open {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        _ => return None,
    };
    let mut j = i + 1;
    loop {
        let b = *bytes.get(j)?;
        if b == close {
            break;
        }
        match b {
            b'\\' if bytes.get(j + 1).is_some_and(u8::is_ascii_punctuation) => j += 2,
            b'(' if open == b'(' => return None,
            b'\n' => {
                if j + 1 >= bytes.len() || is_blank(&bytes[j + 1..end_of_line(bytes, j + 1)]) {
                    return None;
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    let end = j + 1;
    if !is_blank(&bytes[end..end_of_line(bytes, end)]) {
        return None;
    }
    Some((text.get(i + 1..j)?.to_string(), end))
}
