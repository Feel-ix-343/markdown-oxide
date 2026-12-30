use std::path::Path;

use itertools::Itertools;
use tower_lsp::lsp_types::{MarkupContent, MarkupKind};

use crate::vault::{get_obsidian_ref_path, Preview, Reference, Referenceable, Vault};

/// Default daily-note format, used when no settings are at hand (completion docs).
const DEFAULT_DAILYNOTE_FORMAT: &str = "%Y-%m-%d";

/// Maximum number of backlink lines shown in a hover.
const MAX_BACKLINKS: usize = 20;

/// Sort key putting a note on the oldest-to-newest timeline: the date in its file
/// name when it parses as a daily note, otherwise its modification time.
/// Notes with neither sort last.
fn note_age_key(path: &Path, dailynote_format: &str) -> i64 {
    let date = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| chrono::NaiveDate::parse_from_str(stem, dailynote_format).ok());
    if let Some(date) = date {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_utc().timestamp())
            .unwrap_or(i64::MAX);
    }
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(i64::MAX)
}

/// One backlink line: the note it is in, that note's age key, and the line itself.
struct BacklinkLine {
    title: String,
    age: i64,
    line_number: u32,
    text: String,
}

/// Group backlink lines per note, notes oldest first, lines in file order.
/// Keeps the `cap` newest lines, still displayed oldest first.
fn order_backlinks(mut lines: Vec<BacklinkLine>, cap: usize) -> Vec<(String, Vec<String>)> {
    lines.sort_by(|a, b| (a.age, &a.title, a.line_number).cmp(&(b.age, &b.title, b.line_number)));
    let skip = lines.len().saturating_sub(cap);

    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines.into_iter().skip(skip) {
        match groups.last_mut() {
            Some((title, texts)) if *title == line.title => texts.push(line.text),
            _ => groups.push((line.title, vec![line.text])),
        }
    }
    groups
}

fn referenceable_string(
    vault: &Vault,
    referenceables: &[Referenceable],
    exclude: Option<(&Path, &Reference)>,
    dailynote_format: &str,
) -> Option<String> {
    let referenceable = referenceables.first()?;

    let preview = vault.select_referenceable_preview(referenceable);

    let written_text_preview = match preview {
        Some(Preview::Empty) => "No Text".into(),
        Some(Preview::Text(text)) => match referenceable {
            Referenceable::File(_, _) => format!("`File Preview:`\n\n{}", text),
            Referenceable::Heading(_, _) => format!("`Heading Preview:`\n\n{}", text),
            Referenceable::IndexedBlock(_, _) => format!("`Block Preview:`\n\n{}", text),
            Referenceable::Footnote(_, _) => format!("`Footnote Preview:`\n\n{}", text),
            _ => format!("`Preview:`\n{}", text),
        },
        None => "No Preview".into(),
    };

    let references = referenceables
        .iter()
        .flat_map(|i| vault.select_references_for_referenceable(i))
        .flatten()
        // don't list the reference being hovered as its own backlink
        .filter(|(path, reference)| match exclude {
            Some((ex_path, ex_ref)) => {
                !(*path == ex_path && reference.data().range == ex_ref.data().range)
            }
            None => true,
        })
        .collect_vec();

    let lines = references
        .into_iter()
        .flat_map(|(path, reference)| {
            let line_number = reference.data().range.start.line;
            let text = String::from_iter(vault.select_line(path, line_number as isize)?);
            let title = get_obsidian_ref_path(vault.root_dir(), path)?;
            Some(BacklinkLine {
                title,
                age: note_age_key(path, dailynote_format),
                line_number,
                text,
            })
        })
        .collect_vec();

    let backlinks_preview = if lines.is_empty() {
        "No Backlinks".to_string()
    } else {
        order_backlinks(lines, MAX_BACKLINKS)
            .into_iter()
            .map(|(title, texts)| {
                let items = texts
                    .iter()
                    .map(|line| {
                        let line = line.trim();
                        let line = ["- ", "* ", "+ "]
                            .iter()
                            .find_map(|m| line.strip_prefix(m))
                            .unwrap_or(line);
                        format!("- {}", line)
                    })
                    .join("\n");
                format!("### {}\n\n{}", title, items)
            })
            .join("\n\n")
    };

    Some(format!(
        "{}\n\n`...`\n\n---\n\n# Backlinks\n\n{}",
        written_text_preview, backlinks_preview
    ))
}

pub fn preview_referenceable(
    vault: &Vault,
    referenceable: &Referenceable,
) -> Option<MarkupContent> {
    preview_referenceable_with_dailynote(vault, referenceable, DEFAULT_DAILYNOTE_FORMAT)
}

/// Like `preview_referenceable`, with backlinks dated by `dailynote_format`.
pub fn preview_referenceable_with_dailynote(
    vault: &Vault,
    referenceable: &Referenceable,
    dailynote_format: &str,
) -> Option<MarkupContent> {
    let display = referenceable_string(vault, &[referenceable.clone()], None, dailynote_format)?;

    Some(MarkupContent {
        kind: MarkupKind::Markdown,
        value: display,
    })
}

use Reference::*;

pub fn preview_reference(
    vault: &Vault,
    reference_path: &Path,
    reference: &Reference,
    dailynote_format: &str,
) -> Option<MarkupContent> {
    match reference {
        WikiFileLink(..)
        | WikiHeadingLink(..)
        | WikiIndexedBlockLink(..)
        | Footnote(_)
        | MDFileLink(..)
        | MDHeadingLink(..)
        | MDIndexedBlockLink(..)
        | LinkRef(..) => {
            let referenceables_for_reference =
                vault.select_referenceables_for_reference(reference, reference_path);

            let display = referenceable_string(
                vault,
                &referenceables_for_reference,
                Some((reference_path, reference)),
                dailynote_format,
            )?;

            Some(MarkupContent {
                kind: MarkupKind::Markdown,
                value: display,
            })
        }
        Tag(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(title: &str, age: i64, line_number: u32, text: &str) -> BacklinkLine {
        BacklinkLine {
            title: title.into(),
            age,
            line_number,
            text: text.into(),
        }
    }

    fn day(date: &str) -> i64 {
        note_age_key(Path::new(&format!("/vault/{date}.md")), "%Y-%m-%d")
    }

    #[test]
    fn daily_notes_come_out_oldest_first() {
        let lines = vec![
            line("2026-12-16", day("2026-12-16"), 0, "sixteen"),
            line("2026-12-14", day("2026-12-14"), 0, "fourteen"),
            line("2026-12-15", day("2026-12-15"), 0, "fifteen"),
        ];
        let titles: Vec<_> = order_backlinks(lines, 20)
            .into_iter()
            .map(|g| g.0)
            .collect();
        assert_eq!(titles, ["2026-12-14", "2026-12-15", "2026-12-16"]);
    }

    #[test]
    fn non_dated_notes_fall_back_to_mtime() {
        let dir = std::env::temp_dir().join(format!("moxide-age-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("Project notes.md");
        std::fs::write(&note, "x").unwrap();
        let mtime = std::fs::metadata(&note)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(note_age_key(&note, "%Y-%m-%d"), mtime);
        std::fs::remove_dir_all(&dir).unwrap();

        // An older mtime sorts before a newer daily note, a newer one after.
        let lines = vec![
            line("2026-12-15", day("2026-12-15"), 0, "daily"),
            line("New note", day("2026-12-15") + 3600, 0, "new"),
            line("Old note", day("2026-12-15") - 3600, 0, "old"),
        ];
        let titles: Vec<_> = order_backlinks(lines, 20)
            .into_iter()
            .map(|g| g.0)
            .collect();
        assert_eq!(titles, ["Old note", "2026-12-15", "New note"]);
    }

    #[test]
    fn each_note_appears_once_with_lines_in_file_order() {
        let a = day("2026-12-14");
        let b = day("2026-12-15");
        let lines = vec![
            line("2026-12-14", a, 9, "a9"),
            line("2026-12-15", b, 1, "b1"),
            line("2026-12-14", a, 2, "a2"),
        ];
        let groups = order_backlinks(lines, 20);
        assert_eq!(
            groups,
            vec![
                (
                    "2026-12-14".to_string(),
                    vec!["a2".to_string(), "a9".to_string()]
                ),
                ("2026-12-15".to_string(), vec!["b1".to_string()]),
            ]
        );
    }

    #[test]
    fn cap_keeps_the_newest_lines() {
        let lines = (0..25)
            .map(|i| line(&format!("n{i:02}"), i, 0, &format!("t{i}")))
            .collect();
        let groups = order_backlinks(lines, 20);
        assert_eq!(groups.len(), 20);
        assert_eq!(groups.first().unwrap().0, "n05");
        assert_eq!(groups.last().unwrap().0, "n24");
    }
}
