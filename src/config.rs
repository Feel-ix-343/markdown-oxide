use std::path::Path;

use anyhow::anyhow;
use config::{Config, File};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use tower_lsp::lsp_types::ClientCapabilities;

#[derive(Deserialize, Debug, Clone)]
pub struct Settings {
    /// Format of daily notes
    pub dailynote: String,
    /// Diffrent pages path than default
    pub new_file_folder_path: String,
    pub daily_notes_folder: String,
    pub heading_completions: bool,
    pub title_headings: bool,
    pub unresolved_diagnostics: bool,
    pub semantic_tokens: bool,
    pub tags_in_codeblocks: bool,
    pub references_in_codeblocks: bool,
    pub include_md_extension_md_link: bool,
    pub include_md_extension_wikilink: bool,
    pub hover: bool,
    pub case_matching: Case,
    pub inlay_hints: bool,
    pub block_transclusion: bool,
    pub block_transclusion_length: EmbeddedBlockTransclusionLength,
    pub link_filenames_only: bool,
    /// Folders to exclude from vault indexing (e.g. ["Archive", "Templates"])
    pub excluded_folders: Vec<String>,
    pub heading_slug: bool,
    pub callout_completions: bool,
    /// Offer `textDocument/formatting` and `textDocument/rangeFormatting`.
    pub formatting: bool,
    pub format_trim_trailing_whitespace: bool,
    pub format_final_newline: bool,
    /// Maximum consecutive blank lines; 0 disables collapsing.
    pub format_max_blank_lines: usize,
    pub format_heading_blank_lines: bool,
    /// "keep" (default), "-", "*" or "+".
    pub format_list_marker: String,
    /// Only parse the first N lines of each file for links, headings, tags,
    /// etc. `0` (the default) indexes every line.
    pub max_indexed_lines: usize,
    /// Open notes in the editor after the server creates them (e.g. via the
    /// "Create File" code action). Forced off when the client does not
    /// support `window/showDocument` and `workspace/applyEdit`.
    pub open_created_notes: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub enum Case {
    Ignore,
    Smart,
    Respect,
}

#[derive(Clone, Debug, Deserialize)]
pub enum EmbeddedBlockTransclusionLength {
    Partial(usize),
    Full,
}

impl Settings {
    /// The daily-note format of the note's file name. Obsidian formats may
    /// contain folders (`YYYY/MM/YYYY-MM-DD`): the note is linked by its name,
    /// the last component.
    pub fn daily_note_name_format(&self) -> &str {
        self.dailynote
            .rsplit_once('/')
            .map_or(self.dailynote.as_str(), |(_, name)| name)
    }

    pub fn new(root_dir: &Path, capabilities: &ClientCapabilities) -> anyhow::Result<Settings> {
        let obsidian_daily_note_config = obsidian_daily_note_config(root_dir).unwrap_or_default();
        // Docs: leave `dailynote` blank to import the format from Obsidian.
        let default_dailynote = obsidian_daily_note_config
            .format
            .clone()
            .filter(|format| !format.is_empty())
            .unwrap_or("%Y-%m-%d".to_string());
        let obsidian_new_file_folder_path = obsidian_new_file_folder_path(root_dir);
        let expanded = shellexpand::tilde("~/.config/moxide/settings");
        let settings = Config::builder()
            .add_source(File::with_name(&expanded).required(false))
            .add_source(
                File::with_name(&format!(
                    "{}/.moxide",
                    root_dir
                        .to_str()
                        .ok_or(anyhow!("Can't convert root_dir to str"))?
                ))
                .required(false),
            )
            .set_default(
                "new_file_folder_path",
                obsidian_new_file_folder_path.unwrap_or("".to_string()),
            )?
            .set_default(
                "daily_notes_folder",
                obsidian_daily_note_config.folder.unwrap_or("".to_string()),
            )?
            .set_default(
                "dailynote",
                obsidian_daily_note_config
                    .format
                    .unwrap_or("%Y-%m-%d".to_string()),
            )?
            .set_default("heading_completions", true)?
            .set_default("unresolved_diagnostics", true)?
            .set_default("title_headings", true)?
            .set_default("semantic_tokens", true)?
            .set_default("tags_in_codeblocks", false)?
            .set_default("references_in_codeblocks", false)?
            .set_default("include_md_extension_md_link", false)?
            .set_default("include_md_extension_wikilink", false)?
            .set_default("hover", true)?
            .set_default("case_matching", "Smart")?
            .set_default("inlay_hints", true)?
            .set_default("block_transclusion", true)?
            .set_default("block_transclusion_length", "Full")?
            .set_override_option(
                "semantic_tokens",
                capabilities.text_document.as_ref().and_then(|it| {
                    match it.semantic_tokens.is_none() {
                        true => Some(false),
                        false => None,
                    }
                }),
            )?
            .set_default("link_filenames_only", false)?
            .set_default("excluded_folders", Vec::<String>::new())?
            .set_default("heading_slug", false)?
            .set_default("callout_completions", true)?
            .set_default("formatting", true)?
            .set_default("format_trim_trailing_whitespace", true)?
            .set_default("format_final_newline", true)?
            .set_default("format_max_blank_lines", 1)?
            .set_default("format_heading_blank_lines", true)?
            .set_default("format_list_marker", "keep")?
            .set_default("max_indexed_lines", 0)?
            .set_default("open_created_notes", true)?
            .set_override_option(
                "open_created_notes",
                match client_can_open_created_notes(capabilities) {
                    true => None,
                    false => Some(false),
                },
            )?
            .build()
            .map_err(|err| anyhow!("Build err: {err}"))?;

        let mut settings = settings.try_deserialize::<Settings>()?;
        if settings.dailynote.trim().is_empty() {
            settings.dailynote = default_dailynote;
        }

        anyhow::Ok(settings)
    }
}

/// Opening a created note needs `window/showDocument`, and the server applies
/// the note-creating edit itself, which needs `workspace/applyEdit`.
fn client_can_open_created_notes(capabilities: &ClientCapabilities) -> bool {
    let show_document = capabilities
        .window
        .as_ref()
        .and_then(|window| window.show_document.as_ref())
        .is_some_and(|show_document| show_document.support);
    let apply_edit = capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.apply_edit)
        .unwrap_or(false);
    show_document && apply_edit
}

#[derive(Deserialize, Debug, Default)]
struct ObsidianDailyNoteConfig {
    folder: Option<String>,
    format: Option<String>,
}

fn obsidian_daily_note_config(root_dir: &Path) -> Option<ObsidianDailyNoteConfig> {
    let daily_notes_config_file = root_dir.join(".obsidian").join("daily-notes.json");
    let file = std::fs::read_to_string(daily_notes_config_file).ok()?;
    let config: ObsidianDailyNoteConfig = serde_json::from_str(&file).ok()?;

    Some(ObsidianDailyNoteConfig {
        folder: config.folder,
        format: config.format.map(|x| convert_momentjs_to_chrono_format(&x)),
    })
}

fn obsidian_new_file_folder_path(root_dir: &Path) -> Option<String> {
    let obsidian_settings_file = root_dir.join(".obsidian").join("app.json");
    let file = std::fs::read(obsidian_settings_file).ok();
    let config: Option<HashMap<String, Value>> = file.and_then(|file| {
        let parsed = serde_json::from_slice(&file);
        parsed.ok()
    });

    let new_file_folder_path = config.as_ref().and_then(|config| {
        let path = config
            .get("newFileFolderPath")
            .and_then(|value| value.as_str())
            .map(String::from);

        if config.get("newFileLocation").and_then(|v| v.as_str()) == Some("folder") {
            path
        } else {
            None
        }
    });

    new_file_folder_path
}

use std::collections::HashMap;

// GPT-4 code
fn momentjs_to_chrono_format_map() -> IndexMap<&'static str, &'static str> {
    let mut map = IndexMap::new();

    // Year
    map.insert("YYYY", "%Y");
    map.insert("YY", "%y");

    // Month
    map.insert("MMMM", "%B");
    map.insert("MMM", "%b");
    map.insert("MM", "%m");
    map.insert("M", "%-m");

    // Day
    map.insert("DD", "%d");
    map.insert("D", "%-d");

    // Weekday
    map.insert("dddd", "%A");
    map.insert("ddd", "%a");

    map
}

// GPT-4 code
fn convert_momentjs_to_chrono_format(moment_format: &str) -> String {
    let format_map = momentjs_to_chrono_format_map();
    let mut chrono_format = moment_format.to_string();

    for (moment_token, chrono_token) in format_map.iter() {
        chrono_format = chrono_format.replace(moment_token, chrono_token);
    }

    chrono_format
}

#[cfg(test)]
mod test {

    use std::path::PathBuf;

    use tower_lsp::lsp_types::{
        ClientCapabilities, ShowDocumentClientCapabilities, WindowClientCapabilities,
        WorkspaceClientCapabilities,
    };

    use crate::config::{
        convert_momentjs_to_chrono_format, obsidian_daily_note_config,
        obsidian_new_file_folder_path, Settings,
    };

    #[test]
    fn test_format_conversion() {
        let moment_format = "YYYY-MM-DD";
        let chrono_format = convert_momentjs_to_chrono_format(moment_format);
        assert_eq!(chrono_format, "%Y-%m-%d");
    }

    #[test]
    fn test_daily_note_config() {
        let daily_notes_config = obsidian_daily_note_config(&root_dir()).unwrap();
        assert_eq!(daily_notes_config.format, Some("%Y-%m-%d".to_string()));
        assert_eq!(
            daily_notes_config.folder,
            Some("the-daily-notes-folder".to_string())
        );
    }

    #[test]
    fn test_new_file_folder_path() {
        let new_file_folder_path = obsidian_new_file_folder_path(&root_dir());
        assert_eq!(
            new_file_folder_path,
            Some("the-new-file-folder".to_string())
        );
    }

    fn capabilities(show_document: bool) -> ClientCapabilities {
        ClientCapabilities {
            window: Some(WindowClientCapabilities {
                show_document: Some(ShowDocumentClientCapabilities {
                    support: show_document,
                }),
                ..Default::default()
            }),
            workspace: Some(WorkspaceClientCapabilities {
                apply_edit: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// A fresh vault directory, optionally containing a `.moxide.toml`.
    fn temp_vault(name: &str, moxide_toml: Option<&str>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "moxide-config-test-{}-{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(contents) = moxide_toml {
            std::fs::write(dir.join(".moxide.toml"), contents).unwrap();
        }
        dir
    }

    #[test]
    fn test_open_created_notes_defaults_to_true() {
        let dir = temp_vault("open-default", None);
        let settings = Settings::new(&dir, &capabilities(true)).unwrap();
        assert!(settings.open_created_notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_open_created_notes_can_be_disabled() {
        let dir = temp_vault("open-disabled", Some("open_created_notes = false\n"));
        let settings = Settings::new(&dir, &capabilities(true)).unwrap();
        assert!(!settings.open_created_notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_open_created_notes_off_without_show_document_support() {
        let dir = temp_vault("open-unsupported", Some("open_created_notes = true\n"));
        assert!(
            !Settings::new(&dir, &capabilities(false))
                .unwrap()
                .open_created_notes
        );
        assert!(
            !Settings::new(&dir, &ClientCapabilities::default())
                .unwrap()
                .open_created_notes
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_open_created_notes_off_without_apply_edit_support() {
        let dir = temp_vault("open-no-apply-edit", None);
        let mut caps = capabilities(true);
        caps.workspace = None;
        assert!(!Settings::new(&dir, &caps).unwrap().open_created_notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn root_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("TestFiles")
    }
}
