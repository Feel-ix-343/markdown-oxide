//! Document formatting (`textDocument/formatting` and `textDocument/rangeFormatting`).
//!
//! Ported verbatim from `main`'s `src/format.rs` (#624): a pure function of the document
//! text and the `format_*` settings. It does its own line classification rather than reuse
//! `parse/`'s code ranges, so its output is byte-for-byte `main`'s.
//!
//! This is a deliberately small, conservative, line-based formatter. It only
//! ever changes *whitespace and line structure* (plus, opt-in, the bullet
//! character of unordered list items). It never rewrites inline content, so
//! Obsidian syntax — `[[wikilinks]]`, `![[embeds]]`, `^block-ids`, `#tags`,
//! callouts, `%%comments%%`, `==highlights==` — cannot be damaged.
//!
//! Regions that are passed through byte-for-byte:
//! - YAML frontmatter at the top of the file
//! - fenced code blocks (``` and ~~~, also inside callouts / blockquotes)
//! - Obsidian `%% … %%` comments and HTML `<!-- … -->` comments
//! - `$$ … $$` math blocks
//!
//! Every line that opens, closes or sits inside such a region is left alone.
//!
//! Rules (each can be switched off in the settings):
//! - trim trailing whitespace (a Markdown hard break of 2+ spaces is kept as
//!   exactly two spaces)
//! - collapse runs of blank lines to at most `max_blank_lines`
//! - surround ATX headings (`# Heading`) with blank lines
//! - end the file with exactly one newline
//! - optionally normalise unordered list bullets to one character
//!
//! See the commit introducing this module for why this is built in rather than
//! reusing rumdl or shelling out to an external formatter.

use tower_lsp::lsp_types::{Position, Range, TextEdit};

use crate::config::Settings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    pub trim_trailing_whitespace: bool,
    pub final_newline: bool,
    /// Maximum number of consecutive blank lines; `0` disables collapsing.
    pub max_blank_lines: usize,
    pub heading_blank_lines: bool,
    /// Normalise unordered list bullets to this character; `None` keeps them.
    pub list_marker: Option<char>,
}

impl Default for FormatOptions {
    fn default() -> Self {
        FormatOptions {
            trim_trailing_whitespace: true,
            final_newline: true,
            max_blank_lines: 1,
            heading_blank_lines: true,
            list_marker: None,
        }
    }
}

impl FormatOptions {
    pub fn from_settings(settings: &Settings) -> Self {
        FormatOptions {
            trim_trailing_whitespace: settings.format_trim_trailing_whitespace,
            final_newline: settings.format_final_newline,
            max_blank_lines: settings.format_max_blank_lines,
            heading_blank_lines: settings.format_heading_blank_lines,
            list_marker: match settings.format_list_marker.trim() {
                "-" => Some('-'),
                "*" => Some('*'),
                "+" => Some('+'),
                _ => None, // "keep" or anything unrecognised
            },
        }
    }
}

/// Format the whole document. Returns `None` when nothing changes.
pub fn format_document(text: &str, options: &FormatOptions) -> Option<Vec<TextEdit>> {
    let (old, new) = format_chunks(text, options, None);
    chunk_edits(&old, &new)
}

/// Format only the lines touched by `range`. The whole document is still
/// scanned so that code blocks, comments and frontmatter are recognised.
pub fn format_range(text: &str, range: Range, options: &FormatOptions) -> Option<Vec<TextEdit>> {
    let mut end_line = range.end.line as usize;
    // A selection ending at column 0 of a line does not include that line.
    if range.end.character == 0 && range.end.line > range.start.line {
        end_line -= 1;
    }
    let (old, new) = format_chunks(text, options, Some((range.start.line as usize, end_line)));
    chunk_edits(&old, &new)
}

/// Format `text`, optionally restricting changes to the inclusive line range
/// `only_lines`. Lines outside it are emitted unchanged.
#[cfg(test)]
pub fn format_text(
    text: &str,
    options: &FormatOptions,
    only_lines: Option<(usize, usize)>,
) -> String {
    format_chunks(text, options, only_lines).1.concat()
}

/// Split `text` into its lines (each with its line ending) and compute, for
/// every input line, the text it becomes (empty when the line is removed,
/// several lines when blank lines are inserted before it).
fn format_chunks<'a>(
    text: &'a str,
    options: &FormatOptions,
    only_lines: Option<(usize, usize)>,
) -> (Vec<&'a str>, Vec<String>) {
    let old: Vec<&str> = text.split_inclusive('\n').collect();
    if old.is_empty() {
        return (old, Vec::new());
    }

    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let had_final_newline = text.ends_with('\n');
    let lines: Vec<&str> = old
        .iter()
        .map(|c| c.strip_suffix('\n').unwrap_or(c))
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let kinds = classify(&lines);
    let formatted = format_lines(&lines, &kinds, options);
    let in_scope = |i: usize| only_lines.is_none_or(|(start, end)| i >= start && i <= end);

    let mut pieces: Vec<Option<Vec<String>>> = formatted
        .into_iter()
        .enumerate()
        .map(|(i, out)| in_scope(i).then_some(out))
        .collect();

    let last = lines.len() - 1;
    let final_newline_rule = options.final_newline && in_scope(last);
    if final_newline_rule {
        // Drop blank lines at the end of the file, staying inside the scope
        // and stopping at verbatim lines (e.g. blank lines of a code block
        // that runs to the end of the file).
        for (piece, kind) in pieces.iter_mut().zip(&kinds).rev() {
            let Some(out) = piece else { break };
            if *kind == LineKind::Verbatim {
                break;
            }
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            if !out.is_empty() {
                break;
            }
        }
    }

    let mut new: Vec<String> = pieces
        .iter()
        .zip(&old)
        .map(|(piece, orig)| match piece {
            Some(out) => out.iter().map(|l| format!("{l}{eol}")).collect(),
            None => orig.to_string(),
        })
        .collect();

    let end_with_newline = if final_newline_rule {
        true
    } else {
        had_final_newline
    };
    if !end_with_newline && pieces[last].is_some() {
        if let Some(chunk) = new.iter_mut().rev().find(|c| !c.is_empty()) {
            chunk.truncate(chunk.len() - eol.len());
        }
    }

    (old, new)
}

/// One edit per run of changed input lines, so editors keep cursors, marks
/// and folds on the lines that did not change.
///
/// Every edit boundary is the start of a line. The end of a document without
/// a final newline is written as the start of the (non-existent) next line:
/// the usual LSP convention for end-of-document. Clients clamp it (VS Code,
/// Helix), and Neovim then also drops the empty last line it would otherwise
/// keep when 'fixeol' adds its own newline on write. Ending the edit at the
/// end of the last line instead left an extra blank line in Neovim.
fn chunk_edits(old: &[&str], new: &[String]) -> Option<Vec<TextEdit>> {
    let mut edits = Vec::new();
    let mut i = 0;
    while i < old.len() {
        if new[i] == old[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < old.len() && new[i] != old[i] {
            i += 1;
        }
        // A line that only gains blank lines before it (e.g. after a heading)
        // becomes a pure insertion: drop unchanged whole lines from the end.
        let mut end = i;
        let mut new_text = new[start..i].concat();
        while end > start {
            let tail = old[end - 1];
            let Some(rest) = new_text.strip_suffix(tail) else {
                break;
            };
            if !(rest.is_empty() || rest.ends_with('\n')) {
                break;
            }
            new_text.truncate(rest.len());
            end -= 1;
        }
        edits.push(TextEdit {
            range: Range::new(Position::new(start as u32, 0), Position::new(end as u32, 0)),
            new_text,
        });
    }
    (!edits.is_empty()).then_some(edits)
}

/// What kind of region a line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    /// Must be emitted byte-for-byte.
    Verbatim,
    Normal,
}

#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: char,
    len: usize,
    /// Number of `>` markers before the opener. Only a closer at the same
    /// depth ends the fence; a line with fewer markers ends the quote and with
    /// it the fence; a line with more is literal code.
    quote_depth: usize,
}

/// Classify every line, marking frontmatter, fenced code, comments and math
/// blocks as verbatim.
fn classify(lines: &[&str]) -> Vec<LineKind> {
    let mut kinds = vec![LineKind::Normal; lines.len()];

    // Frontmatter: only when the very first line is `---` and a closing
    // `---`/`...` exists (otherwise Obsidian does not treat it as frontmatter).
    let mut start = 0;
    if lines.first().is_some_and(|l| l.trim_end() == "---") {
        if let Some(close) = lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| matches!(l.trim_end(), "---" | "..."))
            .map(|(i, _)| i)
        {
            for kind in kinds.iter_mut().take(close + 1) {
                *kind = LineKind::Verbatim;
            }
            start = close + 1;
        }
    }

    let mut fence: Option<Fence> = None;
    let mut in_obsidian_comment = false;
    let mut in_html_comment = false;
    let mut in_math = false;

    for i in start..lines.len() {
        let line = lines[i];

        if let Some(open) = fence {
            let (depth, _) = split_quote(line);
            if depth >= open.quote_depth {
                kinds[i] = LineKind::Verbatim;
                if depth == open.quote_depth && is_closing_fence(line, open) {
                    fence = None;
                }
                continue;
            }
            // The quote holding the fence ended; this line is outside it.
            fence = None;
        }

        if in_obsidian_comment || in_html_comment || in_math {
            kinds[i] = LineKind::Verbatim;
        }

        // Comments and math are only recognised outside fenced code.
        let without_code = strip_inline_code(line);

        if !in_html_comment && !in_math {
            let count = without_code.matches("%%").count();
            if count > 0 {
                kinds[i] = LineKind::Verbatim;
                if count % 2 == 1 {
                    in_obsidian_comment = !in_obsidian_comment;
                }
            }
        }

        if !in_obsidian_comment && !in_math {
            if in_html_comment {
                if without_code.contains("-->") {
                    in_html_comment = false;
                }
            } else if let Some(pos) = without_code.rfind("<!--") {
                kinds[i] = LineKind::Verbatim;
                if !without_code[pos..].contains("-->") {
                    in_html_comment = true;
                }
            } else if without_code.contains("-->") {
                kinds[i] = LineKind::Verbatim;
            }
        }

        if !in_obsidian_comment && !in_html_comment {
            let count = without_code.matches("$$").count();
            if count > 0 {
                kinds[i] = LineKind::Verbatim;
                if count % 2 == 1 {
                    in_math = !in_math;
                }
            }
        }

        if !in_obsidian_comment && !in_html_comment && !in_math && kinds[i] == LineKind::Normal {
            if let Some(open) = opening_fence(line) {
                kinds[i] = LineKind::Verbatim;
                fence = Some(open);
            }
        }
    }

    mark_indented_code(lines, &mut kinds, start);
    kinds
}

/// Mark indented code blocks (4+ columns of indentation) as verbatim.
///
/// An indented line is code unless it continues a paragraph or belongs to a
/// list (nested items and continuations are indented too). When unsure, the
/// line is treated as code, because leaving it alone is always safe. Blank
/// lines between two code lines are part of the code.
fn mark_indented_code(lines: &[&str], kinds: &mut [LineKind], start: usize) {
    let mut in_list = false;
    let mut prev_is_text = false; // previous line is paragraph text
    let mut prev_blank = true;
    let mut in_code = false;
    let mut pending_blanks: Vec<usize> = Vec::new();

    for i in start..lines.len() {
        let line = lines[i];
        if kinds[i] == LineKind::Verbatim {
            in_code = false;
            pending_blanks.clear();
            prev_is_text = false;
            prev_blank = false;
            continue;
        }
        if is_blank(line) {
            if in_code {
                pending_blanks.push(i);
            }
            prev_is_text = false;
            prev_blank = true;
            continue;
        }

        let indent = indent_columns(line);
        if indent >= 4 && (in_code || (!in_list && !prev_is_text)) {
            kinds[i] = LineKind::Verbatim;
            for &b in &pending_blanks {
                kinds[b] = LineKind::Verbatim;
            }
            pending_blanks.clear();
            in_code = true;
            continue;
        }

        in_code = false;
        pending_blanks.clear();
        let content = line.trim_start();
        if indent < 4 && list_marker_len(content).is_some() {
            in_list = true;
        } else if indent == 0 && (prev_blank || is_atx_heading(content)) {
            // A paragraph or heading after a blank line ends any list.
            in_list = false;
        }
        prev_is_text = !is_atx_heading(content);
        prev_blank = false;
    }
}

fn indent_columns(line: &str) -> usize {
    let mut cols = 0;
    for c in line.chars() {
        match c {
            ' ' => cols += 1,
            '\t' => cols += 4 - cols % 4,
            _ => break,
        }
    }
    cols
}

/// Length of a list marker plus its following space (`- `, `* `, `+ `,
/// `1. `, `12) `) at the start of `s`, if any.
fn list_marker_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let marker_end = match b.first()? {
        b'-' | b'*' | b'+' => 1,
        b'0'..=b'9' => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 9 || !matches!(b.get(digits), Some(b'.') | Some(b')')) {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    match b.get(marker_end) {
        Some(b' ') | Some(b'\t') => {
            let spaces = b[marker_end..]
                .iter()
                .take_while(|c| **c == b' ' || **c == b'\t')
                .count();
            Some(marker_end + spaces)
        }
        _ => None,
    }
}

/// Remove `inline code` spans so that `%%` or `$$` inside them are ignored.
fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for c in line.chars() {
        if c == '`' {
            in_code = !in_code;
            continue;
        }
        if !in_code {
            out.push(c);
        }
    }
    // An unmatched backtick is not a code span; fall back to the raw line.
    if in_code {
        line.to_string()
    } else {
        out
    }
}

/// Count and strip leading indentation and blockquote/callout markers
/// (`> > `), returning the quote depth and the rest of the line.
fn split_quote(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line.trim_start();
    while let Some(after) = rest.strip_prefix('>') {
        depth += 1;
        rest = after.trim_start();
    }
    (depth, rest)
}

fn opening_fence(line: &str) -> Option<Fence> {
    let (quote_depth, mut content) = split_quote(line);
    // A list item may start with a fence: `- ```lang`, `1. ~~~`.
    while let Some(len) = list_marker_len(content) {
        content = content[len..].trim_start();
    }
    let marker = content.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = content.chars().take_while(|c| *c == marker).count();
    if len < 3 {
        return None;
    }
    // A backtick fence's info string may not contain backticks.
    if marker == '`' && content[len..].contains('`') {
        return None;
    }
    Some(Fence {
        marker,
        len,
        quote_depth,
    })
}

fn is_closing_fence(line: &str, open: Fence) -> bool {
    let (_, content) = split_quote(line);
    let len = content.chars().take_while(|c| *c == open.marker).count();
    len >= open.len && content[len..].trim().is_empty()
}

/// ATX heading at the start of the line: `#`×1–6 followed by a space/tab or
/// end of line. `#tag` (no space) is an Obsidian tag, not a heading.
fn is_atx_heading(line: &str) -> bool {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    (1..=6).contains(&hashes)
        && line[hashes..]
            .chars()
            .next()
            .is_none_or(|c| c == ' ' || c == '\t')
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn trim_trailing(line: &str, keep_hard_break: bool) -> String {
    let trimmed = line.trim_end();
    if trimmed.is_empty() {
        return String::new();
    }
    let trailing = &line[trimmed.len()..];
    if keep_hard_break && trailing.len() >= 2 && trailing.chars().all(|c| c == ' ') {
        format!("{trimmed}  ")
    } else {
        trimmed.to_string()
    }
}

/// Replace the bullet of an unordered list item (`* item` → `- item`).
fn normalize_list_marker(line: &str, marker: char) -> Option<String> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = line.split_at(indent_len);
    let mut chars = rest.chars();
    let bullet = chars.next()?;
    if !matches!(bullet, '-' | '*' | '+') || bullet == marker {
        return None;
    }
    let after = chars.as_str();
    if !(after.starts_with(' ') || after.starts_with('\t')) {
        return None;
    }
    // `* * *` / `- - -` is a thematic break, not a list item.
    if rest.chars().all(|c| c == bullet || c == ' ' || c == '\t')
        && rest.chars().filter(|c| *c == bullet).count() >= 3
    {
        return None;
    }
    Some(format!("{indent}{marker}{after}"))
}

/// Format each line; the result has one entry per input line holding the
/// line(s) it becomes (empty when the line is removed).
fn format_lines(lines: &[&str], kinds: &[LineKind], options: &FormatOptions) -> Vec<Vec<String>> {
    let mut result: Vec<Vec<String>> = Vec::with_capacity(lines.len());

    // State of the output emitted so far.
    let mut emitted_any = false;
    let mut blank_run = 0usize;
    let mut prev_was_heading = false;
    let mut prev_was_verbatim = false;

    for (i, line) in lines.iter().enumerate() {
        let mut out: Vec<String> = Vec::new();

        if kinds[i] == LineKind::Verbatim {
            // A heading directly followed by a code block etc. still gets its
            // blank line after it.
            if prev_was_heading && options.heading_blank_lines {
                out.push(String::new());
            }
            out.push(line.to_string());
            result.push(out);
            emitted_any = true;
            blank_run = 0;
            prev_was_heading = false;
            prev_was_verbatim = true;
            continue;
        }

        if is_blank(line) {
            blank_run += 1;
            let keep = options.max_blank_lines == 0 || blank_run <= options.max_blank_lines;
            if keep {
                out.push(if options.trim_trailing_whitespace {
                    String::new()
                } else {
                    line.to_string()
                });
            }
            result.push(out);
            emitted_any = true;
            prev_was_heading = false;
            prev_was_verbatim = false;
            continue;
        }

        let heading = is_atx_heading(line);

        if options.heading_blank_lines {
            let after_frontmatter =
                i > 0 && prev_was_verbatim && i == frontmatter_end(kinds, lines);
            if (heading && emitted_any && blank_run == 0 && !after_frontmatter) || prev_was_heading
            {
                out.push(String::new());
            }
        }

        let mut text = if options.trim_trailing_whitespace {
            // Trailing spaces after a heading never form a hard break.
            trim_trailing(line, !heading)
        } else {
            line.to_string()
        };

        if let Some(marker) = options.list_marker {
            if let Some(normalized) = normalize_list_marker(&text, marker) {
                text = normalized;
            }
        }

        out.push(text);
        result.push(out);
        emitted_any = true;
        blank_run = 0;
        prev_was_heading = heading;
        prev_was_verbatim = false;
    }

    result
}

/// Index of the first line after the frontmatter, or 0 if there is none.
fn frontmatter_end(kinds: &[LineKind], lines: &[&str]) -> usize {
    if lines.first().is_some_and(|l| l.trim_end() == "---") && kinds[0] == LineKind::Verbatim {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| matches!(l.trim_end(), "---" | "..."))
            .map(|(i, _)| i + 1)
            .unwrap_or(0)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(text: &str) -> String {
        format_text(text, &FormatOptions::default(), None)
    }

    fn apply(text: &str, edits: &[TextEdit]) -> String {
        // Edits from this module never overlap; apply back to front.
        let mut out = text.to_string();
        let offset = |pos: Position, s: &str| -> usize {
            let mut off = 0;
            for (i, line) in s.split_inclusive('\n').enumerate() {
                if i as u32 == pos.line {
                    let mut units = 0;
                    for (b, c) in line.char_indices() {
                        if units >= pos.character {
                            return off + b;
                        }
                        units += c.len_utf16() as u32;
                    }
                    return off + line.len();
                }
                off += line.len();
            }
            s.len()
        };
        let mut edits = edits.to_vec();
        edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
        for e in edits {
            let (s, t) = (offset(e.range.start, &out), offset(e.range.end, &out));
            out.replace_range(s..t, &e.new_text);
        }
        out
    }

    #[test]
    fn fixes_ordinary_markdown_issues() {
        let input = "# Title\nIntro text   \nmore text\t\n\n\n\nSecond paragraph\n## Section  \n- item\n\n\n";
        let expected =
            "# Title\n\nIntro text  \nmore text\n\nSecond paragraph\n\n## Section\n\n- item\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn adds_final_newline() {
        assert_eq!(fmt("text"), "text\n");
        assert_eq!(fmt(""), "");
    }

    #[test]
    fn formatting_is_idempotent() {
        let input = "# Title\nIntro text   \n\n\n\nSecond\n## Section  \n- item\n";
        let once = fmt(input);
        assert_eq!(fmt(&once), once);
    }

    #[test]
    fn preserves_crlf() {
        assert_eq!(
            fmt("# A\r\ntext  \r\n\r\n\r\nmore \r\n"),
            "# A\r\n\r\ntext  \r\n\r\nmore\r\n"
        );
    }

    #[test]
    fn list_marker_normalisation_is_opt_in() {
        let input = "* one\n+ two\n  * nested\n- three\n* * *\n*emphasis*\n";
        assert_eq!(fmt(input), input);

        let options = FormatOptions {
            list_marker: Some('-'),
            ..Default::default()
        };
        assert_eq!(
            format_text(input, &options, None),
            "- one\n- two\n  - nested\n- three\n* * *\n*emphasis*\n"
        );
    }

    #[test]
    fn rules_can_be_disabled() {
        let options = FormatOptions {
            trim_trailing_whitespace: false,
            final_newline: false,
            max_blank_lines: 0,
            heading_blank_lines: false,
            list_marker: None,
        };
        let input = "# A\ntext   \n\n\n\nmore";
        assert_eq!(format_text(input, &options, None), input);
    }

    /// The Obsidian constructs that must never be touched. Every line here is
    /// already "clean" by the formatter's rules, so the whole block has to come
    /// back byte-for-byte identical — even with every rule enabled.
    // Built with escapes because trailing whitespace inside verbatim
    // regions is part of what must survive.
    const OBSIDIAN: &str = concat!(
        "---\n",
        "tags: [a, b]\n",
        "aliases:\n",
        "  - Foo   \n",
        "  - Bar\n",
        "\n",
        "\n",
        "---\n",
        "Some text with [[Wikilink]] and [[Other Note#Heading|alias]] and [[Note#^block-id]].\n",
        "An embed ![[embed.png|300]] and ![[Note#Heading]] and ![[Note#^abc123]].\n",
        "A block paragraph ^block-id\n",
        "#tag at start of line\n",
        "#nested/tag and #another and #tag_with-dashes\n",
        "##not-a-heading-or-tag\n",
        "\n",
        "> [!note] Callout title\n",
        "> Callout body with [[link]] and #tag\n",
        ">\n",
        "> * star item inside a callout\n",
        "\n",
        "> [!warning]- Folded callout\n",
        "> > nested quote\n",
        "\n",
        "%%\n",
        "multi-line comment   \n",
        "* weird list\n",
        "\n",
        "\n",
        "  ##heading-ish\n",
        "%%\n",
        "Inline %%hidden comment%% text.   \n",
        "Text with ==highlight== and a $inline$ formula.\n",
        "\n",
        "$$\n",
        "a   \n",
        "\n",
        "b\n",
        "$$\n",
        "\n",
        "```python\n",
        "x = 1   \n",
        "\n",
        "\n",
        "# not a heading\n",
        "* not a list\n",
        "```\n",
        "\n",
        "~~~\n",
        "tilde fence   \n",
        "~~~\n",
        "\n",
        "<!--\n",
        "html comment   \n",
        "\n",
        "\n",
        "-->\n",
        "\n",
        "- [ ] task with [[link]] ^task-id\n",
        "- [x] done task #tag\n",
        "\n",
        "^standalone-block-id\n",
    );

    #[test]
    fn obsidian_constructs_are_unchanged() {
        let every_rule = FormatOptions {
            list_marker: Some('-'),
            ..Default::default()
        };
        assert_eq!(format_text(OBSIDIAN, &every_rule, None), OBSIDIAN);
        assert_eq!(fmt(OBSIDIAN), OBSIDIAN);
        assert!(format_document(OBSIDIAN, &every_rule).is_none());
    }

    #[test]
    fn obsidian_constructs_survive_alongside_fixes() {
        // Dirty the document *around* the Obsidian constructs and check that
        // every construct is still present verbatim after formatting.
        let dirty = OBSIDIAN.replace(
            "A block paragraph ^block-id\n",
            "A block paragraph ^block-id\n\n\n\n# Heading\nbody \n",
        ) + "\n\n\n";
        let out = fmt(&dirty);
        for construct in [
            "[[Wikilink]]",
            "[[Other Note#Heading|alias]]",
            "[[Note#^block-id]]",
            "![[embed.png|300]]",
            "![[Note#Heading]]",
            "![[Note#^abc123]]",
            "A block paragraph ^block-id\n",
            "#tag at start of line\n",
            "#nested/tag and #another and #tag_with-dashes\n",
            "##not-a-heading-or-tag\n",
            "> [!note] Callout title\n> Callout body with [[link]] and #tag\n>\n> * star item inside a callout\n",
            "> [!warning]- Folded callout\n> > nested quote\n",
            "%%\nmulti-line comment   \n* weird list\n\n\n  ##heading-ish\n%%\n",
            "Inline %%hidden comment%% text.   \n",
            "==highlight==",
            "$$\na   \n\nb\n$$\n",
            "```python\nx = 1   \n\n\n# not a heading\n* not a list\n```\n",
            "<!--\nhtml comment   \n\n\n-->\n",
            "- [ ] task with [[link]] ^task-id\n",
            "\n^standalone-block-id\n",
        ] {
            assert!(out.contains(construct), "lost {construct:?} in:\n{out}");
        }
        // Frontmatter is the untouched prefix.
        assert!(out.starts_with("---\ntags: [a, b]\naliases:\n  - Foo   \n  - Bar\n\n\n---\n"));
        // And the dirt was cleaned up.
        assert!(out.contains("A block paragraph ^block-id\n\n# Heading\n\nbody\n"));
        assert!(out.ends_with("^standalone-block-id\n"));
    }

    // Regressions from the review of #624: code must never be touched.

    #[test]
    fn fence_opening_a_list_item_is_code() {
        let input = "- ```text\n  exact   \n  ```\n1. ~~~\n   kept   \n   ~~~\nafter \n";
        assert_eq!(
            fmt(input),
            "- ```text\n  exact   \n  ```\n1. ~~~\n   kept   \n   ~~~\nafter\n"
        );
    }

    #[test]
    fn quoted_fence_marker_inside_top_level_fence_is_literal() {
        let input = "```md\n> ```\ncode   \n```\n";
        assert_eq!(fmt(input), input);
    }

    #[test]
    fn quoted_fence_ends_with_its_quote() {
        let input = "> ```\n> code   \n\nafter \n";
        assert_eq!(fmt(input), "> ```\n> code   \n\nafter\n");
    }

    #[test]
    fn indented_code_is_untouched() {
        let options = FormatOptions {
            list_marker: Some('-'),
            ..Default::default()
        };
        let input = "para\n\n    * keep   \n\n\n    more   \n\nend \n";
        assert_eq!(
            format_text(input, &options, None),
            "para\n\n    * keep   \n\n\n    more   \n\nend\n"
        );
    }

    #[test]
    fn indented_list_items_and_continuations_are_still_formatted() {
        let options = FormatOptions {
            list_marker: Some('-'),
            ..Default::default()
        };
        assert_eq!(
            format_text("- a \n\t* b \n\n    * c \n", &options, None),
            "- a\n\t- b\n\n    - c\n"
        );
        assert_eq!(fmt("para\n    cont \n"), "para\n    cont\n");
    }

    #[test]
    fn code_block_running_to_eof_keeps_its_blank_lines() {
        let input = "```text\nhello\n\n\n";
        assert_eq!(fmt(input), input);
    }

    #[test]
    fn unclosed_frontmatter_is_not_frontmatter() {
        assert_eq!(fmt("---\ntext \n"), "---\ntext\n");
    }

    #[test]
    fn heading_after_frontmatter_needs_no_blank_line() {
        let input = "---\na: 1\n---\n# Title\n\nbody\n";
        assert_eq!(fmt(input), input);
    }

    #[test]
    fn document_edits_cover_only_changed_lines() {
        let input = "line one\nline two \nline three\n";
        let edits = format_document(input, &FormatOptions::default()).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.start, Position::new(1, 0));
        assert_eq!(edits[0].range.end, Position::new(2, 0));
        assert_eq!(edits[0].new_text, "line two\n");
        assert_eq!(apply(input, &edits), fmt(input));
    }

    #[test]
    fn edit_to_end_of_file_without_newline_ends_on_next_line() {
        let input = "x \n😀 [[Ünïcode]]";
        let edits = format_document(input, &FormatOptions::default()).unwrap();
        assert_eq!(edits[0].range.end, Position::new(2, 0));
        assert_eq!(apply(input, &edits), "x\n😀 [[Ünïcode]]\n");
    }

    #[test]
    fn one_edit_per_changed_hunk() {
        let input = "# Title\nkeep\nkeep\ntrailing \nkeep\n\n\n\nkeep\nend";
        let edits = format_document(input, &FormatOptions::default()).unwrap();
        // blank after heading, trailing space, extra blanks, final newline
        assert_eq!(edits.len(), 4);
        assert_eq!(
            edits[0].range,
            Range::new(Position::new(1, 0), Position::new(1, 0))
        );
        assert_eq!(edits[0].new_text, "\n");
        assert_eq!(apply(input, &edits), fmt(input));
    }

    #[test]
    fn edits_reproduce_full_format() {
        let dirty = OBSIDIAN.replace("#tag at start", "# H\nx  \t\n\n\n\n#tag at start") + "\n\n";
        let edits = format_document(&dirty, &FormatOptions::default()).unwrap();
        assert_eq!(apply(&dirty, &edits), fmt(&dirty));
    }

    #[test]
    fn range_formatting_only_touches_selected_lines() {
        let input = "a \nb \nc \nd ";
        let range = Range {
            start: Position::new(1, 0),
            end: Position::new(2, 1),
        };
        let edits = format_range(input, range, &FormatOptions::default()).unwrap();
        assert_eq!(apply(input, &edits), "a \nb\nc\nd ");
    }

    #[test]
    fn range_formatting_respects_code_blocks_above_the_range() {
        let input = "```\ncode   \n\n\n\nmore   \n```\n";
        let range = Range {
            start: Position::new(1, 0),
            end: Position::new(5, 0),
        };
        assert!(format_range(input, range, &FormatOptions::default()).is_none());
    }
}
