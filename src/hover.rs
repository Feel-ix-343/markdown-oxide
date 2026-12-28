use std::path::Path;

use tower_lsp::lsp_types::{Hover, HoverContents, HoverParams};

use crate::{
    config::Settings,
    ui::{preview_reference, preview_referenceable_with_dailynote},
    vault::{Referenceable, Vault},
};

pub fn hover(
    vault: &Vault,
    params: &HoverParams,
    path: &Path,
    settings: &Settings,
) -> Option<Hover> {
    if !settings.hover {
        return None;
    }

    let cursor_position = params.text_document_position_params.position;

    match (
        vault.select_reference_at_position(path, cursor_position),
        vault.select_referenceable_at_position(path, cursor_position),
    ) {
        (Some(reference), _) => {
            preview_reference(vault, path, reference, &settings.dailynote).map(|markup| Hover {
                contents: HoverContents::Markup(markup),
                range: None,
            })
        }
        // Hovering a heading or a block id previews it with its backlinks.
        // Plain text (the file referenceable) stays silent: a file preview
        // popping up anywhere in the note is what #181 removed.
        (
            None,
            Some(referenceable @ (Referenceable::Heading(..) | Referenceable::IndexedBlock(..))),
        ) => preview_referenceable_with_dailynote(vault, &referenceable, &settings.dailynote).map(
            |markup| Hover {
                contents: HoverContents::Markup(markup),
                range: None,
            },
        ),
        _ => None,
    }
}
