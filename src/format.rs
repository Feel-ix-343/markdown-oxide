//! Document formatting (`textDocument/formatting` and `textDocument/rangeFormatting`).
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
    let formatted = format_text(text, options, None);
    line_edits(text, &formatted)
}

/// Format only the lines touched by `range`. The whole document is still
/// scanned so that code blocks, comments and frontmatter are recognised.
pub fn format_range(text: &str, range: Range, options: &FormatOptions) -> Option<Vec<TextEdit>> {
    let mut end_line = range.end.line as usize;
    // A selection ending at column 0 of a line does not include that line.
    if range.end.character == 0 && range.end.line > range.start.line {
        end_line -= 1;
    }
    let formatted = format_text(text, options, Some((range.start.line as usize, end_line)));
    line_edits(text, &formatted)
}

/// Format `text`, optionally restricting changes to the inclusive line range
/// `only_lines`. Lines outside it are emitted unchanged.
pub fn format_text(
    text: &str,
    options: &FormatOptions,
    only_lines: Option<(usize, usize)>,
) -> String {
    if text.is_empty() {
        return String::new();
    }

    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let had_final_newline = text.ends_with('\n');
    let mut lines: Vec<&str> = text.split('\n').collect();
    if had_final_newline {
        lines.pop();
    }
    let lines: Vec<&str> = lines
        .into_iter()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let formatted = format_lines(&lines, options);
    let in_scope = |i: usize| only_lines.is_none_or(|(start, end)| i >= start && i <= end);

    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        if in_scope(i) {
            out_lines.extend(formatted[i].iter().cloned());
        } else {
            out_lines.push(line.to_string());
        }
    }

    let last_line_in_scope = in_scope(lines.len().saturating_sub(1));
    let final_newline_rule = options.final_newline && last_line_in_scope;

    if final_newline_rule {
        // Drop blank lines at the end of the file (outside verbatim regions;
        // format_lines never blanks a verbatim line, so a blank line here is
        // a real blank line).
        while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
            out_lines.pop();
        }
    }

    let mut out = out_lines.join(eol);
    let end_with_newline = if final_newline_rule {
        !out.is_empty()
    } else {
        had_final_newline
    };
    if end_with_newline {
        out.push_str(eol);
    }
    out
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
            kinds[i] = LineKind::Verbatim;
            if is_closing_fence(line, open) {
                fence = None;
            }
            continue;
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

    kinds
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

/// Strip leading indentation and blockquote/callout markers (`> > `).
fn strip_container_prefix(line: &str) -> &str {
    let mut rest = line.trim_start();
    while let Some(after) = rest.strip_prefix('>') {
        rest = after.trim_start();
    }
    rest
}

fn opening_fence(line: &str) -> Option<Fence> {
    let content = strip_container_prefix(line);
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
    Some(Fence { marker, len })
}

fn is_closing_fence(line: &str, open: Fence) -> bool {
    let content = strip_container_prefix(line);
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
fn format_lines(lines: &[&str], options: &FormatOptions) -> Vec<Vec<String>> {
    let kinds = classify(lines);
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
                i > 0 && prev_was_verbatim && i == frontmatter_end(&kinds, lines);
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

/// Turn the formatted text into one edit per changed hunk of lines, so editors
/// keep cursors, marks and folds on the lines that did not change.
///
/// The formatter only edits lines in place and inserts or removes blank lines,
/// so a greedy alignment with one line of look-ahead finds the hunks. Each
/// hunk replaces whole lines and ends at a pair of equal lines, so applying
/// all edits always yields exactly `new`, whatever the alignment chooses.
pub fn line_edits(old: &str, new: &str) -> Option<Vec<TextEdit>> {
    if old == new {
        return None;
    }
    let o: Vec<&str> = old.split_inclusive('\n').collect();
    let n: Vec<&str> = new.split_inclusive('\n').collect();

    // Every edit boundary is the start of an old line. The end of a document
    // without a final newline is written as the start of the (non-existent)
    // next line: the usual LSP convention for end-of-document. Clients clamp it
    // (VS Code, Helix), and Neovim then also drops the empty last line it would
    // otherwise keep when 'fixeol' adds its own newline on write. Ending the
    // edit at the end of the last line instead left an extra blank line at the
    // end of the file in Neovim.
    let line_start = |i: usize| Position::new(i as u32, 0);

    let mut edits = Vec::new();
    let mut hunk: Option<(usize, usize)> = None;
    let (mut i, mut j) = (0, 0);
    let mut flush = |hunk: &mut Option<(usize, usize)>, i: usize, j: usize| {
        if let Some((i0, j0)) = hunk.take() {
            edits.push(TextEdit {
                range: Range {
                    start: line_start(i0),
                    end: line_start(i),
                },
                new_text: n[j0..j].concat(),
            });
        }
    };

    while i < o.len() || j < n.len() {
        if i < o.len() && j < n.len() && o[i] == n[j] {
            flush(&mut hunk, i, j);
            i += 1;
            j += 1;
            continue;
        }
        hunk.get_or_insert((i, j));
        if i >= o.len() {
            j += 1;
        } else if j >= n.len() {
            i += 1;
        } else if is_blank(n[j]) && n.get(j + 1) == Some(&o[i]) {
            j += 1; // blank line inserted
        } else if is_blank(o[i]) && {
            let next = (i..o.len()).find(|&k| !is_blank(o[k])).unwrap_or(o.len());
            o.get(next) == Some(&n[j])
        } {
            // a run of blank lines removed
            while i < o.len() && is_blank(o[i]) {
                i += 1;
            }
        } else {
            i += 1; // line changed in place
            j += 1;
        }
    }
    flush(&mut hunk, i, j);

    Some(edits)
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
