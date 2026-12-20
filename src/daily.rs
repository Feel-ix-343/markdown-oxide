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
use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, Weekday};

use crate::config::Settings;

/// Overrides the current date (`YYYY-MM-DD`) for every relative-date feature: daily-note
/// completion, the `today`/`next <weekday>`/`jump` commands and the CLI `daily` command.
/// Lets tests use fixed dates; unset in normal use.
pub const TODAY_ENV: &str = "MOXIDE_TODAY";

/// Today's date: `$MOXIDE_TODAY` when set to a valid date, else the local date.
pub fn today() -> NaiveDate {
    std::env::var(TODAY_ENV)
        .ok()
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(|| Local::now().date_naive())
}

/// The current local date and time, on the date of [`today`].
pub fn now() -> NaiveDateTime {
    today().and_time(Local::now().time())
}

/// fuzzydate, relative to [`now`] (so `$MOXIDE_TODAY` applies to its phrases too).
pub fn fuzzy_parse(input: &str) -> fuzzydate::NaiveOutput {
    fuzzydate::parse_relative_to(input, now())
}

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
    let today = today();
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

/// `next <weekday>` / `last <weekday>` is the closest such weekday after / before today, 1 to
/// 7 days away: on a Sunday `next Monday` is tomorrow (#204, #335). Completion names the days
/// 2..=7 away that way; the days 1 away are `tomorrow` / `yesterday`, which the commands also
/// accept (#420).
const WEEKDAY_WINDOW: std::ops::RangeInclusive<i64> = 1..=7;
const NAMED_WEEKDAY_WINDOW: std::ops::RangeInclusive<i64> = 2..=7;

/// The relative name of `date` seen from `today`, shared by daily-note completion and the
/// workspace commands of the same names (#420): `today`, `tomorrow`, `yesterday`,
/// `next <Weekday>` (2..=7 days ahead), `last <Weekday>` (2..=7 days back).
pub fn relative_name(today: NaiveDate, date: NaiveDate) -> Option<String> {
    match (date - today).num_days() {
        0 => Some("today".to_string()),
        1 => Some("tomorrow".to_string()),
        -1 => Some("yesterday".to_string()),
        n if NAMED_WEEKDAY_WINDOW.contains(&n) => Some(format!("next {}", date.format("%A"))),
        n if NAMED_WEEKDAY_WINDOW.contains(&-n) => Some(format!("last {}", date.format("%A"))),
        _ => None,
    }
}

const WEEKDAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

/// A weekday by its English name or three-letter abbreviation (lowercase input).
fn parse_weekday(word: &str) -> Option<Weekday> {
    WEEKDAYS.into_iter().find(|wd| {
        let full = NaiveDate::from_isoywd_opt(2024, 1, *wd)
            .map(|d| d.format("%A").to_string().to_lowercase())
            .unwrap_or_default();
        word == full || (word.len() == 3 && full.starts_with(word))
    })
}

/// Digits, `a`/`an`, or a number word up to twelve.
fn parse_count(word: &str) -> Option<u32> {
    const WORDS: [&str; 13] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve",
    ];
    match word {
        "a" | "an" => Some(1),
        _ => word
            .parse()
            .ok()
            .or_else(|| WORDS.iter().position(|w| *w == word).map(|n| n as u32)),
    }
}

/// The relative phrases the server defines itself, seen from `today`: the names of
/// [`relative_name`], a bare weekday (the next one on or after today) and
/// `in <n> day(s)/week(s)/month(s)/year(s)`. Other phrases are left to fuzzydate.
pub fn parse_relative_phrase(today: NaiveDate, input: &str) -> Option<NaiveDate> {
    let input = input.trim().to_lowercase();
    let words: Vec<&str> = input.split_whitespace().collect();
    let first_on_or_after = |start: i64, wd: Weekday| {
        (start..start + 7)
            .filter_map(|k| today.checked_add_signed(chrono::Duration::try_days(k)?))
            .find(|d| d.weekday() == wd)
    };
    let last_on_or_before = |start: i64, wd: Weekday| {
        (start..start + 7)
            .filter_map(|k| today.checked_sub_signed(chrono::Duration::try_days(k)?))
            .find(|d| d.weekday() == wd)
    };
    match words.as_slice() {
        ["today"] => Some(today),
        ["tomorrow"] => today.checked_add_days(Days::new(1)),
        ["yesterday"] => today.checked_sub_days(Days::new(1)),
        [word] => first_on_or_after(0, parse_weekday(word)?),
        ["next", word] => first_on_or_after(*WEEKDAY_WINDOW.start(), parse_weekday(word)?),
        ["last", word] => last_on_or_before(*WEEKDAY_WINDOW.start(), parse_weekday(word)?),
        ["in", count, unit] => {
            let n = parse_count(count)?;
            match unit.trim_end_matches('s') {
                "day" => today.checked_add_days(Days::new(n as u64)),
                "week" => today.checked_add_days(Days::new(7 * n as u64)),
                "month" => today.checked_add_months(Months::new(n)),
                "year" => today.checked_add_months(Months::new(n.checked_mul(12)?)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// LSP `jump` resolution (`main`'s commands::jump): None -> now; a relative directive -> that
/// day; one of the server's own relative phrases ([`parse_relative_phrase`]) -> that day;
/// anything else -> fuzzydate.
pub fn resolve_moment(directive: Option<&str>) -> Option<DailyMoment> {
    match directive {
        None => Some(DailyMoment::DateTime(now())),
        Some(s) => match parse_relative_directive(s) {
            Some(offset) => offset_date(offset).map(DailyMoment::Date),
            None => match parse_relative_phrase(today(), s) {
                Some(date) => Some(DailyMoment::Date(date)),
                None => fuzzy_parse(s).ok().map(DailyMoment::DateTime),
            },
        },
    }
}

/// CLI resolution (`main`'s cli::resolve_date): relative directive or fuzzydate, as a date.
pub fn resolve_date(date_str: &str) -> Result<NaiveDate> {
    if let Some(offset) = parse_relative_directive(date_str) {
        offset_date(offset).ok_or_else(|| anyhow!("Invalid date offset: {}", date_str))
    } else {
        fuzzy_parse(date_str)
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

/// The date of a daily note linked by `filename`: either its name in the name part of the
/// format (`main`'s `daily_note_date`, #541), or its full folder-qualified form.
pub fn daily_note_date(settings: &Settings, filename: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(filename, settings.daily_note_name_format())
        .or_else(|_| NaiveDate::parse_from_str(filename, &settings.dailynote))
        .ok()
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

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn names_and_commands_agree() {
        let sunday = d("2026-12-20");
        for k in -10..=10 {
            let date = sunday + chrono::Duration::days(k);
            if let Some(name) = relative_name(sunday, date) {
                assert_eq!(parse_relative_phrase(sunday, &name), Some(date), "{name}");
            }
        }
        assert_eq!(
            relative_name(sunday, d("2026-12-27")).unwrap(),
            "next Sunday"
        );
        assert_eq!(
            relative_name(sunday, d("2026-12-13")).unwrap(),
            "last Sunday"
        );
        assert_eq!(relative_name(sunday, d("2026-12-28")), None);
        assert_eq!(relative_name(sunday, d("2026-12-12")), None);
    }

    /// #204, #335: `next <weekday>` is the closest such weekday after today.
    #[test]
    fn next_weekday_is_the_closest_one() {
        let sunday = d("2026-12-20");
        assert_eq!(
            parse_relative_phrase(sunday, "next monday"),
            Some(d("2026-12-21"))
        );
        assert_eq!(
            parse_relative_phrase(sunday, "next sunday"),
            Some(d("2026-12-27"))
        );
        assert_eq!(
            parse_relative_phrase(sunday, "last saturday"),
            Some(d("2026-12-19"))
        );
        let saturday = d("2026-01-10");
        assert_eq!(
            parse_relative_phrase(saturday, "next monday"),
            Some(d("2026-01-12"))
        );
    }

    #[test]
    fn bare_weekday_and_in_phrases() {
        let sunday = d("2026-12-20");
        assert_eq!(parse_relative_phrase(sunday, "sunday"), Some(sunday));
        assert_eq!(
            parse_relative_phrase(sunday, "Friday"),
            Some(d("2026-12-25"))
        );
        assert_eq!(
            parse_relative_phrase(sunday, "in 3 days"),
            Some(d("2026-12-23"))
        );
        assert_eq!(
            parse_relative_phrase(sunday, "in two weeks"),
            Some(d("2027-01-03"))
        );
        assert_eq!(
            parse_relative_phrase(sunday, "in a month"),
            Some(d("2027-01-20"))
        );
        assert_eq!(parse_relative_phrase(sunday, "in 3 fortnights"), None);
        assert_eq!(parse_relative_phrase(sunday, "bogus words"), None);
        assert_eq!(parse_relative_phrase(sunday, "this friday"), None);
    }

    #[test]
    fn test_string_to_file() {
        let moment = resolve_moment(Some("today")).unwrap();
        assert!(matches!(moment, DailyMoment::Date(_)));
        let root = std::fs::canonicalize("./").unwrap();
        let path = note_path(&root, &moment.format("%Y-%m-%d").unwrap());
        assert!(path.to_string_lossy().ends_with(".md"));
    }

    #[test]
    fn test_resolve_moment() {
        let today = today();
        assert_eq!(resolve_moment(Some("+0")), Some(DailyMoment::Date(today)));
        assert_eq!(
            resolve_moment(Some("prev")),
            Some(DailyMoment::Date(today.pred_opt().unwrap()))
        );
        assert!(matches!(
            resolve_moment(None),
            Some(DailyMoment::DateTime(_))
        ));
        assert!(matches!(
            resolve_moment(Some("next week")),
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
