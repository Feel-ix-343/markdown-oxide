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

/// Daily-note format that dates completion-documentation backlinks: `main` has no settings
/// at hand there and always uses the default (hover uses the configured `dailynote`).
const DEFAULT_DAILYNOTE_FORMAT: &str = "%Y-%m-%d";

/// Preview of one target with its backlinks (completion documentation).
pub fn preview_target(ctx: &Ctx, target: &Target) -> Option<MarkupContent> {
    preview_target_with_dailynote(ctx, target, DEFAULT_DAILYNOTE_FORMAT)
}

/// [`preview_target`] with backlinks dated by `dailynote_format` (hover on a heading / block).
pub fn preview_target_with_dailynote(
    ctx: &Ctx,
    target: &Target,
    dailynote_format: &str,
) -> Option<MarkupContent> {
    let value = target_string(ctx, std::slice::from_ref(target), None, dailynote_format)?;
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
    let value = target_string(
        ctx,
        &targets,
        Some((file, reference)),
        &ctx.settings.dailynote,
    )?;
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
    dailynote_format: &str,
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

    // `main` (#621): backlinks are grouped by note, notes oldest first (daily-note date, else
    // the mtime read from disk now), lines in file order with list markers stripped, and the
    // hovered link is not listed as its own backlink.
    //
    // Only the `MAX_BACKLINKS` newest lines are shown, so rank the references by their sort
    // key first and build lines for the shown ones only (a popular tag has thousands of
    // references). Lines with equal keys (same note and line) have the same text, so which
    // of them make the cut doesn't matter.
    let vault = ctx.vault;
    let dailynote: Vec<Item> = StrftimeItems::new(dailynote_format).collect();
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
    // One age per note: the daily-note date, else its mtime stat'ed now (only for those notes).
    let mut ages: crate::index::HashMap<FileId, i64> = Default::default();
    let mut seen: crate::index::HashSet<FileId> = Default::default();
    let mut undated: Vec<FileId> = Vec::new();
    for &loc in &locs {
        if !seen.insert(loc.file) {
            continue;
        }
        match vault
            .entry(loc.file)
            .and_then(|e| daily_note_age(&e.path, &dailynote))
        {
            Some(age) => {
                ages.insert(loc.file, age);
            }
            None => undated.push(loc.file),
        }
    }
    for (f, mtime) in query::disk_mtimes(vault, undated) {
        ages.insert(f, mtime_age(mtime));
    }
    let key = |&loc: &RefLoc| {
        let entry = vault.entry(loc.file)?;
        let line_number = entry.doc.references.get(loc.idx as usize)?.range.start.line;
        entry.doc.line_with_eol(line_number as usize)?;
        let age = *ages.get(&loc.file)?;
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
        .filter_map(|(age, _, _, loc)| backlink_line(ctx, loc, age))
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

fn backlink_line(ctx: &Ctx, loc: RefLoc, age: i64) -> Option<BacklinkLine> {
    let entry = ctx.vault.entry(loc.file)?;
    let reference = entry.doc.references.get(loc.idx as usize)?;
    let line_number = reference.range.start.line;
    let text = entry.doc.line_with_eol(line_number as usize)?.to_string();
    Some(BacklinkLine {
        title: entry.rel.clone(),
        age,
        line_number,
        text,
    })
}

/// Sort key on the oldest-to-newest timeline: the daily-note date in the file name when it
/// parses with `dailynote_format`, else `mtime` (callers pass the mtime read from disk).
#[cfg(test)]
fn note_age_key(path: &Path, mtime: std::time::SystemTime, dailynote_format: &str) -> i64 {
    let items: Vec<Item> = StrftimeItems::new(dailynote_format).collect();
    daily_note_age(path, &items).unwrap_or_else(|| mtime_age(mtime))
}

/// The daily-note date of a note as a timestamp, if its file name parses with the format
/// (already parsed: `NaiveDate::parse_from_str` re-parses the format string on every call).
fn daily_note_age(path: &Path, dailynote: &[Item]) -> Option<i64> {
    let stem = path.file_stem()?.to_str()?;
    let mut parsed = Parsed::new();
    chrono::format::parse(&mut parsed, stem, dailynote.iter()).ok()?;
    let date = parsed.to_naive_date().ok()?;
    Some(
        date.and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_utc().timestamp())
            .unwrap_or(i64::MAX),
    )
}

fn mtime_age(mtime: std::time::SystemTime) -> i64 {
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
    fn non_dated_notes_use_their_mtime() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(42);
        assert_eq!(
            note_age_key(Path::new("/vault/Project.md"), t, "%Y-%m-%d"),
            42
        );
    }

    /// As on `main` (#621), mtimes are read from disk per request: re-stamping notes without
    /// telling the index flips the hover order (oldest first) and the backlink order
    /// (newest first). Daily notes sort by the date in their name.
    #[test]
    fn backlink_order_reads_mtimes_from_disk() {
        use std::time::{Duration, SystemTime};
        let dir = std::env::temp_dir().join(format!("moxide-ui-mtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = test_util::settings();
        let mut vault =
            crate::index::Vault::new(&dir, crate::model::ParseOptions::from_settings(&settings));
        let files = [
            ("t.md", "# T\n\nbody\n"),
            ("a.md", "a [[t]]\n"),
            ("b.md", "b [[t]]\n"),
            ("2001-01-01.md", "d [[t]]\n"),
        ];
        let stamp = |rel: &str, secs: u64| {
            let f = std::fs::File::options()
                .write(true)
                .open(dir.join(rel))
                .unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        };
        for (rel, text) in files {
            std::fs::write(dir.join(rel), text).unwrap();
            let stem = rel.trim_end_matches(".md");
            let doc = crate::parse::parse(text, stem, &vault.parse_options());
            // Indexed mtimes that disagree with the disk.
            vault.insert_parsed(&dir.join(rel), doc, SystemTime::UNIX_EPOCH);
        }
        stamp("a.md", 1_100_000_000);
        stamp("b.md", 1_200_000_000);
        let ctx = Ctx {
            vault: &vault,
            settings: &settings,
            open_files: &[],
        };
        let target = Target::File(vault.file_id(&dir.join("t.md")).unwrap());
        let order = || {
            let md = preview_target(&ctx, &target).unwrap().value;
            let titles: Vec<String> = md
                .lines()
                .filter_map(|l| l.strip_prefix("### "))
                .map(String::from)
                .collect();
            let lens: Vec<String> = query::references_to(&vault, &target)
                .iter()
                .map(|l| vault.entry(l.file).unwrap().rel.clone())
                .collect();
            (titles, lens)
        };
        // 2001-01-01 (978307200) < a (1.1e9) < b (1.2e9); the daily note's own mtime is now.
        let (titles, lens) = order();
        assert_eq!(titles, ["2001-01-01", "a", "b"]);
        assert_eq!(lens, ["2001-01-01", "b", "a"]);
        stamp("a.md", 1_200_000_000);
        stamp("b.md", 1_100_000_000);
        let (titles, lens) = order();
        assert_eq!(titles, ["2001-01-01", "b", "a"]);
        assert_eq!(lens, ["2001-01-01", "a", "b"]);
        std::fs::remove_dir_all(&dir).unwrap();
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
