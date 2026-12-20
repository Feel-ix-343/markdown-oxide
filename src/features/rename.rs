//! textDocument/rename. Owner: features worker.
//!
//! Renames the heading, file or tag under the cursor, else the target of the link under the
//! cursor, else the file itself (`main`'s rename.rs). Edits for the
//! references come first, then the target's own change (heading edit / file rename): order
//! matters to clients applying the operations in sequence.
use super::code_actions::{note_path_with_md_extension, strip_md_extension};
use super::Ctx;
use crate::index::{FileId, Vault};
use crate::model::{ParsedDoc, RefKind};
use crate::query::{self, Target};
use std::path::Path;
use tower_lsp::lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier,
    Position, Range, RenameFile, ResourceOp, TextDocumentEdit, TextEdit, Url, WorkspaceEdit,
};

/// Source text of a reference range (char columns, may span lines).
fn range_text(doc: &ParsedDoc, range: &Range) -> Option<String> {
    let start = doc.lines.offset(&doc.text, range.start)?;
    let end = doc.lines.offset(&doc.text, range.end)?;
    doc.text.get(start..end).map(str::to_string)
}

pub fn rename(ctx: &Ctx, path: &Path, pos: Position, new_name: &str) -> Option<WorkspaceEdit> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let target = rename_target(vault, file, pos);
    // Wikilinks name the note by its vault path when the new name moves it into another folder.
    let mut wiki_ref_name: Option<String> = None;

    let (target_change, new_ref_name): (Option<DocumentChangeOperation>, String) = match &target {
        Target::Heading(f, i) => {
            let heading = vault.doc(*f)?.headings.get(*i)?;
            let target_path = vault.path(*f)?;
            let new_text = format!("{} {}", "#".repeat(heading.level as usize), new_name);
            let change = DocumentChangeOperation::Edit(TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: Url::from_file_path(target_path).ok()?,
                    version: None,
                },
                edits: vec![OneOf::Left(TextEdit {
                    range: heading.range,
                    new_text,
                })],
            });
            let stem = target_path.file_stem()?.to_string_lossy();
            (Some(change), format!("{}#{}", stem, new_name))
        }
        Target::File(f) => {
            let target_path = vault.path(*f)?;
            // #540: keep dots in the new name ("v1.2 notes" -> "v1.2 notes.md", not "v1.md")
            // and accept a name typed with its ".md".
            let name = strip_md_extension(new_name);
            let new_path = note_path_with_md_extension(&target_path.with_file_name(name));
            let change = DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
                old_uri: Url::from_file_path(target_path).ok()?,
                new_uri: Url::from_file_path(&new_path).ok()?,
                options: None,
                annotation_id: None,
            }));
            // #303: `subdir/note` moves the note into a subfolder; a bare `[[subdir/note]]`
            // would not resolve, so wikilinks use the moved note's path from the vault root.
            if name.contains('/') {
                wiki_ref_name = query::rel_path(vault, &new_path);
            }
            (Some(change), name.to_string())
        }
        Target::Tag(..) => (None, new_name.to_string()),
        _ => return None,
    };

    let wiki_ref_name = wiki_ref_name.as_deref().unwrap_or(&new_ref_name);
    let is_file = matches!(target, Target::File(..));
    let is_heading = matches!(target, Target::Heading(..));
    let target_refname = query::refname(vault, &target).map(|r| r.full);

    let reference_changes = query::references_to(vault, &target)
        .into_iter()
        .filter_map(|loc| {
            let reference = vault.reference(loc)?;
            let raw = vault
                .doc(loc.file)
                .and_then(|d| range_text(d, &reference.range))
                .unwrap_or_default();
            let wiki_display = || {
                reference
                    .display
                    .as_ref()
                    .map(|d| format!("|{d}"))
                    .unwrap_or_default()
            };
            // The `#...` part of a heading / block link (block links keep their `^`).
            let infile = || match reference.kind {
                RefKind::WikiBlock | RefKind::MdBlock => {
                    format!("^{}", reference.infile.as_deref().unwrap_or_default())
                }
                _ => reference.infile.clone().unwrap_or_default(),
            };
            let new_text = match reference.kind {
                RefKind::WikiFile if is_file => format!("[[{}{}]]", wiki_ref_name, wiki_display()),
                RefKind::WikiHeading | RefKind::WikiBlock if is_file => {
                    format!("[[{}#{}{}]]", wiki_ref_name, infile(), wiki_display())
                }
                RefKind::WikiHeading if is_heading => {
                    format!("[[{}{}]]", new_ref_name, wiki_display())
                }
                RefKind::Tag => {
                    let renamed =
                        reference
                            .text
                            .replacen(target_refname.as_deref()?, &new_ref_name, 1);
                    // Fix: frontmatter tags are written without `#` (`tags: [a/b]`) and their
                    // range excludes it; `main` inserted `#` into the YAML.
                    if raw.starts_with('#') {
                        format!("#{renamed}")
                    } else {
                        renamed
                    }
                }
                // #331: the destination keeps its folder prefix, `.md`, URL encoding and
                // angle brackets; only the note name changes.
                RefKind::MdFile | RefKind::MdHeading | RefKind::MdBlock if is_file => {
                    rewrite_markdown_link(&raw, |file, infile| {
                        (
                            replace_file_name(file, &new_ref_name),
                            infile.map(str::to_string),
                        )
                    })?
                }
                // Fix: `main`'s md-heading arm was unreachable (it matched WikiHeadingLink
                // twice), so md links to a renamed heading were left stale.
                RefKind::MdHeading if is_heading => rewrite_markdown_link(&raw, |file, _| {
                    (file.to_string(), Some(new_name.to_string()))
                })?,
                _ => return None,
            };
            Some(DocumentChangeOperation::Edit(TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: Url::from_file_path(vault.path(loc.file)?).ok()?,
                    version: None,
                },
                edits: vec![OneOf::Left(TextEdit {
                    range: reference.range,
                    new_text,
                })],
            }))
        });

    Some(WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(
            reference_changes.chain(target_change).collect(),
        )),
        ..Default::default()
    })
}

/// What a rename at `pos` renames: the heading, block id, tag, ... defined under the cursor;
/// else the target of the link under the cursor (`[[file]]` renames that file (#124), the
/// heading part of `[[file#heading]]` that heading (#162)); else the file itself.
fn rename_target(vault: &Vault, file: FileId, pos: Position) -> Target {
    let target = query::target_at(vault, file, pos);
    if !matches!(target, Target::File(..)) {
        return target;
    }
    query::reference_at(vault, file, pos)
        .filter(|(_, r)| r.kind != RefKind::Tag)
        .and_then(|(_, r)| {
            query::resolve_resolved(vault, file, r)
                .into_iter()
                .find(|t| match (r.kind, t) {
                    (RefKind::WikiFile | RefKind::MdFile, Target::File(..)) => true,
                    (RefKind::WikiHeading | RefKind::MdHeading, Target::Heading(..)) => true,
                    _ => false,
                })
        })
        .unwrap_or(target)
}

/// Rewrites the destination of a markdown link `[display](dest)`, keeping its display text,
/// angle brackets, `.md` extension and `%20` encoding (`main`'s `rewrite_markdown_link`). `f`
/// gets the file part (without `.md`) and the in-file part after `#` (if any) and returns their
/// replacements.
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
    let ext_len = if file.len() >= 3
        && file.is_char_boundary(file.len() - 3)
        && file[file.len() - 3..].eq_ignore_ascii_case(".md")
    {
        3
    } else {
        0
    };
    let (stem, ext) = file.split_at(file.len() - ext_len);
    let (new_file, new_infile) = f(stem, infile);
    let mut new_dest = format!("{new_file}{ext}");
    if let Some(infile) = new_infile {
        new_dest = format!("{new_dest}#{infile}");
    }
    // Difference from `main`: a plain destination that gains a space is not wrapped in `<>`
    // (kept as this rewrite wrote it before; the parser reads `[t](a b)` as a link).
    let new_dest = if encoded {
        new_dest.replace(' ', "%20")
    } else if angle {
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
    use super::*;
    use crate::features::ui::test_util::TestVault;
    use std::path::PathBuf;

    /// (texts of edits in order, rename target path if any, heading edit text if any)
    fn run(tv: &TestVault, file: &str, pos: Position, new: &str) -> (Vec<String>, Option<PathBuf>) {
        let edit = rename(&tv.ctx(), &tv.path(file), pos, new).expect("edit");
        let Some(DocumentChanges::Operations(ops)) = edit.document_changes else {
            panic!()
        };
        let mut texts = vec![];
        let mut renamed = None;
        for op in ops {
            match op {
                DocumentChangeOperation::Op(ResourceOp::Rename(r)) => {
                    assert!(renamed.is_none());
                    renamed = Some(r.new_uri.to_file_path().unwrap());
                }
                DocumentChangeOperation::Edit(e) => {
                    assert!(renamed.is_none(), "target change must come last");
                    for e in e.edits {
                        if let OneOf::Left(e) = e {
                            texts.push(e.new_text);
                        }
                    }
                }
                _ => {}
            }
        }
        (texts, renamed)
    }

    #[test]
    fn rename_file_to_dotted_name() {
        let tv = TestVault::new(&[
            ("notes.md", "body\n# Notes\n"),
            (
                "other.md",
                "see [[notes]] and [[notes#Notes|here]] [disp](notes) [](notes#Notes)\n",
            ),
        ]);
        let (mut texts, renamed) = run(&tv, "notes.md", Position::new(0, 0), "v1.2 notes.md");
        assert_eq!(renamed, Some(tv.path("v1.2 notes.md")));
        texts.sort();
        assert_eq!(
            texts,
            vec![
                "[[v1.2 notes#Notes|here]]",
                "[[v1.2 notes]]",
                "[](v1.2 notes#Notes)",
                "[disp](v1.2 notes)"
            ]
        );
    }

    #[test]
    fn rename_file_keeps_block_link_caret() {
        let tv = TestVault::new(&[
            ("a.md", "para ^glue1\n"),
            ("b.md", "[[a#^glue1]] [t](a#^glue1)\n"),
        ]);
        let (mut texts, _) = run(&tv, "a.md", Position::new(0, 0), "c");
        texts.sort();
        assert_eq!(texts, vec!["[[c#^glue1]]", "[t](c#^glue1)"]);
    }

    #[test]
    fn rename_heading_updates_wiki_and_md_links_then_heading() {
        let tv = TestVault::new(&[
            ("a.md", "## Old Name\n"),
            ("b.md", "[[a#Old Name|x]] [t](a#Old%20Name)\n"),
        ]);
        let (texts, renamed) = run(&tv, "a.md", Position::new(0, 4), "New");
        assert!(renamed.is_none());
        assert_eq!(texts.last().unwrap(), "## New");
        let mut refs = texts[..texts.len() - 1].to_vec();
        refs.sort();
        assert_eq!(refs, vec!["[[a#New|x]]", "[t](a#New)"]);
    }

    #[test]
    fn rename_tag_keeps_children() {
        let tv = TestVault::new(&[("a.md", "#proj and #proj/sub\n")]);
        let (mut texts, _) = run(&tv, "a.md", Position::new(0, 2), "work");
        texts.sort();
        assert_eq!(texts, vec!["#work", "#work/sub"]);
    }

    #[test]
    fn rename_frontmatter_tag_keeps_yaml_form() {
        let tv = TestVault::new(&[(
            "a.md",
            "---\ntags: [proj, other]\n---\nbody #proj #proj/sub\n",
        )]);
        let (mut texts, _) = run(&tv, "a.md", Position::new(3, 6), "work");
        texts.sort();
        assert_eq!(texts, vec!["#work", "#work/sub", "work"]);
    }

    #[test]
    fn rename_keeps_angle_bracket_destinations() {
        let tv = TestVault::new(&[
            ("a.md", "## Old Name\n"),
            ("b.md", "[t](<a#Old Name>) [f](<a>)\n"),
        ]);
        let (texts, _) = run(&tv, "a.md", Position::new(0, 4), "New Name");
        assert_eq!(texts, vec!["[t](<a#New Name>)", "## New Name"]);
        let (mut texts, _) = run(&tv, "a.md", Position::new(1, 0), "c d");
        texts.sort();
        assert_eq!(texts, vec!["[f](<c d>)", "[t](<c d#Old Name>)"]);
    }

    #[test]
    fn rename_on_file_link_renames_link_target() {
        let tv = TestVault::new(&[("file1.md", "# t\n\n[[file2]]\n"), ("file2.md", "# t\n")]);
        let (texts, renamed) = run(&tv, "file1.md", Position::new(2, 4), "aaa");
        assert_eq!(renamed, Some(tv.path("aaa.md")));
        assert_eq!(texts, vec!["[[aaa]]"]);
    }

    #[test]
    fn rename_on_heading_link_renames_heading() {
        let tv = TestVault::new(&[
            ("foo.md", "# foo\n\n## bar\n"),
            ("note.md", "See [[foo#bar]].\n"),
        ]);
        let (texts, renamed) = run(&tv, "note.md", Position::new(0, 11), "baz");
        assert!(renamed.is_none());
        assert_eq!(texts, vec!["[[foo#baz]]", "## baz"]);
    }

    #[test]
    fn rename_into_subfolder_links_by_vault_path() {
        let tv = TestVault::new(&[
            ("dir1/note.md", "# Note\n"),
            ("ref.md", "[[dir1/note.md]] [n](dir1/note.md)\n"),
        ]);
        let (mut texts, renamed) = run(&tv, "dir1/note.md", Position::new(1, 0), "subdir/note");
        assert_eq!(renamed, Some(tv.path("dir1/subdir/note.md")));
        texts.sort();
        assert_eq!(
            texts,
            vec!["[[dir1/subdir/note]]", "[n](dir1/subdir/note.md)"]
        );
    }

    #[test]
    fn rename_keeps_md_link_folder_extension_and_encoding() {
        let tv = TestVault::new(&[
            ("\u{1F300} General/Lorem Ipsum.md", "# Lorem\n"),
            (
                "Index.md",
                "[L](./%F0%9F%8C%80%20General/Lorem%20Ipsum.md)\n",
            ),
        ]);
        let (texts, _) = run(
            &tv,
            "\u{1F300} General/Lorem Ipsum.md",
            Position::new(1, 0),
            "Hello World",
        );
        assert_eq!(
            texts,
            vec!["[L](./%F0%9F%8C%80%20General/Hello%20World.md)"]
        );
    }
}
