use std::{collections::HashSet, path::Path};

use itertools::Itertools;
use tower_lsp::lsp_types::{CodeLens, CodeLensParams, Command, Location, Position, Url};

use crate::vault::{Referenceable, Vault};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct FindReferencesData {
    pub uri: Url,
    pub position: Position,
    pub locations: Vec<Location>,
}

pub fn code_lens(vault: &Vault, path: &Path, _params: &CodeLensParams) -> Option<Vec<CodeLens>> {
    let referenceables = vault.select_referenceable_nodes(Some(path));
    // One lookup per heading/block/tag/footnote in the file; index the vault's
    // references once instead of scanning all of them for each lookup.
    let index = vault.reference_index();
    // A tag gets one lens, on its first occurrence in the file. Its matches
    // don't depend on where it is written, so a lens on every occurrence would
    // repeat the same list: a note using a tag N times would send N lenses of
    // N locations each (hundreds of MB for a long journal).
    let mut seen_tags: HashSet<String> = HashSet::new();
    let data = referenceables
        .into_iter()
        .filter(|referenceable| match referenceable {
            Referenceable::Tag(_, tag) => seen_tags.insert(tag.tag_ref.clone()),
            _ => true,
        })
        .map(|referenceable| {
            let references =
                vault.select_references_for_referenceable_indexed(&index, &referenceable);
            (referenceable, references)
        })
        .collect_vec();

    let lens = data
        .into_iter()
        .filter(|(_, references)| !references.is_empty())
        .filter_map(|(referenceable, references)| {
            let title = match (&referenceable, references.len()) {
                (Referenceable::File(..), 1) => "1 reference to file".to_string(),
                (Referenceable::File(..), num) => format!("{} references to file ", num),
                (_, 1) => "1 reference".to_string(),
                (_, n) => format!("{} references", n),
            };

            let locations = references
                .into_iter()
                .filter_map(|(path, reference)| {
                    Some(Location {
                        uri: Url::from_file_path(path).ok()?,
                        range: *reference.data().range,
                    })
                })
                .collect_vec();

            let range = match referenceable {
                Referenceable::File(..) => tower_lsp::lsp_types::Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: 0,
                        character: 1,
                    },
                },
                _ => *referenceable.get_range()?,
            };

            Some(CodeLens {
                range,
                command: Some(Command {
                    title,
                    command: "moxide.findReferences".into(),
                    arguments: Some(vec![serde_json::to_value(FindReferencesData {
                        uri: Url::from_file_path(path).ok()?,
                        position: range.start,
                        locations,
                    })
                    .ok()?]),
                }),
                data: None,
            })
        })
        .collect_vec();

    Some(lens)
}
