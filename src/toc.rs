//! Table-of-contents code action (issue #528).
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
//! Headings come from the vault's parsed headings, so headings inside code
//! blocks and frontmatter are already excluded.

use std::path::Path;

use ropey::Rope;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Position, Range, TextEdit, Url,
    WorkspaceEdit,
};

use crate::{
    config::Settings,
    vault::{heading_to_slug, MDHeading, Rangeable, Vault},
};

pub const TOC_START: &str = "<!--toc:start-->";
pub const TOC_END: &str = "<!--toc:end-->";

/// Line span (inclusive) of an existing TOC block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TocSpan {
    start_line: usize,
    end_line: usize,
}

fn line_text(rope: &Rope, line: usize) -> String {
    rope.line(line)
        .to_string()
        .trim_end_matches(['\n', '\r'])
        .to_string()
}

fn is_marker(line: &str, marker: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact == marker
}

/// Find the first `<!--toc:start-->` .. `<!--toc:end-->` pair whose markers
/// are not inside a code block.
fn find_toc(rope: &Rope, in_code: &impl Fn(usize) -> bool) -> Option<TocSpan> {
    let lines = rope.len_lines();
    let start_line =
        (0..lines).find(|&l| !in_code(l) && is_marker(&line_text(rope, l), TOC_START))?;
    let end_line = (start_line + 1..lines)
        .find(|&l| !in_code(l) && is_marker(&line_text(rope, l), TOC_END))?;
    Some(TocSpan {
        start_line,
        end_line,
    })
}

/// Line after the closing `---` of YAML frontmatter, if the file has any.
fn frontmatter_end(rope: &Rope) -> Option<usize> {
    if rope.len_lines() == 0 || line_text(rope, 0) != "---" {
        return None;
    }
    (1..rope.len_lines())
        .find(|&l| line_text(rope, l) == "---")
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
pub fn render_toc(headings: &[&MDHeading], slug: bool) -> String {
    let min_level = headings.iter().map(|h| h.level.0).min().unwrap_or(1);

    // Indent relative to the parent chain so that skipped levels
    // (e.g. `#` followed directly by `###`) nest one step, not two.
    let mut stack: Vec<usize> = Vec::new();
    let mut lines = vec![TOC_START.to_string()];
    for heading in headings {
        let level = heading.level.0.max(min_level);
        while stack.last().is_some_and(|&l| l >= level) {
            stack.pop();
        }
        let depth = stack.len();
        stack.push(level);

        let target = link_target(&heading.heading_text, slug);
        let link = if slug || target != heading.heading_text {
            let display = heading
                .heading_text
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

/// Compute the TOC edit for `path`: replace the existing TOC if there is one,
/// otherwise insert a new one before `cursor_line`.
pub fn toc_edit(
    vault: &Vault,
    path: &Path,
    cursor_line: u32,
    settings: &Settings,
) -> Option<(String, TextEdit)> {
    let rope = vault.ropes.get(path)?;
    let md_file = vault.md_files.get(path)?;
    let in_code = |line: usize| {
        md_file.codeblocks.iter().any(|block| {
            block.includes_position(Position {
                line: line as u32,
                character: 0,
            }) && block.range().start.line < line as u32
        })
    };

    let existing = find_toc(rope, &in_code);

    let headings: Vec<&MDHeading> = vault
        .select_headings(path)?
        .iter()
        // the heading regex is not line-anchored; a real ATX heading starts the line
        .filter(|h| h.range.start.character == 0)
        .filter(|h| match existing {
            Some(span) => {
                let line = h.range.start.line as usize;
                line < span.start_line || line > span.end_line
            }
            None => true,
        })
        .collect();

    if headings.is_empty() {
        return None;
    }

    let toc = render_toc(&headings, settings.heading_slug);

    match existing {
        Some(span) => {
            let end_char = line_text(rope, span.end_line).chars().count() as u32;
            Some((
                "Update table of contents".to_string(),
                TextEdit {
                    range: Range {
                        start: Position {
                            line: span.start_line as u32,
                            character: 0,
                        },
                        end: Position {
                            line: span.end_line as u32,
                            character: end_char,
                        },
                    },
                    new_text: toc,
                },
            ))
        }
        None => {
            let mut line = cursor_line as usize;
            if let Some(fm_end) = frontmatter_end(rope) {
                line = line.max(fm_end);
            }
            if in_code(line) {
                return None;
            }
            let line = line.min(rope.len_lines());

            let at_eof = line >= rope.len_lines()
                || (line + 1 == rope.len_lines() && line_text(rope, line).is_empty());
            let new_text = if at_eof {
                // make sure the block starts on its own line
                let needs_newline = rope.len_chars() > 0
                    && rope.char(rope.len_chars() - 1) != '\n';
                format!("{}{}\n", if needs_newline { "\n" } else { "" }, toc)
            } else if line_text(rope, line).trim().is_empty() {
                format!("{}\n", toc)
            } else {
                format!("{}\n\n", toc)
            };

            let position = if at_eof {
                let last = rope.len_lines().saturating_sub(1);
                Position {
                    line: last as u32,
                    character: line_text(rope, last).chars().count() as u32,
                }
            } else {
                Position {
                    line: line as u32,
                    character: 0,
                }
            };

            Some((
                "Insert table of contents".to_string(),
                TextEdit {
                    range: Range {
                        start: position,
                        end: position,
                    },
                    new_text,
                },
            ))
        }
    }
}

pub fn toc_code_action(
    vault: &Vault,
    path: &Path,
    cursor_line: u32,
    settings: &Settings,
) -> Option<CodeActionOrCommand> {
    let (title, edit) = toc_edit(vault, path, cursor_line, settings)?;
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
    use std::path::{Path, PathBuf};

    use tower_lsp::lsp_types::{ClientCapabilities, TextEdit};

    use super::toc_edit;
    use crate::{config::Settings, vault::Vault};

    fn settings(slug: bool) -> Settings {
        Settings {
            heading_slug: slug,
            ..Settings::new(Path::new("."), &ClientCapabilities::default()).unwrap()
        }
    }

    /// Build a one-file vault in a fresh temp dir and return it with the file path.
    fn vault_with(name: &str, text: &str, settings: &Settings) -> (Vault, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "moxide-toc-test-{}-{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.md");
        std::fs::write(&file, text).unwrap();
        let vault = Vault::construct_vault(settings, &dir).unwrap();
        (vault, file)
    }

    fn apply(text: &str, edit: &TextEdit) -> String {
        let rope = ropey::Rope::from_str(text);
        let idx = |p: tower_lsp::lsp_types::Position| {
            if p.line as usize >= rope.len_lines() {
                rope.len_chars()
            } else {
                rope.line_to_char(p.line as usize) + p.character as usize
            }
        };
        let (s, e) = (idx(edit.range.start), idx(edit.range.end));
        let mut out = rope.clone();
        out.remove(s..e);
        out.insert(s, &edit.new_text);
        out.to_string()
    }

    fn run(name: &str, text: &str, cursor: u32, slug: bool) -> Option<(String, String)> {
        let settings = settings(slug);
        let (vault, path) = vault_with(name, text, &settings);
        let (title, edit) = toc_edit(&vault, &path, cursor, &settings)?;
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
        assert_eq!(out, "# A\nbody\n<!--toc:start-->\n- [[#A]]\n<!--toc:end-->\n");
    }
}
