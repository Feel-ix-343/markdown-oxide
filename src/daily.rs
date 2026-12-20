//! Daily notes: date directives (`today`, `+1`, `prev`, `next monday`, ...) and note paths.
//! Shared by the CLI and the LSP `jump`/date commands. Owner: server worker.
//!
//! `main` had two copies of `parse_relative_directive` (cli.rs and commands.rs) and built note
//! paths with `Path::with_extension("md")`, which truncates dotted formats such as
//! `%Y.%m.%d` (`2024.01.02` became `2024.01.md`, #540). Both live here once now, and the
//! `.md` suffix is always appended.

use std::fmt::{Display, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::offset::Local;
use chrono::{Days, NaiveDate, NaiveDateTime};

use crate::config::Settings;

/// Relative day offsets: `prev` = -1, `next` = +1, `+N`, `-N`, `N`.
pub fn parse_relative_directive(input: &str) -> Option<i64> {
    let trimmed = input.trim();

    match trimmed {
        "prev" => Some(-1),
        "next" => Some(1),
        _ => {
            if let Some(stripped) = trimmed.strip_prefix('+') {
                stripped.parse::<i64>().ok()
            } else if let Some(stripped) = trimmed.strip_prefix('-') {
                stripped.parse::<i64>().ok().map(|n| -n)
            } else {
                trimmed.parse::<i64>().ok()
            }
        }
    }
}

/// `today` shifted by `offset` days.
pub fn offset_date(offset: i64) -> Option<NaiveDate> {
    let today = Local::now().date_naive();
    if offset >= 0 {
        today.checked_add_days(Days::new(offset as u64))
    } else {
        today.checked_sub_days(Days::new(offset.unsigned_abs()))
    }
}

/// A resolved daily-note moment. The LSP formats fuzzydate results (and "now") as date-times,
/// relative directives as dates, exactly as `main` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DailyMoment {
    Date(NaiveDate),
    DateTime(NaiveDateTime),
}

impl DailyMoment {
    /// Format with a chrono format string. None if the format is invalid for this value
    /// (e.g. `%H` on a plain date), where `main` would have panicked.
    pub fn format(&self, fmt: &str) -> Option<String> {
        match self {
            DailyMoment::Date(d) => try_format(d.format(fmt)),
            DailyMoment::DateTime(dt) => try_format(dt.format(fmt)),
        }
    }
}

fn try_format(item: impl Display) -> Option<String> {
    let mut s = String::new();
    write!(s, "{item}").ok()?;
    Some(s)
}

/// LSP `jump` resolution (`main`'s commands::jump): None -> now; a relative directive -> that
/// day; anything else -> fuzzydate.
pub fn resolve_moment(directive: Option<&str>) -> Option<DailyMoment> {
    match directive {
        None => Some(DailyMoment::DateTime(Local::now().naive_local())),
        Some(s) => match parse_relative_directive(s) {
            Some(offset) => offset_date(offset).map(DailyMoment::Date),
            None => fuzzydate::parse(s).ok().map(DailyMoment::DateTime),
        },
    }
}

/// CLI resolution (`main`'s cli::resolve_date): relative directive or fuzzydate, as a date.
pub fn resolve_date(date_str: &str) -> Result<NaiveDate> {
    if let Some(offset) = parse_relative_directive(date_str) {
        offset_date(offset).ok_or_else(|| anyhow!("Invalid date offset: {}", date_str))
    } else {
        fuzzydate::parse(date_str)
            .map(|dt| dt.date())
            .map_err(|_| anyhow!("Could not parse date: {}", date_str))
    }
}

/// `folder/<filename>.md`. Always appends `.md` (never `with_extension`, #540).
pub fn note_path(folder: &Path, filename: &str) -> PathBuf {
    folder.join(format!("{filename}.md"))
}

/// The folder daily notes live in: `root/<daily_notes_folder>`.
pub fn daily_notes_folder(root: &Path, settings: &Settings) -> PathBuf {
    root.join(&settings.daily_notes_folder)
}

/// Path of the daily note for `moment`, or None if the format can't render it.
pub fn daily_note_path(root: &Path, settings: &Settings, moment: DailyMoment) -> Option<PathBuf> {
    let filename = moment.format(&settings.dailynote)?;
    Some(note_path(&daily_notes_folder(root, settings), &filename))
}

/// Path of the daily note for a date (CLI).
pub fn date_to_path(date: NaiveDate, dailynote_format: &str, folder: &Path) -> Option<PathBuf> {
    let filename = DailyMoment::Date(date).format(dailynote_format)?;
    Some(note_path(folder, &filename))
}

/// True if `filename` (without `.md`) parses with the daily note format (`main`'s daily.rs).
pub fn filename_is_formatted(settings: &Settings, filename: &str) -> bool {
    NaiveDate::parse_from_str(filename, &settings.dailynote).is_ok()
}

/// Date of a daily note file name (`.md` optional).
pub fn extract_date_from_filename(filename: &str, dailynote_format: &str) -> Option<NaiveDate> {
    let filename = filename.strip_suffix(".md").unwrap_or(filename);
    NaiveDate::parse_from_str(filename, dailynote_format).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_relative_directive_prev() {
        assert_eq!(parse_relative_directive("prev"), Some(-1));
    }

    #[test]
    fn test_parse_relative_directive_next() {
        assert_eq!(parse_relative_directive("next"), Some(1));
    }

    #[test]
    fn test_parse_relative_directive_plus() {
        assert_eq!(parse_relative_directive("+1"), Some(1));
        assert_eq!(parse_relative_directive("+7"), Some(7));
        assert_eq!(parse_relative_directive("+30"), Some(30));
    }

    #[test]
    fn test_parse_relative_directive_minus() {
        assert_eq!(parse_relative_directive("-1"), Some(-1));
        assert_eq!(parse_relative_directive("-7"), Some(-7));
        assert_eq!(parse_relative_directive("-30"), Some(-30));
    }

    #[test]
    fn test_parse_relative_directive_plain_number() {
        assert_eq!(parse_relative_directive("1"), Some(1));
        assert_eq!(parse_relative_directive("7"), Some(7));
    }

    #[test]
    fn test_parse_relative_directive_invalid() {
        assert_eq!(parse_relative_directive("invalid"), None);
        assert_eq!(parse_relative_directive("next monday"), None);
        assert_eq!(parse_relative_directive(""), None);
    }

    #[test]
    fn test_string_to_file() {
        let moment = resolve_moment(Some("today")).unwrap();
        assert!(matches!(moment, DailyMoment::DateTime(_)));
        let root = std::fs::canonicalize("./").unwrap();
        let path = note_path(&root, &moment.format("%Y-%m-%d").unwrap());
        assert!(path.to_string_lossy().ends_with(".md"));
    }

    #[test]
    fn test_resolve_moment() {
        let today = Local::now().date_naive();
        assert_eq!(resolve_moment(Some("+0")), Some(DailyMoment::Date(today)));
        assert_eq!(
            resolve_moment(Some("prev")),
            Some(DailyMoment::Date(today.pred_opt().unwrap()))
        );
        assert!(matches!(
            resolve_moment(None),
            Some(DailyMoment::DateTime(_))
        ));
        assert_eq!(resolve_moment(Some("not a date at all")), None);
    }

    #[test]
    fn test_extract_date_from_filename() {
        let date = extract_date_from_filename("2024-11-09.md", "%Y-%m-%d");
        assert_eq!(date, Some(NaiveDate::from_ymd_opt(2024, 11, 9).unwrap()));

        let date = extract_date_from_filename("2024-11-09", "%Y-%m-%d");
        assert_eq!(date, Some(NaiveDate::from_ymd_opt(2024, 11, 9).unwrap()));
    }

    #[test]
    fn test_extract_date_from_filename_invalid() {
        assert_eq!(
            extract_date_from_filename("not-a-date.md", "%Y-%m-%d"),
            None
        );
        assert_eq!(
            extract_date_from_filename("2024-13-01.md", "%Y-%m-%d"),
            None
        );
    }

    #[test]
    fn dotted_format_keeps_all_parts() {
        // #540: with_extension would have produced /notes/2024.11.md
        let date = NaiveDate::from_ymd_opt(2024, 11, 25).unwrap();
        let path = date_to_path(date, "%Y.%m.%d", Path::new("/notes")).unwrap();
        assert_eq!(path, PathBuf::from("/notes/2024.11.25.md"));
    }

    #[test]
    fn nested_format() {
        let date = NaiveDate::from_ymd_opt(2024, 11, 25).unwrap();
        let path = date_to_path(date, "%Y/%m/%d", Path::new("/notes")).unwrap();
        assert_eq!(path, PathBuf::from("/notes/2024/11/25.md"));
    }

    #[test]
    fn invalid_format_for_date_is_none() {
        let date = NaiveDate::from_ymd_opt(2024, 11, 25).unwrap();
        assert_eq!(date_to_path(date, "%Y-%m-%d %H", Path::new("/notes")), None);
    }
}
