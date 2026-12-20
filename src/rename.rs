use std::iter;
use std::path::Path;

use tower_lsp::lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier,
    RenameFile, RenameParams, ResourceOp, TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

use crate::vault::{
    note_path_with_md_extension, strip_md_extension, Reference, Referenceable, Vault,
};

pub fn rename(vault: &Vault, params: &RenameParams, path: &Path) -> Option<WorkspaceEdit> {
    let position = params.text_document_position.position;
    let referenceable = select_rename_target(vault, path, position)?;

    // Wikilinks name the note by its vault path when the new name moves it into another folder.
    let mut wiki_ref_name: Option<String> = None;

    let (referenceable_document_change, new_ref_name): (Option<DocumentChangeOperation>, String) =
        match referenceable {
            Referenceable::Heading(path, heading) => {
                let new_text = format!("{} {}", "#".repeat(heading.level.0), params.new_name); // move this obsidian syntax specific stuff to the vault

                let change_op = DocumentChangeOperation::Edit(TextDocumentEdit {
                    text_document: tower_lsp::lsp_types::OptionalVersionedTextDocumentIdentifier {
                        uri: Url::from_file_path(path).ok()?,
                        version: None,
                    },
                    edits: vec![OneOf::Left(TextEdit {
                        range: *heading.range,
                        new_text,
                    })],
                });

                // {path name}#{new name}
                let name = format!(
                    "{}#{}",
                    path.file_stem()?.to_string_lossy().clone(),
                    params.new_name
                );

                (Some(change_op), name.to_string())
            }
            Referenceable::File(path, _file) => {
                // Keep dots in the new name ("v1.2 notes" -> "v1.2 notes.md", not "v1.md") and
                // accept a new name typed with its ".md" extension.
                let new_name = strip_md_extension(&params.new_name);
                let new_path = note_path_with_md_extension(&path.with_file_name(new_name));

                let change_op = DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
                    old_uri: Url::from_file_path(path).ok()?,
                    new_uri: Url::from_file_path(new_path.clone()).ok()?,
                    options: None,
                    annotation_id: None,
                }));

                // `subdir/note` moves the note into a subfolder; a bare `[[subdir/note]]` would
                // not resolve, so links use the moved note's path from the vault root.
                if new_name.contains('/') {
                    wiki_ref_name = new_path
                        .strip_prefix(vault.root_dir())
                        .ok()
                        .and_then(|rel| rel.to_str())
                        .map(|rel| strip_md_extension(rel).replace('\\', "/"));
                }

                (Some(change_op), new_name.to_string())
            }
            Referenceable::Tag(_path, _tag) => {
                let new_ref_name = params.new_name.clone();

                let _new_tag = format!("#{}", new_ref_name);

                (None, new_ref_name)
            }
            _ => return None,
        };

    let wiki_ref_name = wiki_ref_name.as_deref().unwrap_or(&new_ref_name);

    let references = vault.select_references_for_referenceable(&referenceable)?;

    let references_changes = references
        .into_iter()
        .filter_map(|(path, reference)| {
            // update references
            let display_suffix = |display: &Option<String>| {
                display
                    .as_ref()
                    .map(|text| format!("|{text}"))
                    .unwrap_or_default()
            };

            let new_text = match reference {
                // todo: move the obsidian link formatting to the vault module; it should be centralized there
                Reference::WikiFileLink(data)
                    if matches!(referenceable, Referenceable::File(..)) =>
                {
                    format!(
                        "[[{}{}]]",
                        wiki_ref_name,
                        display_suffix(&data.display_text)
                    )
                }
                Reference::WikiHeadingLink(data, _file, infile)
                    if matches!(referenceable, Referenceable::File(..)) =>
                {
                    format!(
                        "[[{}#{}{}]]",
                        wiki_ref_name,
                        infile,
                        display_suffix(&data.display_text)
                    )
                }
                // Block links keep their `^`.
                Reference::WikiIndexedBlockLink(data, _file, infile)
                    if matches!(referenceable, Referenceable::File(..)) =>
                {
                    format!(
                        "[[{}#^{}{}]]",
                        wiki_ref_name,
                        infile,
                        display_suffix(&data.display_text)
                    )
                }
                Reference::WikiHeadingLink(data, _file, _heading)
                    if matches!(referenceable, Referenceable::Heading(..)) =>
                {
                    format!("[[{}{}]]", new_ref_name, display_suffix(&data.display_text))
                }
                Reference::Tag(data) => {
                    let new_tag = data.reference_text.replacen(
                        &*referenceable.get_refname(vault.root_dir())?,
                        &new_ref_name,
                        1,
                    );
                    // Frontmatter tags (`tags: [draft]`) are written without `#`.
                    let has_hash = range_text(vault, path, &data.range)
                        .is_none_or(|text| text.starts_with('#'));
                    if has_hash {
                        format!("#{}", new_tag)
                    } else {
                        new_tag
                    }
                }
                Reference::MDFileLink(data)
                | Reference::MDHeadingLink(data, ..)
                | Reference::MDIndexedBlockLink(data, ..)
                    if matches!(referenceable, Referenceable::File(..)) =>
                {
                    let original = range_text(vault, path, &data.range)?;
                    rewrite_markdown_link(&original, |file, infile| {
                        (
                            replace_file_name(file, &new_ref_name),
                            infile.map(str::to_string),
                        )
                    })?
                }
                Reference::MDHeadingLink(data, ..)
                    if matches!(referenceable, Referenceable::Heading(..)) =>
                {
                    let original = range_text(vault, path, &data.range)?;
                    rewrite_markdown_link(&original, |file, _infile| {
                        (file.to_string(), Some(params.new_name.clone()))
                    })?
                }
                _ => return None,
            };

            Some(TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: Url::from_file_path(path).ok()?,
                    version: None,
                },
                edits: vec![OneOf::Left(TextEdit {
                    range: *reference.data().range,
                    new_text,
                })],
            })
        })
        .map(DocumentChangeOperation::Edit);

    Some(WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(
            references_changes
                .chain(iter::once(referenceable_document_change).flatten())
                .collect(), // order matters here
        )),
        ..Default::default()
    })
}

/// What a rename at `position` in `path` renames: the heading or tag under the cursor; else the
/// target of the link under the cursor (`[[file]]` renames that file, the heading part of
/// `[[file#heading]]` that heading); else the file itself.
fn select_rename_target<'a>(
    vault: &'a Vault,
    path: &'a Path,
    position: tower_lsp::lsp_types::Position,
) -> Option<Referenceable<'a>> {
    let referenceable = vault.select_referenceable_at_position(path, position)?;
    if !matches!(referenceable, Referenceable::File(..)) {
        return Some(referenceable);
    }
    let link_target = vault
        .select_reference_at_position(path, position)
        .filter(|reference| !matches!(reference, Reference::Tag(..)))
        .and_then(|reference| {
            vault
                .select_referenceables_for_reference(reference, path)
                .into_iter()
                .find(|target| match (reference, target) {
                    (
                        Reference::WikiFileLink(..) | Reference::MDFileLink(..),
                        Referenceable::File(..),
                    ) => true,
                    (
                        Reference::WikiHeadingLink(..) | Reference::MDHeadingLink(..),
                        Referenceable::Heading(..),
                    ) => true,
                    _ => false,
                })
        });
    Some(link_target.unwrap_or(referenceable))
}

/// The document text covered by `range`.
fn range_text(vault: &Vault, path: &Path, range: &tower_lsp::lsp_types::Range) -> Option<String> {
    let rope = vault.ropes.get(path)?;
    let offset = |pos: tower_lsp::lsp_types::Position| -> Option<usize> {
        let line_start = rope.try_line_to_char(pos.line as usize).ok()?;
        Some((line_start + pos.character as usize).min(rope.len_chars()))
    };
    let (start, end) = (offset(range.start)?, offset(range.end)?);
    Some(rope.get_slice(start..end)?.to_string())
}

/// Rewrites the destination of a markdown link `[display](dest)`, keeping its
/// display text, angle brackets, `.md` extension and URL encoding. `f` gets the
/// file part (without `.md`) and the in-file part after `#` (if any) and
/// returns their replacements.
fn rewrite_markdown_link(
    original: &str,
    f: impl FnOnce(&str, Option<&str>) -> (String, Option<String>),
) -> Option<String> {
    let close = original.rfind("](")?;
    let (head, dest) = (&original[..close], &original[close + 2..]);
    let dest = dest.strip_suffix(')')?;
    let (dest, angle) = match dest.strip_prefix('<').and_then(|d| d.strip_suffix('>')) {
        Some(inner) => (inner, true),
        None => (dest, false),
    };
    let encoded = dest.contains("%20");
    let dest = dest.replace("%20", " ");
    let (file, infile) = match dest.split_once('#') {
        Some((file, infile)) => (file, Some(infile)),
        None => (dest.as_str(), None),
    };
    let ext = if file.len() >= 3 && file[file.len() - 3..].eq_ignore_ascii_case(".md") {
        &file[file.len() - 3..]
    } else {
        ""
    };
    let (new_file, new_infile) = f(&file[..file.len() - ext.len()], infile);
    let mut new_dest = format!("{new_file}{ext}");
    if let Some(infile) = new_infile {
        new_dest = format!("{new_dest}#{infile}");
    }
    let new_dest = if encoded {
        new_dest.replace(' ', "%20")
    } else if angle || new_dest.contains(' ') {
        format!("<{new_dest}>")
    } else {
        new_dest
    };
    Some(format!("{head}]({new_dest})"))
}

/// Replaces the note name in a link's file part, keeping any folder prefix.
fn replace_file_name(file: &str, new_name: &str) -> String {
    match file.rfind('/') {
        Some(slash) => format!("{}/{}", &file[..slash], new_name),
        None => new_name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use tower_lsp::lsp_types::{
        ClientCapabilities, DocumentChangeOperation, DocumentChanges, OneOf, Position,
        RenameParams, ResourceOp, TextDocumentIdentifier, TextDocumentPositionParams, Url,
    };

    use super::rename;
    use crate::config::Settings;
    use crate::vault::Vault;

    struct TempVault(PathBuf);

    impl TempVault {
        fn new(name: &str, files: &[(&str, &str)]) -> TempVault {
            let dir = std::env::temp_dir().join(format!(
                "markdown-oxide-rename-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            for (path, text) in files {
                let path = dir.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            TempVault(dir)
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Renames the file containing `file` (cursor at 0:0) and returns the new file path
    /// plus every edited link text.
    fn rename_file(root: &Path, file: &str, new_name: &str) -> (PathBuf, Vec<String>) {
        let settings = Settings::new(root, &ClientCapabilities::default()).unwrap();
        let vault = Vault::construct_vault(&settings, root).unwrap();
        let path = root.join(file);
        let params = RenameParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier {
                    uri: Url::from_file_path(&path).unwrap(),
                },
                position: Position::new(0, 0),
            },
            new_name: new_name.to_string(),
            work_done_progress_params: Default::default(),
        };

        let edit = rename(&vault, &params, &path).expect("rename should produce an edit");
        let Some(DocumentChanges::Operations(ops)) = edit.document_changes else {
            panic!("expected document change operations");
        };

        let mut new_path = None;
        let mut link_texts = vec![];
        for op in ops {
            match op {
                DocumentChangeOperation::Op(ResourceOp::Rename(rename)) => {
                    new_path = Some(rename.new_uri.to_file_path().unwrap());
                }
                DocumentChangeOperation::Edit(edit) => {
                    for e in edit.edits {
                        if let OneOf::Left(e) = e {
                            link_texts.push(e.new_text);
                        }
                    }
                }
                _ => {}
            }
        }
        link_texts.sort();
        (new_path.expect("file rename op"), link_texts)
    }

    #[test]
    fn rename_to_dotted_name_keeps_full_name() {
        let vault = TempVault::new(
            "to-dotted",
            &[
                ("notes.md", "body\n# Notes\n"),
                ("other.md", "see [[notes]] and [[notes#Notes|here]]\n"),
            ],
        );
        let (new_path, links) = rename_file(&vault.0, "notes.md", "v1.2 notes");
        assert_eq!(new_path, vault.0.join("v1.2 notes.md"));
        assert_eq!(links, vec!["[[v1.2 notes#Notes|here]]", "[[v1.2 notes]]"]);
    }

    #[test]
    fn rename_dotted_file_updates_references() {
        let vault = TempVault::new(
            "from-dotted",
            &[
                ("sub/2026.12.15.md", "daily\n"),
                ("other.md", "see [[2026.12.15]]\n"),
            ],
        );
        let (new_path, links) = rename_file(&vault.0, "sub/2026.12.15.md", "2026.12.16");
        assert_eq!(new_path, vault.0.join("sub/2026.12.16.md"));
        assert_eq!(links, vec!["[[2026.12.16]]"]);
    }

    #[test]
    fn rename_with_md_suffix_does_not_double_extension() {
        let vault = TempVault::new(
            "md-suffix",
            &[("a.b.z.md", "x\n"), ("other.md", "see [[a.b.z]]\n")],
        );
        let (new_path, links) = rename_file(&vault.0, "a.b.z.md", "a.b.y.md");
        assert_eq!(new_path, vault.0.join("a.b.y.md"));
        assert_eq!(links, vec!["[[a.b.y]]"]);
    }
}
