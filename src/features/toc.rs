//! Table-of-contents code action (issue #528), ported from `main`'s `src/toc.rs` (#628).
//!
//! Generates a nested list of wikilinks to every heading of the current
//! file, wrapped in `<!--toc:start-->` / `<!--toc:end-->` markers (the same
//! markers marksman uses), so an existing TOC can be found and regenerated
//! in place.
//!
//! ```markdown
//! <!--toc:start-->
//! - [[#Intro]]
//!   - [[#Details]]
//! - [[#Next]]
//! <!--toc:end-->
//! ```
//!
//! Headings come from the parsed document (`ParsedDoc::headings`), so headings inside code
//! blocks and frontmatter are already excluded.

use std::path::Path;

use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Position, Range, TextEdit, Url, WorkspaceEdit,
};

use super::Ctx;
use crate::model::ParsedDoc;
use crate::parse::heading_to_slug;

pub const TOC_START: &str = "<!--toc:start-->";
pub const TOC_END: &str = "<!--toc:end-->";

/// Line span (inclusive) of an existing TOC block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TocSpan {
    start_line: usize,
    end_line: usize,
}

/// One heading as the TOC sees it: `main`'s heading text (only the end trimmed) and level.
struct TocHeading {
    text: String,
    level: usize,
    line: usize,
}

fn line_text(doc: &ParsedDoc, line: usize) -> String {
    doc.line_with_eol(line)
        .unwrap_or("")
        .trim_end_matches(['\n', '\r'])
        .to_string()
}

fn is_marker(line: &str, marker: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact == marker
}

/// Find the first `<!--toc:start-->` .. `<!--toc:end-->` pair whose markers
/// are not inside a code block.
fn find_toc(doc: &ParsedDoc, in_code: &impl Fn(usize) -> bool) -> Option<TocSpan> {
    let lines = doc.len_lines();
    let start_line =
        (0..lines).find(|&l| !in_code(l) && is_marker(&line_text(doc, l), TOC_START))?;
    let end_line =
        (start_line + 1..lines).find(|&l| !in_code(l) && is_marker(&line_text(doc, l), TOC_END))?;
    Some(TocSpan {
        start_line,
        end_line,
    })
}

/// Line after the closing `---` of YAML frontmatter, if the file has any.
fn frontmatter_end(doc: &ParsedDoc) -> Option<usize> {
    if doc.len_lines() == 0 || line_text(doc, 0) != "---" {
        return None;
    }
    (1..doc.len_lines())
        .find(|&l| line_text(doc, l) == "---")
        .map(|l| l + 1)
}

/// Turn heading text into a wikilink target. `[`, `]`, `|` and `#` cannot
/// appear inside a wikilink heading reference, so they are replaced with
/// spaces (what Obsidian does) and runs of whitespace are collapsed.
fn link_target(heading: &str, slug: bool) -> String {
    let cleaned = heading
        .replace(['[', ']', '|', '#'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if slug {
        heading_to_slug(&cleaned)
    } else {
        cleaned
    }
}

/// Build the TOC block (markers included, no trailing newline).
fn render_toc(headings: &[TocHeading], slug: bool) -> String {
    let min_level = headings.iter().map(|h| h.level).min().unwrap_or(1);

    // Indent relative to the parent chain so that skipped levels
    // (e.g. `#` followed directly by `###`) nest one step, not two.
    let mut stack: Vec<usize> = Vec::new();
    let mut lines = vec![TOC_START.to_string()];
    for heading in headings {
        let level = heading.level.max(min_level);
        while stack.last().is_some_and(|&l| l >= level) {
            stack.pop();
        }
        let depth = stack.len();
        stack.push(level);

        let target = link_target(&heading.text, slug);
        let link = if slug || target != heading.text {
            let display = heading
                .text
                .replace(['[', ']', '|'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            format!("[[#{}|{}]]", target, display)
        } else {
            format!("[[#{}]]", target)
        };
        lines.push(format!("{}- {}", "  ".repeat(depth), link));
    }
    lines.push(TOC_END.to_string());
    lines.join("\n")
}

/// `main`'s heading text for a heading starting at column 0: everything after the `#` run and
/// its single space, with only the end trimmed (`main` kept leading extra spaces, which the
/// rewrite's parser trims).
fn main_heading_text(doc: &ParsedDoc, line: usize, level: usize) -> Option<String> {
    let text = line_text(doc, line);
    let rest = text.get(level..)?.strip_prefix(' ')?;
    Some(rest.trim_end().to_string())
}

/// Compute the TOC edit for `doc`: replace the existing TOC if there is one,
/// otherwise insert a new one before `cursor_line`.
pub fn toc_edit(doc: &ParsedDoc, cursor_line: u32, slug: bool) -> Option<(String, TextEdit)> {
    // `main`: inside a fenced code block, after its opening line (closing line included).
    let in_code = |line: usize| {
        let line = line as u32;
        doc.code_ranges
            .iter()
            .any(|r| r.start.line < line && r.end.line >= line)
    };

    let existing = find_toc(doc, &in_code);

    let headings: Vec<TocHeading> = doc
        .headings
        .iter()
        // a real ATX heading starts the line
        .filter(|h| h.range.start.character == 0)
        .filter(|h| match existing {
            Some(span) => {
                let line = h.range.start.line as usize;
                line < span.start_line || line > span.end_line
            }
            None => true,
        })
        .map(|h| {
            let line = h.range.start.line as usize;
            let level = h.level as usize;
            TocHeading {
                text: main_heading_text(doc, line, level).unwrap_or_else(|| h.text.clone()),
                level,
                line,
            }
        })
        .collect();

    if headings.is_empty() {
        return None;
    }
    debug_assert!(headings.windows(2).all(|w| w[0].line <= w[1].line));

    let toc = render_toc(&headings, slug);
    let len_lines = doc.len_lines();

    match existing {
        Some(span) => {
            let end_char = line_text(doc, span.end_line).chars().count() as u32;
            Some((
                "Update table of contents".to_string(),
                TextEdit {
                    range: Range::new(
                        Position::new(span.start_line as u32, 0),
                        Position::new(span.end_line as u32, end_char),
                    ),
                    new_text: toc,
                },
            ))
        }
        None => {
            let mut line = cursor_line as usize;
            if let Some(fm_end) = frontmatter_end(doc) {
                line = line.max(fm_end);
            }
            if in_code(line) {
                return None;
            }
            let line = line.min(len_lines);

            let at_eof =
                line >= len_lines || (line + 1 == len_lines && line_text(doc, line).is_empty());
            let new_text = if at_eof {
                // make sure the block starts on its own line
                let needs_newline = !doc.text.is_empty() && !doc.text.ends_with('\n');
                format!("{}{}\n", if needs_newline { "\n" } else { "" }, toc)
            } else if line_text(doc, line).trim().is_empty() {
                format!("{}\n", toc)
            } else {
                format!("{}\n\n", toc)
            };

            let position = if at_eof {
                let last = len_lines.saturating_sub(1);
                Position::new(last as u32, line_text(doc, last).chars().count() as u32)
            } else {
                Position::new(line as u32, 0)
            };

            Some((
                "Insert table of contents".to_string(),
                TextEdit {
                    range: Range::new(position, position),
                    new_text,
                },
            ))
        }
    }
}

/// The "Insert/Update table of contents" action (kind `source`) for the note at `path`.
pub fn toc_code_action(ctx: &Ctx, path: &Path, cursor_line: u32) -> Option<CodeActionOrCommand> {
    let doc = ctx.vault.doc(ctx.file(path)?)?;
    let (title, edit) = toc_edit(doc, cursor_line, ctx.settings.heading_slug)?;
    let uri = Url::from_file_path(path).ok()?;
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title,
        kind: Some(CodeActionKind::SOURCE),
        edit: Some(WorkspaceEdit {
            changes: Some([(uri, vec![edit])].into_iter().collect()),
            ..Default::default()
        }),
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use tower_lsp::lsp_types::TextEdit;

    use super::toc_edit;
    use crate::model::ParseOptions;

    /// Apply `edit` (char columns; a line past the end means end of text), like ropey did.
    fn apply(text: &str, edit: &TextEdit) -> String {
        let chars: Vec<char> = text.chars().collect();
        let line_starts: Vec<usize> = std::iter::once(0)
            .chain(
                chars
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c == '\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
        let idx = |p: tower_lsp::lsp_types::Position| match line_starts.get(p.line as usize) {
            Some(start) => start + p.character as usize,
            None => chars.len(),
        };
        let (s, e) = (idx(edit.range.start), idx(edit.range.end));
        let mut out: String = chars[..s].iter().collect();
        out.push_str(&edit.new_text);
        out.extend(&chars[e..]);
        out
    }

    fn run(_name: &str, text: &str, cursor: u32, slug: bool) -> Option<(String, String)> {
        let doc = crate::parse::parse(text, "note", &ParseOptions::default());
        let (title, edit) = toc_edit(&doc, cursor, slug)?;
        Some((title, apply(text, &edit)))
    }

    #[test]
    fn nested_headings() {
        let text = "# Title\n\n## A\n\n### A1\n\n#### A1a\n\n## B\n\ntext\n";
        let (title, out) = run("nested", text, 1, false).unwrap();
        assert_eq!(title, "Insert table of contents");
        assert_eq!(
            out,
            "# Title\n<!--toc:start-->\n- [[#Title]]\n  - [[#A]]\n    - [[#A1]]\n      - [[#A1a]]\n  - [[#B]]\n<!--toc:end-->\n\n## A\n\n### A1\n\n#### A1a\n\n## B\n\ntext\n"
        );
    }

    #[test]
    fn skipped_levels_nest_one_step_and_min_level_is_root() {
        let text = "## A\n#### deep\n## B\n";
        let (_, out) = run("skipped", text, 0, false).unwrap();
        assert!(out.starts_with(
            "<!--toc:start-->\n- [[#A]]\n  - [[#deep]]\n- [[#B]]\n<!--toc:end-->\n\n## A\n"
        ));
    }

    #[test]
    fn duplicate_heading_names_are_all_listed() {
        let text = "# One\n## Notes\n# Two\n## Notes\n";
        let (_, out) = run("dupes", text, 0, false).unwrap();
        assert!(out.starts_with(
            "<!--toc:start-->\n- [[#One]]\n  - [[#Notes]]\n- [[#Two]]\n  - [[#Notes]]\n<!--toc:end-->\n"
        ));
    }

    #[test]
    fn headings_in_code_blocks_are_ignored() {
        let text = "# Real\n\n```bash\n# not a heading\n## nor this\n```\n\n## Also real\n";
        let (_, out) = run("codeblock", text, 1, false).unwrap();
        assert!(out.contains("<!--toc:start-->\n- [[#Real]]\n  - [[#Also real]]\n<!--toc:end-->"));
        assert!(!out.contains("[[#not a heading]]"));
    }

    #[test]
    fn regenerates_existing_toc_in_place() {
        let text = "# Title\n<!--toc:start-->\n- [[#Old]]\n<!--toc:end-->\n\n## New\n## Other\n";
        // cursor far from the TOC: the existing block is still the one replaced
        let (title, out) = run("regen", text, 6, false).unwrap();
        assert_eq!(title, "Update table of contents");
        assert_eq!(
            out,
            "# Title\n<!--toc:start-->\n- [[#Title]]\n  - [[#New]]\n  - [[#Other]]\n<!--toc:end-->\n\n## New\n## Other\n"
        );
        // regenerating again is a no-op
        let (_, again) = run("regen2", &out, 0, false).unwrap();
        assert_eq!(again, out);
    }

    #[test]
    fn toc_markers_inside_code_block_are_not_treated_as_toc() {
        let text = "# A\n```\n<!--toc:start-->\n<!--toc:end-->\n```\n";
        let (title, _) = run("marker-code", text, 0, false).unwrap();
        assert_eq!(title, "Insert table of contents");
    }

    #[test]
    fn inserts_after_frontmatter() {
        let text = "---\ntags: [a]\n# yaml comment\n---\n# Title\n";
        let (_, out) = run("frontmatter", text, 1, false).unwrap();
        assert_eq!(
            out,
            "---\ntags: [a]\n# yaml comment\n---\n<!--toc:start-->\n- [[#Title]]\n<!--toc:end-->\n\n# Title\n"
        );
    }

    #[test]
    fn special_characters_and_slugs() {
        let text = "# C# [draft] | v2\n## Some Heading\n";
        let (_, out) = run("special", text, 0, false).unwrap();
        assert!(out.contains("- [[#C draft v2|C# draft v2]]"));
        assert!(out.contains("  - [[#Some Heading]]"));

        let (_, out) = run("slug", text, 0, true).unwrap();
        assert!(out.contains("  - [[#Some-Heading|Some Heading]]"));
    }

    #[test]
    fn no_headings_no_action() {
        assert!(run("empty", "just text\n", 0, false).is_none());
    }

    #[test]
    fn insert_at_end_of_file_without_trailing_newline() {
        let text = "# A\nbody";
        let (_, out) = run("eof", text, 5, false).unwrap();
        assert_eq!(
            out,
            "# A\nbody\n<!--toc:start-->\n- [[#A]]\n<!--toc:end-->\n"
        );
    }

    /// `main` kept extra spaces after the `#` run in the heading text (only the end was
    /// trimmed), so such a heading gets a display alias.
    #[test]
    fn extra_space_after_hashes_matches_main() {
        let (_, out) = run("spaces", "#  Spaced\n", 0, false).unwrap();
        assert!(
            out.starts_with("<!--toc:start-->\n- [[#Spaced|Spaced]]\n"),
            "{out}"
        );
    }
}
