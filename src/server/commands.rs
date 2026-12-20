//! `workspace/executeCommand` with `main`'s semantics.

use std::fs::File;
use std::path::Path;

use serde_json::Value;
use tower_lsp::jsonrpc::{Error, ErrorCode, Result};
use tower_lsp::lsp_types::{Location, MessageType, ShowDocumentParams, Url, WorkspaceEdit};
use tower_lsp::Client;

use crate::config::Settings;
use crate::daily;
use crate::features::code_actions::OPEN_NOTE_COMMAND;
use crate::features::code_lens::FindReferencesData;

/// The lens argument of a `moxide.findReferences` / `moxide.referenceLocations` call.
pub fn lens_data(arguments: &[Value]) -> Option<FindReferencesData> {
    arguments
        .iter()
        .find_map(|arg| serde_json::from_value::<FindReferencesData>(arg.clone()).ok())
}

/// Commands advertised in `ExecuteCommandOptions` (same list and order as `main`; `next
/// <weekday>` advertised since #420, `moxide.referenceLocations` since #625, `moxide.openNote`
/// since #618).
pub const ADVERTISED_COMMANDS: &[&str] = &[
    "apply_edits",
    "jump",
    "moxide.findReferences",
    "moxide.referenceLocations",
    OPEN_NOTE_COMMAND,
    "tomorrow",
    "today",
    "yesterday",
    "last friday",
    "last saturday",
    "last sunday",
    "last monday",
    "last tuesday",
    "last wednesday",
    "last thursday",
    "next friday",
    "next saturday",
    "next sunday",
    "next monday",
    "next tuesday",
    "next wednesday",
    "next thursday",
    "friday",
    "saturday",
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
];

/// Date commands accepted by dispatch (`main`'s list): every advertised relative name. Bare
/// weekdays open the next one on or after today; `next/last <weekday>` the one 2..=8 days
/// ahead/back, as completion names it (#420).
pub const DATE_COMMANDS: &[&str] = &[
    "tomorrow",
    "today",
    "yesterday",
    "last friday",
    "last saturday",
    "last sunday",
    "last monday",
    "last tuesday",
    "last wednesday",
    "last thursday",
    "next friday",
    "next saturday",
    "next sunday",
    "next monday",
    "next tuesday",
    "next wednesday",
    "next thursday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command<'a> {
    ApplyEdits,
    Jump,
    FindReferences,
    /// Resolves the locations of a code lens that omitted them (main #625; used by the VSCode
    /// extension before peeking). Returns the locations as JSON.
    ReferenceLocations,
    /// Applies a note-creating code action's edit, then opens the note (main #618, #491).
    OpenNote,
    Date(&'a str),
    Unknown(&'a str),
}

pub fn classify(command: &str) -> Command<'_> {
    match command {
        "apply_edits" => Command::ApplyEdits,
        "jump" => Command::Jump,
        "moxide.findReferences" => Command::FindReferences,
        "moxide.referenceLocations" => Command::ReferenceLocations,
        OPEN_NOTE_COMMAND => Command::OpenNote,
        c if DATE_COMMANDS.contains(&c) => Command::Date(c),
        c => Command::Unknown(c),
    }
}

pub async fn execute(
    client: &Client,
    root_dir: &Path,
    settings: &Settings,
    command: &str,
    arguments: Vec<Value>,
    lens_locations: Option<Vec<Location>>,
) -> Result<Option<Value>> {
    match classify(command) {
        Command::ApplyEdits => {
            let edits: Vec<WorkspaceEdit> = arguments
                .into_iter()
                .filter_map(|arg| serde_json::from_value::<WorkspaceEdit>(arg).ok())
                .collect();
            for edit in edits {
                let _ = client.apply_edit(edit).await;
            }
            Ok(None)
        }
        Command::Jump => {
            let jump_to = arguments.first().and_then(|val| val.as_str());
            jump(client, root_dir, settings, jump_to).await
        }
        Command::FindReferences => {
            // CodeLens command: VSCode handles it client-side (editor.action.peekLocations).
            // Other editors (e.g. kakoune-lsp) send it back; show the first location. Large
            // lenses omit their locations; the server resolved them (`lens_locations`).
            if let Some(first) = lens_locations.as_ref().and_then(|l| l.first()) {
                let _ = client
                    .show_document(ShowDocumentParams {
                        uri: first.uri.clone(),
                        external: Some(false),
                        take_focus: Some(true),
                        selection: Some(first.range),
                    })
                    .await;
            }
            Ok(None)
        }
        Command::ReferenceLocations => {
            Ok(serde_json::to_value(lens_locations.unwrap_or_default()).ok())
        }
        Command::OpenNote => open_note(client, settings, arguments).await,
        Command::Date(day) => jump(client, root_dir, settings, Some(day)).await,
        Command::Unknown(command) => {
            client
                .log_message(MessageType::WARNING, format!("Unknown command: {command}"))
                .await;
            Err(Error {
                code: ErrorCode::InvalidParams,
                message: format!("Unknown command: {command}").into(),
                data: None,
            })
        }
    }
}

/// `moxide.openNote` (main #618): run by clients for a note-creating code action (see
/// `code_actions::note_creating_action`). Apply the edit that creates the note, then open it.
async fn open_note(
    client: &Client,
    settings: &Settings,
    arguments: Vec<Value>,
) -> Result<Option<Value>> {
    let mut args = arguments.into_iter();
    let Some(uri) = args
        .next()
        .and_then(|arg| arg.as_str().and_then(|uri| Url::parse(uri).ok()))
    else {
        return Err(Error::invalid_params(format!(
            "{OPEN_NOTE_COMMAND} expects a document uri argument"
        )));
    };
    let edit = match args.next().map(serde_json::from_value::<WorkspaceEdit>) {
        Some(Ok(edit)) => Some(edit),
        Some(Err(e)) => {
            return Err(Error::invalid_params(format!(
                "{OPEN_NOTE_COMMAND}: invalid workspace edit: {e}"
            )))
        }
        None => None,
    };

    if let Some(edit) = edit {
        let applied = client
            .apply_edit(edit)
            .await
            .map(|response| response.applied)
            .unwrap_or(false);
        if !applied {
            client
                .log_message(
                    MessageType::WARNING,
                    format!("The editor did not create {uri}; not opening it"),
                )
                .await;
            return Ok(None);
        }
    }

    if !settings.open_created_notes {
        return Ok(None);
    }

    client
        .show_document(ShowDocumentParams {
            uri,
            external: Some(false),
            take_focus: Some(true),
            selection: None,
        })
        .await
        .map(|success| Some(success.into()))
}

/// Open (creating if needed) the daily note for `jump_to` (`main`'s commands::jump).
pub async fn jump(
    client: &Client,
    root_dir: &Path,
    settings: &Settings,
    jump_to: Option<&str>,
) -> Result<Option<Value>> {
    let uri = daily::resolve_moment(jump_to)
        .and_then(|moment| daily::daily_note_path(root_dir, settings, moment))
        .and_then(|path| super::uri::from_path(&path).map(|uri| (path, uri)));

    match uri {
        Some((path, uri)) => {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = File::create_new(&path);

            client
                .show_document(ShowDocumentParams {
                    uri,
                    external: Some(false),
                    take_focus: Some(true),
                    selection: None,
                })
                .await
                .map(|success| Some(success.into()))
        }
        None => {
            let parsed = jump_to.map(fuzzydate::parse);
            client
                .log_message(
                    MessageType::ERROR,
                    format!("could not parse {jump_to:?}: {parsed:?}"),
                )
                .await;
            Err(Error::invalid_params(format!(
                "Could not parse journal format ({jump_to:?}) as a valid uri: {parsed:?}."
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_matches_main() {
        assert_eq!(classify("apply_edits"), Command::ApplyEdits);
        assert_eq!(classify("jump"), Command::Jump);
        assert_eq!(classify("moxide.findReferences"), Command::FindReferences);
        assert_eq!(
            classify("moxide.referenceLocations"),
            Command::ReferenceLocations
        );
        assert_eq!(classify("moxide.openNote"), Command::OpenNote);
        assert_eq!(classify("today"), Command::Date("today"));
        assert_eq!(classify("next monday"), Command::Date("next monday"));
        assert_eq!(classify("last friday"), Command::Date("last friday"));
        assert_eq!(classify("monday"), Command::Date("monday"));
        assert_eq!(classify("rm -rf"), Command::Unknown("rm -rf"));
    }

    #[test]
    fn advertised_list_is_mains() {
        assert_eq!(ADVERTISED_COMMANDS.len(), 29);
        assert_eq!(ADVERTISED_COMMANDS[2], "moxide.findReferences");
        assert_eq!(ADVERTISED_COMMANDS[3], "moxide.referenceLocations");
        assert_eq!(ADVERTISED_COMMANDS[4], "moxide.openNote");
        assert_eq!(classify(ADVERTISED_COMMANDS[4]), Command::OpenNote);
        // every advertised date command is dispatched
        for c in &ADVERTISED_COMMANDS[5..] {
            assert_eq!(classify(c), Command::Date(c));
        }
    }
}
