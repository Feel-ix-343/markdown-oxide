//! textDocument/codeAction. Owner: features worker.
//!
//! Ported from `main`'s codeactions.rs: for every unresolved wikilink whose range contains the
//! requested range, offer "Create File: ..." (file links) or "Append Heading ..." (heading
//! links). Notes whose name parses as a daily note go to `daily_notes_folder`, others to
//! `new_file_folder_path`.
use std::path::{Path, PathBuf};

use once_cell::sync::Lazy;
use regex::Regex;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionOrCommand, CreateFile, CreateFileOptions, DocumentChangeOperation,
    DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, Position, Range, ResourceOp,
    TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

use super::Ctx;
use crate::config::Settings;
use crate::model::RefKind;

/// True when `name` ends in `.md` (case-insensitive).
fn has_md_extension(name: &str) -> bool {
    name.len() >= 3
        && name.is_char_boundary(name.len() - 3)
        && name[name.len() - 3..].eq_ignore_ascii_case(".md")
}

/// Strip a trailing `.md` from a note name, leaving other dots alone (#540).
pub(crate) fn strip_md_extension(name: &str) -> &str {
    if has_md_extension(name) {
        &name[..name.len() - 3]
    } else {
        name
    }
}

/// Path of the markdown file for a note path that may lack the extension. Unlike
/// `with_extension("md")`, a dot inside the name is never treated as an extension (#540):
/// `v1.2 notes` -> `v1.2 notes.md`, `file.md` stays `file.md`.
pub(crate) fn note_path_with_md_extension(path: &Path) -> PathBuf {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return path.to_path_buf();
    };
    if has_md_extension(file_name) {
        return path.to_path_buf();
    }
    path.with_file_name(format!("{file_name}.md"))
}

/// Links ending in a known non-markdown extension (attachments), same list as `main`.
pub(crate) fn has_non_markdown_extension(path: &str) -> bool {
    static NON_MD_EXT_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)\.(png|jpe?g|gif|svg|bmp|webp|ico|tiff?|pdf|mp[34]|webm|mov|avi|mkv|flac|wav|ogg|mp3|aac|zip|tar|gz|bz2|xz|rar|7z|exe|dll|so|wasm|csv|xlsx?|docx?|pptx?|html?|css|js|ts|jsx|tsx|py|rb|rs|go|java|c|cpp|h|hpp|cs|php|sh|bash|zsh|bat|ps1|json|xml|ya?ml|toml|ini|cfg|conf|log|sql|db|sqlite)$")
            .expect("static regex")
    });
    NON_MD_EXT_RE.is_match(path)
}

/// `main`'s `daily::filename_is_formatted`.
fn filename_is_formatted(settings: &Settings, filename: &str) -> bool {
    chrono::NaiveDate::parse_from_str(filename, &settings.dailynote).is_ok()
}

/// Path of the note a code action creates for an unresolved link. None for attachment links
/// (fix #540: `main` offered to create `image.md` for `[[image.png]]`).
fn new_note_path(root: &Path, settings: &Settings, link_path: &str) -> Option<PathBuf> {
    if has_non_markdown_extension(link_path) {
        return None;
    }
    let mut path = root.to_path_buf();
    if filename_is_formatted(settings, link_path) {
        path.push(&settings.daily_notes_folder);
    } else {
        path.push(&settings.new_file_folder_path);
    }
    path.push(link_path);
    Some(note_path_with_md_extension(&path))
}

pub fn code_actions(ctx: &Ctx, path: &Path, range: Range) -> Option<Vec<CodeActionOrCommand>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let doc = vault.doc(file)?;
    let root = vault.root();

    let actions = crate::query::unresolved_in_file(vault, file)
        .into_iter()
        .filter_map(|i| doc.references.get(i))
        // `main`'s component-wise containment check, kept for parity.
        .filter(|r| {
            r.range.start.line <= range.start.line
                && r.range.end.line >= range.end.line
                && r.range.start.character <= range.start.character
                && r.range.end.character >= range.end.character
        })
        .filter_map(|reference| match reference.kind {
            RefKind::WikiFile => {
                let new_path_buf = new_note_path(root, ctx.settings, &reference.text)?;
                let new_path = Url::from_file_path(&new_path_buf).ok()?;
                Some(CodeActionOrCommand::CodeAction(CodeAction {
                    title: format!(
                        "Create File: {:?}",
                        pathdiff::diff_paths(&new_path_buf, root)?
                    ),
                    edit: Some(WorkspaceEdit {
                        document_changes: Some(DocumentChanges::Operations(vec![
                            DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
                                uri: new_path,
                                options: None,
                                annotation_id: None,
                            })),
                        ])),
                        ..Default::default()
                    }),
                    ..Default::default()
                }))
            }
            RefKind::WikiHeading => {
                let link_path = &reference.file;
                let heading = reference.infile.as_deref()?;
                let new_path_buf = new_note_path(root, ctx.settings, link_path)?;
                let new_path = Url::from_file_path(&new_path_buf).ok()?;

                let existing = vault.file_id(&new_path_buf).and_then(|id| vault.doc(id));
                let length = existing.map(|d| d.len_lines()).unwrap_or(0);
                let new_text = match existing {
                    Some(_) => format!("\n\n# {}", heading),
                    None => format!("# {}", heading),
                };

                Some(CodeActionOrCommand::CodeAction(CodeAction {
                    title: format!(
                        "Append Heading \"{}\" to file {}.md, creating it if it doesn't exist",
                        heading,
                        strip_md_extension(link_path)
                    ),
                    edit: Some(WorkspaceEdit {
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
                                    uri: new_path,
                                    version: None,
                                },
                                edits: vec![OneOf::Left(TextEdit {
                                    new_text,
                                    // `main`'s (inverted) range, kept for parity.
                                    range: Range {
                                        start: Position {
                                            line: (length + 1) as u32,
                                            character: 0,
                                        },
                                        end: Position {
                                            line: length as u32,
                                            character: 0,
                                        },
                                    },
                                })],
                            }),
                        ])),
                        ..Default::default()
                    }),
                    ..Default::default()
                }))
            }
            _ => None,
        })
        .collect();

    Some(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::{settings, TestVault};

    fn created(link: &str) -> Option<PathBuf> {
        new_note_path(Path::new("/vault"), &settings(), link)
    }

    #[test]
    fn create_file_keeps_dots_in_note_names() {
        assert_eq!(created("v1.2 notes"), Some("/vault/v1.2 notes.md".into()));
        assert_eq!(created("2026.12.15"), Some("/vault/2026.12.15.md".into()));
        assert_eq!(created("a.b.z"), Some("/vault/a.b.z.md".into()));
        assert_eq!(created("file.md"), Some("/vault/file.md".into()));
        assert_eq!(created("a.b/c.d"), Some("/vault/a.b/c.d.md".into()));
    }

    #[test]
    fn create_file_skips_attachment_links() {
        assert_eq!(created("image.png"), None);
        assert_eq!(created("docs/report.PDF"), None);
    }

    #[test]
    fn create_file_routes_daily_notes() {
        let mut s = settings();
        s.daily_notes_folder = "daily".into();
        s.new_file_folder_path = "inbox".into();
        assert_eq!(
            new_note_path(Path::new("/vault"), &s, "2026-12-20"),
            Some("/vault/daily/2026-12-20.md".into())
        );
        assert_eq!(
            new_note_path(Path::new("/vault"), &s, "idea"),
            Some("/vault/inbox/idea.md".into())
        );
    }

    #[test]
    fn strip_and_append_md() {
        assert_eq!(strip_md_extension("v1.2 notes.md"), "v1.2 notes");
        assert_eq!(strip_md_extension("a.b.c"), "a.b.c");
        assert_eq!(
            note_path_with_md_extension(Path::new("/v/File.MD")),
            PathBuf::from("/v/File.MD")
        );
    }

    #[test]
    fn actions_for_unresolved_links() {
        let tv = TestVault::new(&[
            ("a.md", "[[v1.2 notes]] [[b#New Heading]]\n"),
            ("b.md", "# Old\n"),
        ]);
        let ctx = tv.ctx();
        let at = |c| Range::new(Position::new(0, c), Position::new(0, c));
        let titles = |acts: Vec<CodeActionOrCommand>| {
            acts.into_iter()
                .map(|a| match a {
                    CodeActionOrCommand::CodeAction(a) => a.title,
                    CodeActionOrCommand::Command(c) => c.title,
                })
                .collect::<Vec<_>>()
        };
        let p = tv.path("a.md");
        assert_eq!(
            titles(code_actions(&ctx, &p, at(3)).unwrap()),
            vec!["Create File: \"v1.2 notes.md\"".to_string()]
        );
        let acts = code_actions(&ctx, &p, at(20)).unwrap();
        assert_eq!(
            titles(acts.clone()),
            vec![
                "Append Heading \"New Heading\" to file b.md, creating it if it doesn't exist"
                    .to_string()
            ]
        );
        let CodeActionOrCommand::CodeAction(a) = &acts[0] else {
            panic!()
        };
        let Some(DocumentChanges::Operations(ops)) = &a.edit.as_ref().unwrap().document_changes
        else {
            panic!()
        };
        let DocumentChangeOperation::Edit(e) = &ops[1] else {
            panic!()
        };
        let OneOf::Left(te) = &e.edits[0] else {
            panic!()
        };
        assert_eq!(te.new_text, "\n\n# New Heading");
        assert_eq!(te.range.end.line, 2);
    }
}
