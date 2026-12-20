use std::{collections::HashMap, path::Path};

use tower_lsp::lsp_types::{CodeLens, CodeLensParams, Command, Location, Position, Range, Url};

use crate::vault::{Reference, Referenceable, Vault};

use serde::{Deserialize, Serialize};

/// A lens embeds its reference locations only while they stay small. Without
/// a bound, a long note that repeats a tag N times gets N lenses that each
/// list all N locations, and the response grows quadratically (hundreds of MB
/// for a 30k-line journal). Lenses over the bound still show the exact count;
/// their locations are computed when the lens is clicked.
const MAX_EMBEDDED_LOCATIONS_PER_LENS: usize = 500;
const MAX_EMBEDDED_LOCATIONS_TOTAL: usize = 20_000;

#[derive(Serialize, Deserialize)]
pub struct FindReferencesData {
    pub uri: Url,
    pub position: Position,
    /// Empty when omitted to bound the response size; resolve with
    /// [`lens_locations`] (the `moxide.referenceLocations` command).
    pub locations: Vec<Location>,
    /// Which referenceable starting at `position` the lens is for (several
    /// can share a position, e.g. the file lens and a heading on line 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<LensKind>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum LensKind {
    File,
    Heading,
    Block,
    Tag,
    Footnote,
    LinkRefDef,
}

fn lens_kind(referenceable: &Referenceable) -> Option<LensKind> {
    match referenceable {
        Referenceable::File(..) => Some(LensKind::File),
        Referenceable::Heading(..) => Some(LensKind::Heading),
        Referenceable::IndexedBlock(..) => Some(LensKind::Block),
        Referenceable::Tag(..) => Some(LensKind::Tag),
        Referenceable::Footnote(..) => Some(LensKind::Footnote),
        Referenceable::LinkRefDef(..) => Some(LensKind::LinkRefDef),
        Referenceable::UnresovledFile(..)
        | Referenceable::UnresolvedHeading(..)
        | Referenceable::UnresovledIndexedBlock(..) => None,
    }
}

fn lens_range(referenceable: &Referenceable) -> Option<Range> {
    match referenceable {
        Referenceable::File(..) => Some(Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        }),
        _ => Some(*referenceable.get_range()?),
    }
}

fn to_locations(references: &[(&Path, &Reference)]) -> Vec<Location> {
    references
        .iter()
        .filter_map(|(path, reference)| {
            Some(Location {
                uri: Url::from_file_path(path).ok()?,
                range: *reference.data().range,
            })
        })
        .collect()
}

pub fn code_lens(vault: &Vault, path: &Path, _params: &CodeLensParams) -> Option<Vec<CodeLens>> {
    let referenceables = vault.select_referenceable_nodes(Some(path));
    let Ok(uri) = Url::from_file_path(path) else {
        return Some(vec![]);
    };

    // One lookup per heading/block/tag/footnote in the file; index the vault's
    // references once instead of scanning all of them for each lookup.
    let index = vault.reference_index();
    // A tag's matches don't depend on where the tag is written, and the same
    // tag usually appears many times in a file, so compute each tag once.
    let mut tag_references: HashMap<&str, Vec<(&Path, &Reference)>> = HashMap::new();
    for referenceable in &referenceables {
        if let Referenceable::Tag(_, tag) = referenceable {
            tag_references
                .entry(tag.tag_ref.as_str())
                .or_insert_with(|| {
                    vault.select_references_for_referenceable_indexed(&index, referenceable)
                });
        }
    }

    let mut budget = MAX_EMBEDDED_LOCATIONS_TOTAL;
    let mut lenses = Vec::new();
    for referenceable in &referenceables {
        let owned;
        let references: &[(&Path, &Reference)] = match referenceable {
            Referenceable::Tag(_, tag) => &tag_references[tag.tag_ref.as_str()],
            _ => {
                owned = vault.select_references_for_referenceable_indexed(&index, referenceable);
                &owned
            }
        };
        if references.is_empty() {
            continue;
        }
        let Some(range) = lens_range(referenceable) else {
            continue;
        };

        let title = match (referenceable, references.len()) {
            (Referenceable::File(..), 1) => "1 reference to file".to_string(),
            (Referenceable::File(..), num) => format!("{} references to file ", num),
            (_, 1) => "1 reference".to_string(),
            (_, n) => format!("{} references", n),
        };

        let embed =
            references.len() <= MAX_EMBEDDED_LOCATIONS_PER_LENS && references.len() <= budget;
        let locations = if embed {
            budget -= references.len();
            to_locations(references)
        } else {
            vec![]
        };

        let Ok(argument) = serde_json::to_value(FindReferencesData {
            uri: uri.clone(),
            position: range.start,
            locations,
            // Only needed to resolve omitted locations on click; embedded
            // lenses keep the original argument shape clients already parse.
            kind: if embed {
                None
            } else {
                lens_kind(referenceable)
            },
        }) else {
            continue;
        };

        lenses.push(CodeLens {
            range,
            command: Some(Command {
                title,
                command: "moxide.findReferences".into(),
                arguments: Some(vec![argument]),
            }),
            data: None,
        });
    }

    Some(lenses)
}

/// The reference locations for a code lens: the embedded ones, or, when they
/// were omitted, the references of the referenceable the lens points at.
pub fn lens_locations(vault: &Vault, data: &FindReferencesData) -> Option<Vec<Location>> {
    if !data.locations.is_empty() {
        return Some(data.locations.clone());
    }
    let path = data.uri.to_file_path().ok()?;
    let kind = data.kind?;
    let referenceable = vault
        .select_referenceable_nodes(Some(&path))
        .into_iter()
        .find(|r| {
            lens_kind(r) == Some(kind)
                && lens_range(r).map(|range| range.start) == Some(data.position)
        })?;
    let references = vault.select_references_for_referenceable(&referenceable)?;
    Some(to_locations(&references))
}

#[cfg(test)]
mod tests {
    use tower_lsp::lsp_types::{
        ClientCapabilities, CodeLensParams, PartialResultParams, TextDocumentIdentifier, Url,
        WorkDoneProgressParams,
    };

    use super::{
        code_lens, lens_locations, FindReferencesData, LensKind, MAX_EMBEDDED_LOCATIONS_PER_LENS,
    };
    use crate::{config::Settings, vault::Vault};

    #[test]
    fn large_lenses_omit_locations_and_resolve_on_demand() {
        let root = std::env::temp_dir().join(format!("moxide-lens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // "#busy" appears more often than a lens may embed; "#rare" twice.
        let n = MAX_EMBEDDED_LOCATIONS_PER_LENS + 10;
        let text = format!("# Title #rare\n{}#rare\n", "line #busy\n".repeat(n));
        let path = root.join("note.md");
        std::fs::write(&path, &text).unwrap();
        let settings = Settings::new(&root, &ClientCapabilities::default()).unwrap();
        let vault = Vault::construct_vault(&settings, &root).unwrap();

        let uri = Url::from_file_path(&path).unwrap();
        let params = CodeLensParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let lenses = code_lens(&vault, &path, &params).unwrap();
        let data = |line: u32| -> (String, FindReferencesData) {
            let lens = lenses
                .iter()
                .find(|l| l.range.start.line == line && l.range.start.character > 0)
                .unwrap();
            let command = lens.command.as_ref().unwrap();
            let arg = command.arguments.as_ref().unwrap()[0].clone();
            (command.title.clone(), serde_json::from_value(arg).unwrap())
        };

        let (title, busy) = data(1);
        assert_eq!(title, format!("{} references", n));
        assert!(busy.locations.is_empty());
        let resolved = lens_locations(&vault, &busy).unwrap();
        assert_eq!(resolved.len(), n);

        // The "#rare" tag sits on the title heading's line: the lens must
        // resolve to the tag, not the heading.
        let (title, rare) = data(0);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(title, "2 references");
        assert_eq!(rare.locations.len(), 2);
        // Embedded lenses carry no kind; an omitted one would carry it.
        assert!(rare.kind.is_none());
        let stripped = FindReferencesData {
            locations: vec![],
            kind: Some(LensKind::Tag),
            ..rare
        };
        let mut resolved = lens_locations(&vault, &stripped).unwrap();
        let mut embedded = serde_json::from_value::<FindReferencesData>(
            lenses
                .iter()
                .find(|l| l.range.start.line == 0 && l.range.start.character > 0)
                .and_then(|l| l.command.as_ref())
                .and_then(|c| c.arguments.as_ref())
                .unwrap()[0]
                .clone(),
        )
        .unwrap()
        .locations;
        let key =
            |l: &tower_lsp::lsp_types::Location| (l.range.start.line, l.range.start.character);
        resolved.sort_by_key(key);
        embedded.sort_by_key(key);
        assert_eq!(resolved, embedded);
    }
}
