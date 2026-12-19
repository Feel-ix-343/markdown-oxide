use std::path::{Path, PathBuf};

use crate::config::Settings;

pub fn filename_is_formatted(context: &Settings, filename: &str) -> bool {
    let try_parsed = chrono::NaiveDate::parse_from_str(filename, &context.dailynote);

    try_parsed.is_ok()
}

/// Joins `filename` onto `folder` and makes sure it ends in ".md" without
/// treating dots inside the name (e.g. "17.12.2026") as an extension.
pub fn note_path(folder: &Path, filename: &str) -> PathBuf {
    let stem = filename.strip_suffix(".md").unwrap_or(filename);
    folder.join(format!("{stem}.md"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::note_path;

    #[test]
    fn note_path_plain_format() {
        assert_eq!(
            note_path(Path::new("/notes"), "2024-11-25"),
            Path::new("/notes/2024-11-25.md")
        );
    }

    #[test]
    fn note_path_dotted_format() {
        assert_eq!(
            note_path(Path::new("/notes"), "25.11.2024"),
            Path::new("/notes/25.11.2024.md")
        );
    }

    #[test]
    fn note_path_existing_md_not_doubled() {
        assert_eq!(
            note_path(Path::new("/notes"), "2024-11-25.md"),
            Path::new("/notes/2024-11-25.md")
        );
    }

    #[test]
    fn note_path_subfolders() {
        assert_eq!(
            note_path(Path::new("/notes"), "2024/11/25"),
            Path::new("/notes/2024/11/25.md")
        );
    }
}
