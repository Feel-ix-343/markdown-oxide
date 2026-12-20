use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, Weekday};

use crate::config::Settings;

/// Overrides the current date (`YYYY-MM-DD`) for every relative-date feature:
/// daily-note completion, the `today`/`next <weekday>`/`jump` commands and the
/// CLI `daily` command. Lets tests use fixed dates; unset in normal use.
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

/// The date of a daily note linked by `filename`: either its name in the
/// name part of the format, or its full folder-qualified form.
pub fn daily_note_date(context: &Settings, filename: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(filename, context.daily_note_name_format())
        .or_else(|_| NaiveDate::parse_from_str(filename, &context.dailynote))
        .ok()
}

/// `next <weekday>` / `last <weekday>` is the closest such weekday after /
/// before today, 1 to 7 days away: on a Sunday `next Monday` is tomorrow
/// (#204, #335). Completion names the days 2..=7 away that way; the days 1
/// away are `tomorrow` / `yesterday`, which the commands also accept (#420).
const WEEKDAY_WINDOW: std::ops::RangeInclusive<i64> = 1..=7;
const NAMED_WEEKDAY_WINDOW: std::ops::RangeInclusive<i64> = 2..=7;

/// The relative name of `date` seen from `today`, shared by daily-note
/// completion and the workspace commands of the same names (#420):
/// `today`, `tomorrow`, `yesterday`, `next <Weekday>` (2..=7 days ahead),
/// `last <Weekday>` (2..=7 days back).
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

fn parse_weekday(word: &str) -> Option<Weekday> {
    let word = word.to_lowercase();
    [
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
        Weekday::Sun,
    ]
    .into_iter()
    .find(|wd| {
        let full = NaiveDate::from_isoywd_opt(2024, 1, *wd)
            .map(|d| d.format("%A").to_string().to_lowercase())
            .unwrap_or_default();
        word == full || (word.len() == 3 && full.starts_with(&word))
    })
}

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

/// Parses the relative phrases the server defines itself, seen from `today`:
/// the names of [`relative_name`], a bare weekday (the next one on or after
/// today) and `in <n> day(s)/week(s)/month(s)/year(s)`.
pub fn parse_relative_phrase(today: NaiveDate, input: &str) -> Option<NaiveDate> {
    let input = input.trim().to_lowercase();
    let words: Vec<&str> = input.split_whitespace().collect();
    let first_on_or_after = |start: i64, wd: Weekday| {
        (start..start + 7)
            .map(|k| today + chrono::Duration::days(k))
            .find(|d| d.weekday() == wd)
    };
    let last_on_or_before = |start: i64, wd: Weekday| {
        (start..start + 7)
            .map(|k| today - chrono::Duration::days(k))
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
                "year" => today.checked_add_months(Months::new(12 * n)),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{parse_relative_phrase, relative_name};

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
    }
}
