use std::path::{Path, PathBuf};

use pathdiff::diff_paths;
use ropey::Rope;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionOrCommand, CodeActionParams, Command, CreateFile, CreateFileOptions,
    DocumentChangeOperation, DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier,
    Position, Range, ResourceOp, TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

use crate::{
    config::Settings,
    daily::daily_note_date,
    diagnostics::path_unresolved_references,
    vault::{
        has_non_markdown_extension, note_path_with_md_extension, strip_md_extension, Reference,
        ReferenceData, Referenceable, Vault,
    },
};

/// Path of the note a "Create File" action makes for an unresolved link.
///
/// Returns `None` for links to attachments such as `image.png`, which are not notes.
/// Dots in the note name are kept: `v1.2 notes` maps to `v1.2 notes.md`.
fn new_note_path(root_dir: &Path, settings: &Settings, link_path: &str) -> Option<PathBuf> {
    if has_non_markdown_extension(link_path) {
        return None;
    }

    let mut path = root_dir.to_path_buf();
    if let Some(date) = daily_note_date(settings, link_path) {
        // Daily notes go where `jump`/`today` put them: the daily folder plus
        // the full format, which may contain folders (#541).
        path.push(&settings.daily_notes_folder);
        path.push(date.format(&settings.dailynote).to_string());
    } else if link_path.contains('/') {
        // A folder-qualified link names its path from the vault root; the new
        // note must be there to resolve it.
        path.push(link_path);
    } else {
        path.push(&settings.new_file_folder_path);
        path.push(link_path);
    }

    Some(note_path_with_md_extension(&path))
}

/// The existing note that the file part of a heading link resolves to.
fn resolved_note(
    vault: &Vault,
    path: &Path,
    link_path: &str,
    data: &ReferenceData,
) -> Option<PathBuf> {
    let file_link = Reference::WikiFileLink(ReferenceData {
        reference_text: link_path.to_string(),
        display_text: None,
        range: data.range,
    });
    vault
        .select_referenceables_for_reference(&file_link, path)
        .into_iter()
        .find_map(|referenceable| match referenceable {
            Referenceable::File(file_path, _) => Some(file_path.clone()),
            _ => None,
        })
}

/// Server command that creates a note and opens it in the editor.
/// Arguments: `[uri, edit]`. The server applies `edit` with
/// `workspace/applyEdit` and, once the client confirms it, opens `uri` with
/// `window/showDocument`.
pub const OPEN_NOTE_COMMAND: &str = "moxide.openNote";

/// Code action whose `edit` creates the note at `uri`.
///
/// With `open_created_notes` on (it is forced off for clients without
/// `window/showDocument` or `workspace/applyEdit`) and the note not on disk yet,
/// the edit travels inside the `moxide.openNote` command instead of the
/// action's `edit` field. Some clients, Zed among them, skip a code action's
/// command when the action also has an edit, so the server applies the edit
/// itself and then opens the note.
fn note_creating_action(
    settings: &Settings,
    title: String,
    uri: &Url,
    edit: WorkspaceEdit,
    creates_note: bool,
) -> CodeActionOrCommand {
    if settings.open_created_notes && creates_note {
        if let Ok(edit) = serde_json::to_value(&edit) {
            return CodeActionOrCommand::CodeAction(CodeAction {
                title,
                command: Some(Command {
                    title: "Open created note".into(),
                    command: OPEN_NOTE_COMMAND.into(),
                    arguments: Some(vec![serde_json::Value::String(uri.to_string()), edit]),
                }),
                ..Default::default()
            });
        }
    }

    CodeActionOrCommand::CodeAction(CodeAction {
        title,
        edit: Some(edit),
        ..Default::default()
    })
}

fn end_of_document_position(file: Option<&Rope>) -> Position {
    let Some(file) = file else {
        return Position::default();
    };

    let line = file.len_lines().saturating_sub(1);
    Position {
        line: line as u32,
        character: file.line(line).len_chars() as u32,
    }
}

pub fn code_actions(
    vault: &Vault,
    params: &CodeActionParams,
    path: &Path,
    settings: &Settings,
) -> Option<Vec<CodeActionOrCommand>> {
    // Diagnostics
    // get all links for changed file

    let toc_action = crate::toc::toc_code_action(vault, path, params.range.start.line, settings);

    let unresolved = path_unresolved_references(vault, path).unwrap_or_default();

    let unresolved_file_links = unresolved;

    let code_action_unresolved = unresolved_file_links.into_iter().filter(|(_, reference)| {
        reference.data().range.start.line <= params.range.start.line
            && reference.data().range.end.line >= params.range.end.line
            && reference.data().range.start.character <= params.range.start.character
            && reference.data().range.end.character >= params.range.end.character
    });

    Some(
        code_action_unresolved
            .flat_map(|(_path, reference)| {
                match reference {
                    Reference::WikiFileLink(_data) => {
                        let filename = &reference.data().reference_text;

                        let new_path_buf = new_note_path(vault.root_dir(), settings, filename)?;

                        let new_path = Url::from_file_path(&new_path_buf).ok()?;
                        let creates_note = !new_path_buf.exists();

                        let title = format!(
                            "Create File: {:?}",
                            diff_paths(new_path_buf, vault.root_dir())?
                        );
                        let edit = WorkspaceEdit {
                            document_changes: Some(DocumentChanges::Operations(vec![
                                DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
                                    uri: new_path.clone(),
                                    options: None,
                                    annotation_id: None,
                                })),
                            ])),
                            ..Default::default()
                        };

                        Some(note_creating_action(
                            settings,
                            title,
                            &new_path,
                            edit,
                            creates_note,
                        ))
                    }
                    Reference::WikiHeadingLink(data, link_path, heading) => {
                        // Append to the note the link's file part resolves to
                        // (wherever it lives); create a note only if none does.
                        let new_path_buf = match resolved_note(vault, path, link_path, data) {
                            Some(existing) => existing,
                            None => new_note_path(vault.root_dir(), settings, link_path)?,
                        };

                        let new_path = Url::from_file_path(&new_path_buf).ok()?;

                        let file = vault.ropes.get(&new_path_buf);
                        // Only a missing note is created (and opened); an existing one just
                        // gets the heading appended.
                        let creates_note = file.is_none() && !new_path_buf.exists();

                        // Insert at the very end of the file (an empty range).
                        let end = end_of_document_position(file);

                        let new_text = match file {
                            Some(..) => format!("\n\n# {}", heading),
                            None => format!("# {}", heading),
                        }; // move this calculation to the vault somehow

                        let title = format!(
                            "Append Heading \"{}\" to file {}.md, creating it if it doesn't exist",
                            heading,
                            strip_md_extension(link_path)
                        );
                        let edit = WorkspaceEdit {
                            document_changes: Some(DocumentChanges::Operations(vec![
                                DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
                                    uri: new_path.clone(),
                                    annotation_id: None,
                                    options: Some(CreateFileOptions {
                                        ignore_if_exists: Some(true),
                                        overwrite: Some(false),
                                    }),
                                })),
                                DocumentChangeOperation::Edit(TextDocumentEdit {
                                    text_document: OptionalVersionedTextDocumentIdentifier {
                                        uri: new_path.clone(),
                                        version: None,
                                    },
                                    edits: vec![OneOf::Left(TextEdit {
                                        new_text,
                                        range: Range { start: end, end },
                                    })],
                                }),
                            ])),
                            ..Default::default()
                        };

                        Some(note_creating_action(
                            settings,
                            title,
                            &new_path,
                            edit,
                            creates_note,
                        ))
                    }
                    _ => None,
                }
            })
            .chain(toc_action)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ropey::Rope;
    use tower_lsp::lsp_types::{ClientCapabilities, Position};

    use super::{end_of_document_position, new_note_path};
    use crate::config::Settings;

    #[test]
    fn append_position_for_a_new_file_is_the_origin() {
        assert_eq!(end_of_document_position(None), Position::default());
    }

    #[test]
    fn append_position_uses_the_final_character_of_the_last_line() {
        let file = Rope::from_str("first\nsecond");

        assert_eq!(
            end_of_document_position(Some(&file)),
            Position {
                line: 1,
                character: 6,
            }
        );
    }

    #[test]
    fn append_position_handles_a_trailing_newline() {
        let file = Rope::from_str("first\nsecond\n");

        assert_eq!(
            end_of_document_position(Some(&file)),
            Position {
                line: 2,
                character: 0,
            }
        );
    }

    fn settings() -> Settings {
        let mut settings = Settings::new(Path::new("."), &ClientCapabilities::default()).unwrap();
        settings.new_file_folder_path = String::new();
        settings.daily_notes_folder = String::new();
        settings
    }

    fn created(link: &str) -> Option<PathBuf> {
        new_note_path(Path::new("/vault"), &settings(), link)
    }

    #[test]
    fn create_file_keeps_dots_in_note_names() {
        assert_eq!(created("v1.2 notes"), Some("/vault/v1.2 notes.md".into()));
        assert_eq!(created("2026.12.15"), Some("/vault/2026.12.15.md".into()));
        assert_eq!(created("a.b.z"), Some("/vault/a.b.z.md".into()));
    }

    #[test]
    fn create_file_does_not_double_md_extension() {
        assert_eq!(created("file.md"), Some("/vault/file.md".into()));
        assert_eq!(
            created("v1.2 notes.md"),
            Some("/vault/v1.2 notes.md".into())
        );
    }

    #[test]
    fn create_file_in_subfolder_keeps_dots() {
        assert_eq!(
            created("projects/v1.2 notes"),
            Some("/vault/projects/v1.2 notes.md".into())
        );
        assert_eq!(created("a.b/c.d"), Some("/vault/a.b/c.d.md".into()));
    }

    #[test]
    fn create_file_skips_attachment_links() {
        assert_eq!(created("image.png"), None);
        assert_eq!(created("docs/report.PDF"), None);
    }

    #[test]
    fn create_file_respects_new_file_folder() {
        let mut settings = settings();
        settings.new_file_folder_path = "inbox".into();
        assert_eq!(
            new_note_path(Path::new("/vault"), &settings, "v1.2 notes"),
            Some("/vault/inbox/v1.2 notes.md".into())
        );
    }
}
