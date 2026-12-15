use std::path::Path;

use itertools::Itertools;
use tower_lsp::lsp_types::{MarkupContent, MarkupKind};

use crate::vault::{get_obsidian_ref_path, Preview, Reference, Referenceable, Vault};

fn referenceable_string(
    vault: &Vault,
    referenceables: &[Referenceable],
    exclude: Option<(&Path, &Reference)>,
) -> Option<String> {
    let referenceable = referenceables.first()?;

    let preview = vault.select_referenceable_preview(referenceable);

    let written_text_preview = match preview {
        Some(Preview::Empty) => "No Text".into(),
        Some(Preview::Text(text)) => match referenceable {
            Referenceable::File(_, _) => format!("`File Preview:`\n\n{}", text),
            Referenceable::Heading(_, _) => format!("`Heading Preview:`\n\n{}", text),
            Referenceable::IndexedBlock(_, _) => format!("`Block Preview:`\n\n{}", text),
            Referenceable::Footnote(_, _) => format!("`Footnote Preview:`\n\n{}", text),
            _ => format!("`Preview:`\n{}", text),
        },
        None => "No Preview".into(),
    };

    let references = referenceables
        .iter()
        .flat_map(|i| vault.select_references_for_referenceable(i))
        .flatten()
        // don't list the reference being hovered as its own backlink
        .filter(|(path, reference)| match exclude {
            Some((ex_path, ex_ref)) => {
                !(*path == ex_path && reference.data().range == ex_ref.data().range)
            }
            None => true,
        })
        .take(20)
        .collect_vec();

    let backlinks_preview = if references.is_empty() {
        "No Backlinks".to_string()
    } else {
        references
            .into_iter()
            .flat_map(|(path, reference)| {
                let line = String::from_iter(
                    vault.select_line(path, reference.data().range.start.line as isize)?,
                );
                let title = get_obsidian_ref_path(vault.root_dir(), path)?;
                Some((title, line))
            })
            .chunk_by(|(title, _)| title.clone())
            .into_iter()
            .map(|(title, lines)| {
                let items = lines
                    .map(|(_, line)| {
                        let line = line.trim();
                        let line = ["- ", "* ", "+ "]
                            .iter()
                            .find_map(|m| line.strip_prefix(m))
                            .unwrap_or(line);
                        format!("- {}", line)
                    })
                    .join("\n");
                format!("### {}\n\n{}", title, items)
            })
            .join("\n\n")
    };

    Some(format!(
        "{}\n\n`...`\n\n---\n\n# Backlinks\n\n{}",
        written_text_preview, backlinks_preview
    ))
}

pub fn preview_referenceable(
    vault: &Vault,
    referenceable: &Referenceable,
) -> Option<MarkupContent> {
    let display = referenceable_string(vault, &[referenceable.clone()], None)?;

    Some(MarkupContent {
        kind: MarkupKind::Markdown,
        value: display,
    })
}

use Reference::*;

pub fn preview_reference(
    vault: &Vault,
    reference_path: &Path,
    reference: &Reference,
) -> Option<MarkupContent> {
    match reference {
        WikiFileLink(..)
        | WikiHeadingLink(..)
        | WikiIndexedBlockLink(..)
        | Footnote(_)
        | MDFileLink(..)
        | MDHeadingLink(..)
        | MDIndexedBlockLink(..)
        | LinkRef(..) => {
            let referenceables_for_reference =
                vault.select_referenceables_for_reference(reference, reference_path);

            let display = referenceable_string(
                vault,
                &referenceables_for_reference,
                Some((reference_path, reference)),
            )?;

            Some(MarkupContent {
                kind: MarkupKind::Markdown,
                value: display,
            })
        }
        Tag(_) => None,
    }
}
