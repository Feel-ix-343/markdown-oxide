//! CommonMark link reference definition parsing (spec §4.7).
//!
//! A definition may wrap across lines:
//!
//! ```text
//! [label]:
//!   https://example.com/long/url
//!   "Optional title"
//! ```
//!
//! The parser is a single forward scan over the text: candidate lines are the ones that
//! start (after up to three spaces) with `[`, and each attempt only looks ahead within the
//! current paragraph, so the cost is linear in the size of the text for ordinary input.
//! Definitions inside fenced code blocks are skipped.

use std::ops::Range;

/// Maximum label length allowed by CommonMark.
const MAX_LABEL_LEN: usize = 999;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedLinkRefDef {
    /// Byte span from the opening `[` to the end of the destination or title.
    pub span: Range<usize>,
    /// The label as written, with internal whitespace collapsed to single spaces.
    pub label: String,
    pub url: String,
    pub title: Option<String>,
}

/// Normalizes a label for matching: case-insensitive, whitespace collapsed.
pub(crate) fn normalize_label(label: &str) -> String {
    collapse_whitespace(label).to_lowercase()
}

pub(super) fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses every link reference definition in `text`, in document order.
pub(super) fn parse_link_ref_defs(text: &str) -> Vec<ParsedLinkRefDef> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut defs = Vec::new();
    let mut line_start = 0;
    // (fence char, fence length) of the currently open fenced code block.
    let mut fence: Option<(u8, usize)> = None;

    while line_start < len {
        let line_end = line_end(bytes, line_start);
        let line = &bytes[line_start..line_end];

        if let Some((ch, n)) = fence {
            if is_fence_close(line, ch, n) {
                fence = None;
            }
            line_start = line_end + 1;
            continue;
        }
        if let Some(open) = fence_open(line) {
            fence = Some(open);
            line_start = line_end + 1;
            continue;
        }

        let indent = line.iter().take_while(|&&b| b == b' ').count();
        if indent <= 3 && line.get(indent) == Some(&b'[') {
            if let Some(def) = parse_def(text, line_start + indent) {
                // Everything after the definition on its last line is whitespace.
                line_start = self::line_end(bytes, def.span.end) + 1;
                defs.push(def);
                continue;
            }
        }

        line_start = line_end + 1;
    }

    defs
}

/// Index of the `\n` ending the line containing `pos`, or `bytes.len()`.
fn line_end(bytes: &[u8], pos: usize) -> usize {
    bytes[pos..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |p| pos + p)
}

fn is_blank(line: &[u8]) -> bool {
    line.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

fn fence_open(line: &[u8]) -> Option<(u8, usize)> {
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let ch = *rest.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let n = rest.iter().take_while(|&&b| b == ch).count();
    if n < 3 {
        return None;
    }
    if ch == b'`' && rest[n..].contains(&b'`') {
        return None;
    }
    Some((ch, n))
}

fn is_fence_close(line: &[u8], ch: u8, open_len: usize) -> bool {
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let n = rest.iter().take_while(|&&b| b == ch).count();
    n >= open_len && is_blank(&rest[n..])
}

/// Whether the line starting at `pos` would end the paragraph a definition lives in, so a
/// definition cannot continue onto it: a blank line, a code fence, an ATX heading or a
/// block quote.
fn line_ends_paragraph(bytes: &[u8], pos: usize) -> bool {
    let line = &bytes[pos..line_end(bytes, pos)];
    if is_blank(line) || fence_open(line).is_some() {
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

/// If `i` is at a line ending (`\n` or `\r\n`), returns the index just after it.
fn at_line_ending(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes.get(i) {
        Some(b'\n') => Some(i + 1),
        Some(b'\r') if bytes.get(i + 1) == Some(&b'\n') => Some(i + 2),
        _ => None,
    }
}

fn parse_def(text: &str, start: usize) -> Option<ParsedLinkRefDef> {
    let bytes = text.as_bytes();
    let len = bytes.len();

    // Label: `[` ... `]`, no unescaped brackets, no blank line, at least one non-space.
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
    let label = &text[label_start..i];
    if !has_content || label.starts_with('^') {
        // `[^x]:` is a footnote definition.
        return None;
    }
    i += 1; // `]`
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;

    // Optional spaces/tabs, including up to one line ending.
    i = skip_spaces(bytes, i);
    if let Some(next) = at_line_ending(bytes, i) {
        if next >= len || line_ends_paragraph(bytes, next) {
            return None;
        }
        i = skip_spaces(bytes, next);
    }

    // Destination.
    let (url, dest_end) = parse_destination(text, i)?;

    // Title: on the same line (then it must parse), or on the next line (optional).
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
            // A title must be separated from the destination by whitespace.
            return None;
        }
        let (title, title_end) = parse_title_to_line_end(text, after_dest)?;
        (Some(title), title_end)
    };

    Some(ParsedLinkRefDef {
        span: start..end,
        label: collapse_whitespace(label),
        url,
        title,
    })
}

/// Parses a destination at `i`, returning it and the index just past it.
fn parse_destination(text: &str, i: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(i) == Some(&b'<') {
        let mut j = i + 1;
        loop {
            match bytes.get(j)? {
                b'>' => return Some((text[i + 1..j].to_string(), j + 1)),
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
    Some((text[i..j].to_string(), j))
}

/// Parses a title at `i` that must be followed only by whitespace up to the end of its
/// line. Returns the title text and the index just past the closing delimiter.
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
                if j + 1 >= bytes.len() || is_blank(&bytes[j + 1..line_end(bytes, j + 1)]) {
                    return None;
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    let end = j + 1;
    let rest_end = line_end(bytes, end);
    if !is_blank(&bytes[end..rest_end]) {
        return None;
    }
    Some((text[i + 1..j].to_string(), end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(text: &str) -> Vec<(String, String, Option<String>)> {
        parse_link_ref_defs(text)
            .into_iter()
            .map(|d| (d.label, d.url, d.title))
            .collect()
    }

    fn def(label: &str, url: &str, title: Option<&str>) -> (String, String, Option<String>) {
        (label.into(), url.into(), title.map(Into::into))
    }

    #[test]
    fn single_line() {
        assert_eq!(
            labels("[foo]: /url \"title\"\n[bar]: https://example.com"),
            vec![
                def("foo", "/url", Some("title")),
                def("bar", "https://example.com", None)
            ]
        );
    }

    #[test]
    fn destination_on_next_line() {
        let text = "See [ref].\n\n[ref]:\n  https://example.com/long\n";
        let parsed = parse_link_ref_defs(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].url, "https://example.com/long");
        assert_eq!(
            &text[parsed[0].span.clone()],
            "[ref]:\n  https://example.com/long"
        );
    }

    #[test]
    fn destination_and_title_on_own_lines() {
        assert_eq!(
            labels("[label]:\n  https://example.com/long/url\n  \"Optional title\"\n"),
            vec![def(
                "label",
                "https://example.com/long/url",
                Some("Optional title")
            )]
        );
    }

    #[test]
    fn title_on_next_line_all_delimiters() {
        assert_eq!(
            labels("[a]: /a\n  'single'\n[b]: /b\n\"double\"\n[c]: /c\n   (paren)"),
            vec![
                def("a", "/a", Some("single")),
                def("b", "/b", Some("double")),
                def("c", "/c", Some("paren")),
            ]
        );
    }

    #[test]
    fn multi_line_title() {
        assert_eq!(
            labels("[a]: /url '\ntitle\nline2\n'"),
            vec![def("a", "/url", Some("\ntitle\nline2\n"))]
        );
    }

    #[test]
    fn invalid_title_on_next_line_keeps_definition() {
        let text = "[foo]: /url\n\"title\" ok\n";
        let parsed = parse_link_ref_defs(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, None);
        assert_eq!(&text[parsed[0].span.clone()], "[foo]: /url");
    }

    #[test]
    fn invalid_title_on_same_line_is_not_a_definition() {
        assert!(labels("[foo]: /url \"title\" ok").is_empty());
        assert!(labels("[foo]: <bar>(baz)").is_empty());
    }

    #[test]
    fn angle_destinations() {
        assert_eq!(
            labels("[a]: <my url>\n[b]:\n  <https://x.y/z> \"t\"\n[c]: <>"),
            vec![
                def("a", "my url", None),
                def("b", "https://x.y/z", Some("t")),
                def("c", "", None)
            ]
        );
        assert!(labels("[a]: <bad\nurl>").is_empty());
    }

    #[test]
    fn wrapped_label() {
        assert_eq!(
            labels("[Foo\n  bar]: /url"),
            vec![def("Foo bar", "/url", None)]
        );
    }

    #[test]
    fn blank_line_breaks_definition() {
        assert!(labels("[foo]:\n\n/url").is_empty());
        assert!(labels("[foo\n\nbar]: /url").is_empty());
        // A blank line before a would-be title ends the definition at the destination.
        assert_eq!(
            labels("[foo]: /url\n\n\"title\""),
            vec![def("foo", "/url", None)]
        );
    }

    #[test]
    fn inside_code_fence_ignored() {
        let text = "```\n[a]:\n  /in-fence\n```\n~~~~\n[b]: /x\n~~~~\n[c]:\n  /out";
        assert_eq!(labels(text), vec![def("c", "/out", None)]);
    }

    #[test]
    fn fence_does_not_become_destination() {
        assert!(labels("[a]:\n```\ncode\n```").is_empty());
    }

    #[test]
    fn indentation_limit() {
        assert_eq!(labels("   [a]: /a"), vec![def("a", "/a", None)]);
        assert!(labels("    [a]: /a").is_empty());
    }

    #[test]
    fn footnotes_and_non_definitions_ignored() {
        assert!(labels("[^1]: a footnote").is_empty());
        assert!(labels("[]: /url").is_empty());
        assert!(labels("[ ]: /url").is_empty());
        assert!(labels("[a]:").is_empty());
        assert!(labels("[a] : /url").is_empty());
    }

    #[test]
    fn escapes_and_parens() {
        assert_eq!(
            labels("[a\\]b]: /url(with(parens))\n[c]: /x\\)y\n[d]: /x\\ y"),
            vec![
                def("a\\]b", "/url(with(parens))", None),
                def("c", "/x\\)y", None)
            ]
        );
    }

    #[test]
    fn crlf_line_endings() {
        assert_eq!(
            labels("[a]:\r\n  /url\r\n  'title'\r\n"),
            vec![def("a", "/url", Some("title"))]
        );
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_label("  Foo \n\t BAR "), "foo bar");
    }
}
