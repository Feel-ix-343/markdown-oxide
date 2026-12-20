//! Markdown previews shared by hover and completion docs (`main`s ui.rs). Owner: features worker.
use std::path::Path;
use std::time::UNIX_EPOCH;

use chrono::format::{Item, Parsed, StrftimeItems};
use itertools::Itertools;
use rayon::prelude::*;
use tower_lsp::lsp_types::{MarkupContent, MarkupKind};

use super::Ctx;
use crate::index::{FileId, RefLoc};
use crate::model::{RefKind, Reference};
use crate::query::{self, Preview, Target};

/// Maximum number of backlink lines shown.
const MAX_BACKLINKS: usize = 20;

/// Preview of one target with its backlinks (completion documentation).
pub fn preview_target(ctx: &Ctx, target: &Target) -> Option<MarkupContent> {
    let value = target_string(ctx, std::slice::from_ref(target), None)?;
    Some(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    })
}

/// Preview for a reference under the cursor (hover); excludes the hovered reference itself from backlinks.
pub fn preview_reference(ctx: &Ctx, path: &Path, reference: &Reference) -> Option<MarkupContent> {
    if reference.kind == RefKind::Tag {
        return None;
    }
    let file = ctx.file(path)?;
    let targets = query::resolve(ctx.vault, file, reference);
    let value = target_string(ctx, &targets, Some((file, reference)))?;
    Some(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    })
}

/// `main`'s `referenceable_string`: preview of the first target, then backlinks of all.
fn target_string(
    ctx: &Ctx,
    targets: &[Target],
    exclude: Option<(FileId, &Reference)>,
) -> Option<String> {
    let target = targets.first()?;

    let written_text_preview = match query::preview(ctx.vault, target) {
        Some(Preview::Empty) => "No Text".to_string(),
        Some(Preview::Text(text)) => match target {
            Target::File(..) => format!("`File Preview:`\n\n{}", text),
            Target::Heading(..) => format!("`Heading Preview:`\n\n{}", text),
            Target::Block(..) => format!("`Block Preview:`\n\n{}", text),
            Target::Footnote(..) => format!("`Footnote Preview:`\n\n{}", text),
            _ => format!("`Preview:`\n{}", text),
        },
        None => "No Preview".to_string(),
    };

    // Intentional fix (feat/backlinks-oldest-first): backlinks are grouped by note, notes
    // oldest first (daily-note date, else cached mtime), lines in file order with list
    // markers stripped, and the hovered link is not listed as its own backlink. `main`
    // printed up to 20 raw "- `note`: `line`" rows, newest note first.
    //
    // Only the `MAX_BACKLINKS` newest lines are shown, so rank the references by their sort
    // key first and build lines for the shown ones only (a popular tag has thousands of
    // references). Lines with equal keys (same note and line) have the same text, so which
    // of them make the cut doesn't matter.
    let vault = ctx.vault;
    let dailynote: Vec<Item> = StrftimeItems::new(&ctx.settings.dailynote).collect();
    let locs: Vec<RefLoc> = targets
        .iter()
        .flat_map(|t| backlink_locs(ctx, t))
        .filter(|loc| match exclude {
            Some((ex_file, ex_ref)) => {
                !(loc.file == ex_file
                    && vault.reference(*loc).map(|r| r.range) == Some(ex_ref.range))
            }
            None => true,
        })
        .collect();
    let key = |&loc: &RefLoc| {
        let entry = vault.entry(loc.file)?;
        let line_number = entry.doc.references.get(loc.idx as usize)?.range.start.line;
        entry.doc.line_with_eol(line_number as usize)?;
        let age = note_age_key_with(&entry.path, entry.mtime, &dailynote);
        Some((age, entry.rel.as_str(), line_number, loc))
    };
    let mut keys: Vec<(i64, &str, u32, RefLoc)> = if locs.len() > 2048 {
        locs.par_iter().filter_map(key).collect()
    } else {
        locs.iter().filter_map(key).collect()
    };
    if keys.len() > MAX_BACKLINKS {
        let cut = keys.len() - MAX_BACKLINKS;
        keys.select_nth_unstable(cut);
        keys.drain(..cut);
    }
    let lines = keys
        .into_iter()
        .filter_map(|(_, _, _, loc)| backlink_line(ctx, loc))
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

/// The references to `target` in any order (`query::references_to` without its sort, which
/// costs most for tags with many references).
fn backlink_locs(ctx: &Ctx, target: &Target) -> Vec<RefLoc> {
    match target {
        Target::Tag(f, i) => match ctx.vault.doc(*f).and_then(|d| d.tags.get(*i)) {
            Some(t) => ctx.vault.tag_refs(&t.name, true),
            None => vec![],
        },
        _ => query::references_to(ctx.vault, target),
    }
}

/// One backlink line: the note it is in, that note's age key, and the line itself.
#[derive(Debug)]
struct BacklinkLine {
    title: String,
    age: i64,
    line_number: u32,
    text: String,
}

fn backlink_line(ctx: &Ctx, loc: RefLoc) -> Option<BacklinkLine> {
    let entry = ctx.vault.entry(loc.file)?;
    let reference = entry.doc.references.get(loc.idx as usize)?;
    let line_number = reference.range.start.line;
    let text = entry.doc.line_with_eol(line_number as usize)?.to_string();
    Some(BacklinkLine {
        title: entry.rel.clone(),
        age: note_age_key(&entry.path, entry.mtime, &ctx.settings.dailynote),
        line_number,
        text,
    })
}

/// Sort key on the oldest-to-newest timeline: the daily-note date in the file name when it
/// parses with the configured format, else the mtime cached in the index (no stat).
fn note_age_key(path: &Path, mtime: std::time::SystemTime, dailynote_format: &str) -> i64 {
    let items: Vec<Item> = StrftimeItems::new(dailynote_format).collect();
    note_age_key_with(path, mtime, &items)
}

/// `note_age_key` with the daily-note format already parsed (`NaiveDate::parse_from_str`
/// re-parses the format string on every call).
fn note_age_key_with(path: &Path, mtime: std::time::SystemTime, dailynote: &[Item]) -> i64 {
    let date = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| {
            let mut parsed = Parsed::new();
            chrono::format::parse(&mut parsed, stem, dailynote.iter()).ok()?;
            parsed.to_naive_date().ok()
        });
    if let Some(date) = date {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_utc().timestamp())
            .unwrap_or(i64::MAX);
    }
    mtime
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(i64::MAX)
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

/// Helpers for the feature tests: an in-memory vault under the fake root `/vault`.
#[cfg(test)]
pub(crate) mod test_util {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use tower_lsp::lsp_types::ClientCapabilities;

    use crate::config::{EmbeddedBlockTransclusionLength, Settings};
    use crate::features::Ctx;
    use crate::index::Vault;
    use crate::model::ParseOptions;

    pub const ROOT: &str = "/vault";

    /// Default settings with every field the features read pinned, so a user config on the
    /// test machine can't change results.
    pub fn settings() -> Settings {
        let mut s = Settings::new(Path::new(ROOT), &ClientCapabilities::default())
            .expect("default settings");
        s.dailynote = "%Y-%m-%d".into();
        s.new_file_folder_path = String::new();
        s.daily_notes_folder = String::new();
        s.unresolved_diagnostics = true;
        s.semantic_tokens = true;
        s.hover = true;
        s.inlay_hints = true;
        s.block_transclusion = true;
        s.block_transclusion_length = EmbeddedBlockTransclusionLength::Full;
        s.tags_in_codeblocks = false;
        s.references_in_codeblocks = false;
        s
    }

    pub struct TestVault {
        pub vault: Vault,
        pub settings: Settings,
        pub open: Vec<PathBuf>,
    }

    impl TestVault {
        /// Files are inserted in order with increasing mtimes (first = oldest).
        pub fn new(files: &[(&str, &str)]) -> TestVault {
            let settings = settings();
            let mut vault = Vault::new(Path::new(ROOT), ParseOptions::from_settings(&settings));
            for (i, (rel, text)) in files.iter().enumerate() {
                let path = Path::new(ROOT).join(rel);
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string();
                let doc = crate::parse::parse(text, &stem, &vault.parse_options());
                let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + i as u64);
                vault.insert_parsed(&path, doc, mtime);
            }
            TestVault {
                vault,
                settings,
                open: vec![],
            }
        }
        pub fn ctx(&self) -> Ctx<'_> {
            Ctx {
                vault: &self.vault,
                settings: &self.settings,
                open_files: &self.open,
            }
        }
        pub fn path(&self, rel: &str) -> PathBuf {
            Path::new(ROOT).join(rel)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::TestVault;
    use super::*;
    use tower_lsp::lsp_types::Position;

    fn line(title: &str, age: i64, line_number: u32, text: &str) -> BacklinkLine {
        BacklinkLine {
            title: title.into(),
            age,
            line_number,
            text: text.into(),
        }
    }

    fn day(date: &str) -> i64 {
        note_age_key(
            Path::new(&format!("/vault/{date}.md")),
            UNIX_EPOCH,
            "%Y-%m-%d",
        )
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
    fn non_dated_notes_use_cached_mtime() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(42);
        assert_eq!(
            note_age_key(Path::new("/vault/Project.md"), t, "%Y-%m-%d"),
            42
        );
    }

    #[test]
    fn each_note_once_lines_in_file_order_and_cap() {
        let a = day("2026-12-14");
        let b = day("2026-12-15");
        let groups = order_backlinks(
            vec![
                line("2026-12-14", a, 9, "a9"),
                line("2026-12-15", b, 1, "b1"),
                line("2026-12-14", a, 2, "a2"),
            ],
            20,
        );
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
        let lines = (0..25)
            .map(|i| line(&format!("n{i:02}"), i, 0, &format!("t{i}")))
            .collect();
        let groups = order_backlinks(lines, 20);
        assert_eq!(groups.len(), 20);
        assert_eq!(groups[0].0, "n05");
    }

    #[test]
    fn hover_preview_groups_backlinks_and_excludes_hovered() {
        let tv = TestVault::new(&[
            ("target.md", "# Target\n\nbody text\n"),
            ("old.md", "- see [[target]]\n"),
            ("new.md", "first [[target]]\nsecond [[target]]\n"),
        ]);
        let ctx = tv.ctx();
        let doc = ctx
            .vault
            .doc(ctx.file(&tv.path("new.md")).unwrap())
            .unwrap();
        let hovered = doc.references[0].clone();
        assert_eq!(hovered.range.start, Position::new(0, 6));
        let md = preview_reference(&ctx, &tv.path("new.md"), &hovered)
            .unwrap()
            .value;
        assert!(md.starts_with("`File Preview:`\n\n"), "{md}");
        assert!(
            md.ends_with(
                "# Backlinks\n\n### old\n\n- see [[target]]\n\n### new\n\n- second [[target]]"
            ),
            "{md}"
        );
    }
}
