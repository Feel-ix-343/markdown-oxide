use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Result};
use chrono::{Days, NaiveDate};
use clap::{Parser, Subcommand};
use fuzzydate::parse_relative_to;

use crate::config::Settings;
use crate::vault::note_path_with_md_extension;

#[derive(Parser)]
#[command(name = "markdown-oxide")]
#[command(
    author,
    version,
    about = "A PKM LSP for markdown files",
    long_about = "A PKM LSP for markdown files.\n\nWhen run without a command, starts the LSP server for use with text editors."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Open a daily note in your editor
    Daily {
        /// Date specification (e.g., "today", "yesterday", "tomorrow", "next monday", "+1", "-1")
        #[arg(default_value = "today")]
        date: Vec<String>,
    },
    /// Open the configuration file in your editor
    Config,
}

fn get_editor() -> String {
    // An empty or blank value counts as unset: run through `sh -c`, it would otherwise
    // try to execute the note itself.
    let non_blank = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());

    non_blank("EDITOR")
        .or_else(|| non_blank("VISUAL"))
        .unwrap_or_else(|| {
            if cfg!(target_os = "windows") {
                "notepad".to_string()
            } else {
                "vi".to_string()
            }
        })
}

/// Splits an editor command line into program and arguments.
///
/// Whitespace separates words, and double or single quotes group a word that contains
/// spaces (the quotes are dropped). Backslashes are kept as they are, so Windows paths
/// such as `"C:\Program Files\Notepad++\notepad++.exe" -multiInst` survive.
fn split_editor_words(editor: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;

    for c in editor.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                in_word = true;
            }
            None if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            None => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

/// Builds the command that opens `path` in the user's editor.
///
/// `$EDITOR` often carries arguments, such as `zed -w` or `code --wait`, so it is run
/// through the shell the way git does, rather than as a single program name.
fn editor_command(editor: &str, path: &Path) -> Command {
    if cfg!(target_os = "windows") {
        let mut words = split_editor_words(editor).into_iter();
        let mut command = Command::new(words.next().unwrap_or_else(|| "notepad".to_string()));
        command.args(words).arg(path);
        command
    } else {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("{editor} \"$@\""))
            .arg(editor)
            .arg(path);
        command
    }
}

fn open_in_editor(path: &Path) -> Result<()> {
    let editor = get_editor();
    let status = editor_command(&editor, path).status()?;

    if !status.success() {
        return Err(anyhow!("Editor '{}' exited with error", editor));
    }

    Ok(())
}

fn parse_relative_directive(input: &str) -> Option<i64> {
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

fn date_to_path(date: NaiveDate, dailynote_format: &str, daily_notes_folder: &Path) -> PathBuf {
    let filename = date.format(dailynote_format).to_string();
    note_path_with_md_extension(&daily_notes_folder.join(filename))
}

fn resolve_date(date_str: &str) -> Result<NaiveDate> {
    let today = crate::daily::today();

    if let Some(offset) = parse_relative_directive(date_str) {
        let target_date = if offset >= 0 {
            today.checked_add_days(Days::new(offset as u64))
        } else {
            today.checked_sub_days(Days::new((-offset) as u64))
        };
        target_date.ok_or_else(|| anyhow!("Invalid date offset: {}", date_str))
    } else {
        parse_relative_to(date_str, crate::daily::now())
            .map(|dt| dt.date())
            .map_err(|_| anyhow!("Could not parse date: {}", date_str))
    }
}

pub fn run_daily(date_args: Vec<String>, root_dir: &Path) -> Result<()> {
    let settings = Settings::new(root_dir, &Default::default())?;
    let daily_note_format = &settings.dailynote;
    let daily_notes_folder = root_dir.join(&settings.daily_notes_folder);

    let date_str = if date_args.is_empty() {
        "today".to_string()
    } else {
        date_args.join(" ")
    };

    let date = resolve_date(&date_str)?;
    let path = date_to_path(date, daily_note_format, &daily_notes_folder);

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    if !path.exists() {
        File::create(&path)?;
    }

    open_in_editor(&path)
}

pub fn run_config(root_dir: &Path) -> Result<()> {
    let local_config = root_dir.join(".moxide.toml");
    let global_config = shellexpand::tilde("~/.config/moxide/settings.toml").to_string();
    let global_config_path = PathBuf::from(&global_config);

    let config_path = if local_config.exists() {
        local_config
    } else if global_config_path.exists() {
        global_config_path
    } else {
        if let Some(parent) = global_config_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        File::create(&global_config_path)?;
        global_config_path
    };

    open_in_editor(&config_path)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[cfg(unix)]
    #[test]
    fn editor_with_arguments_is_run_through_the_shell() {
        let path = std::path::Path::new("/tmp/a note.md");
        let output = editor_command("printf %s", path).output().unwrap();

        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "/tmp/a note.md");
    }

    #[cfg(unix)]
    #[test]
    fn editor_quoted_arguments_and_spaced_path_reach_the_program_intact() {
        let path = std::path::Path::new("/tmp/my vault/a note.md");
        let output = editor_command("printf '[%s]' --flag 'a b' \"c  d\"", path)
            .output()
            .unwrap();

        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "[--flag][a b][c  d][/tmp/my vault/a note.md]"
        );
    }

    #[test]
    fn split_editor_words_handles_arguments_and_quotes() {
        assert_eq!(split_editor_words("code --wait"), ["code", "--wait"]);
        assert_eq!(
            split_editor_words("  nvim   -u NONE "),
            ["nvim", "-u", "NONE"]
        );
        assert_eq!(
            split_editor_words("emacsclient -c -a \"\""),
            ["emacsclient", "-c", "-a", ""]
        );
        assert_eq!(
            split_editor_words("editor --flag 'a b'"),
            ["editor", "--flag", "a b"]
        );
        assert!(split_editor_words("   ").is_empty());
    }

    #[test]
    fn split_editor_words_keeps_windows_paths_with_spaces() {
        assert_eq!(
            split_editor_words(
                r#""C:\Program Files\Notepad++\notepad++.exe" -multiInst -nosession"#
            ),
            [
                r"C:\Program Files\Notepad++\notepad++.exe",
                "-multiInst",
                "-nosession"
            ]
        );
        assert_eq!(
            split_editor_words(r"C:\tools\vim.exe"),
            [r"C:\tools\vim.exe"]
        );
    }

    #[test]
    fn test_parse_relative_directive() {
        assert_eq!(parse_relative_directive("prev"), Some(-1));
        assert_eq!(parse_relative_directive("next"), Some(1));
        assert_eq!(parse_relative_directive("+1"), Some(1));
        assert_eq!(parse_relative_directive("-1"), Some(-1));
        assert_eq!(parse_relative_directive("+7"), Some(7));
        assert_eq!(parse_relative_directive("-7"), Some(-7));
        assert_eq!(parse_relative_directive("invalid"), None);
    }

    #[test]
    fn test_resolve_date_today() {
        let today = crate::daily::today();
        assert_eq!(resolve_date("today").unwrap(), today);
    }

    #[test]
    fn test_resolve_date_relative() {
        let today = crate::daily::today();
        let tomorrow = today.checked_add_days(Days::new(1)).unwrap();
        let yesterday = today.checked_sub_days(Days::new(1)).unwrap();

        assert_eq!(resolve_date("+1").unwrap(), tomorrow);
        assert_eq!(resolve_date("-1").unwrap(), yesterday);
        assert_eq!(resolve_date("next").unwrap(), tomorrow);
        assert_eq!(resolve_date("prev").unwrap(), yesterday);
    }

    #[test]
    fn test_date_to_path() {
        let date = NaiveDate::from_ymd_opt(2024, 11, 25).unwrap();
        let path = date_to_path(date, "%Y-%m-%d", Path::new("/notes"));
        assert_eq!(path, PathBuf::from("/notes/2024-11-25.md"));
    }

    #[test]
    fn test_date_to_path_with_dotted_format() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let path = date_to_path(date, "%Y.%m.%d", Path::new("/notes"));
        assert_eq!(path, PathBuf::from("/notes/2026.12.15.md"));
    }
}
