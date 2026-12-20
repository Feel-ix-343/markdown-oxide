use chrono::NaiveDate;

use crate::config::Settings;

/// The date of a daily note linked by `filename`: either its name in the
/// name part of the format, or its full folder-qualified form.
pub fn daily_note_date(context: &Settings, filename: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(filename, context.daily_note_name_format())
        .or_else(|_| NaiveDate::parse_from_str(filename, &context.dailynote))
        .ok()
}

pub fn filename_is_formatted(context: &Settings, filename: &str) -> bool {
    daily_note_date(context, filename).is_some()
}
