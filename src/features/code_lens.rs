//! textDocument/codeLens. Owner: features worker.
use super::Ctx;
use crate::query::{self, Target};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tower_lsp::lsp_types::{CodeLens, Command, Location, Position, Url};

/// A lens embeds its reference locations only while they stay small (main 7881b0ee): without
/// a bound, a long note that repeats a tag N times gets N lenses that each list all N
/// locations, and the response grows quadratically. Lenses over the bound still show the exact
/// count; their locations are computed on click ([`lens_locations`]).
pub const MAX_EMBEDDED_LOCATIONS_PER_LENS: usize = 500;
pub const MAX_EMBEDDED_LOCATIONS_TOTAL: usize = 20_000;

/// Argument of the `moxide.findReferences` command (same JSON as `main`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindReferencesData {
    pub uri: Url,
    pub position: Position,
    /// Empty when omitted to bound the response size; resolve with [`lens_locations`].
    pub locations: Vec<Location>,
    /// Which target starting at `position` the lens is for (several can share a position, e.g.
    /// the file lens and a heading on line 0). Only set when the locations are omitted, so that
    /// embedded lenses keep the argument shape clients already parse (main adc733ed).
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

fn lens_kind(target: &Target) -> Option<LensKind> {
    Some(match target {
        Target::File(..) => LensKind::File,
        Target::Heading(..) => LensKind::Heading,
        Target::Block(..) => LensKind::Block,
        Target::Tag(..) => LensKind::Tag,
        Target::Footnote(..) => LensKind::Footnote,
        Target::LinkRefDef(..) => LensKind::LinkRefDef,
        _ => return None,
    })
}

fn to_locations(ctx: &Ctx, refs: &[crate::index::RefLoc]) -> Vec<Location> {
    let vault = ctx.vault;
    refs.iter()
        .filter_map(|loc| {
            Some(Location {
                uri: Url::from_file_path(vault.path(loc.file)?).ok()?,
                range: vault.reference(*loc)?.range,
            })
        })
        .collect()
}

/// One lens per target in the file that has at least one reference. Titles are `main`'s,
/// including the trailing space in "{n} references to file ".
pub fn code_lens(ctx: &Ctx, path: &Path) -> Option<Vec<CodeLens>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let uri = Url::from_file_path(path).ok()?;
    let mut budget = MAX_EMBEDDED_LOCATIONS_TOTAL;
    let lens = query::targets_in_file(vault, file)
        .into_iter()
        .filter_map(|target| {
            let refs = query::references_to(vault, &target);
            if refs.is_empty() {
                return None;
            }
            let title = match (&target, refs.len()) {
                (Target::File(..), 1) => "1 reference to file".to_string(),
                (Target::File(..), n) => format!("{} references to file ", n),
                (_, 1) => "1 reference".to_string(),
                (_, n) => format!("{} references", n),
            };
            let range = query::target_range(vault, &target)?;
            let embed = refs.len() <= MAX_EMBEDDED_LOCATIONS_PER_LENS && refs.len() <= budget;
            let locations = if embed {
                budget -= refs.len();
                to_locations(ctx, &refs)
            } else {
                vec![]
            };
            Some(CodeLens {
                range,
                command: Some(Command {
                    title,
                    command: "moxide.findReferences".into(),
                    arguments: Some(vec![serde_json::to_value(FindReferencesData {
                        uri: uri.clone(),
                        position: range.start,
                        locations,
                        kind: if embed { None } else { lens_kind(&target) },
                    })
                    .ok()?]),
                }),
                data: None,
            })
        })
        .collect();
    Some(lens)
}

/// The reference locations of a code lens: the embedded ones, or, when they were omitted,
/// the references of the target the lens points at (`kind` at `position` in `uri`).
pub fn lens_locations(ctx: &Ctx, data: &FindReferencesData) -> Option<Vec<Location>> {
    if !data.locations.is_empty() {
        return Some(data.locations.clone());
    }
    let kind = data.kind?;
    let path = data.uri.to_file_path().ok()?;
    let vault = ctx.vault;
    let file = ctx.file(&path)?;
    let target = query::targets_in_file(vault, file).into_iter().find(|t| {
        lens_kind(t) == Some(kind)
            && query::target_range(vault, t).map(|r| r.start) == Some(data.position)
    })?;
    Some(to_locations(ctx, &query::references_to(vault, &target)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;

    #[test]
    fn lens_titles() {
        let tv = TestVault::new(&[
            ("a.md", "[[b]] [[b#Two]] [[b#Two]]\n"),
            ("b.md", "one\n## Two\n## Three\n"),
        ]);
        let lenses = code_lens(&tv.ctx(), &tv.path("b.md")).unwrap();
        let titles: Vec<_> = lenses
            .iter()
            .map(|l| l.command.as_ref().unwrap().title.clone())
            .collect();
        assert_eq!(titles, vec!["3 references to file ", "2 references"]);
        let arg = lenses[1]
            .command
            .as_ref()
            .unwrap()
            .arguments
            .as_ref()
            .unwrap()[0]
            .clone();
        assert!(arg.get("kind").is_none(), "embedded lenses carry no kind");
        let data: FindReferencesData = serde_json::from_value(arg).unwrap();
        assert_eq!(data.position, Position::new(1, 0));
        assert_eq!(data.locations.len(), 2);
    }

    #[test]
    fn large_lenses_omit_locations_and_resolve_on_demand() {
        let n = MAX_EMBEDDED_LOCATIONS_PER_LENS + 10;
        let text = format!("# Title #rare\n{}#rare\n", "line #busy\n".repeat(n));
        let tv = TestVault::new(&[("note.md", &text)]);
        let ctx = tv.ctx();
        let lenses = code_lens(&ctx, &tv.path("note.md")).unwrap();
        let data = |line: u32| -> (String, serde_json::Value) {
            let lens = lenses
                .iter()
                .find(|l| l.range.start.line == line && l.range.start.character > 0)
                .unwrap();
            let command = lens.command.as_ref().unwrap();
            (
                command.title.clone(),
                command.arguments.as_ref().unwrap()[0].clone(),
            )
        };
        let (title, busy) = data(1);
        assert_eq!(title, format!("{n} references"));
        assert_eq!(busy["kind"], serde_json::json!("tag"));
        let busy: FindReferencesData = serde_json::from_value(busy).unwrap();
        assert!(busy.locations.is_empty());
        assert_eq!(lens_locations(&ctx, &busy).unwrap().len(), n);
        // "#rare" sits on the heading's line: the lens resolves to the tag, not the heading.
        let (title, rare) = data(0);
        assert_eq!(title, "2 references");
        let rare: FindReferencesData = serde_json::from_value(rare).unwrap();
        assert_eq!(rare.locations.len(), 2);
        assert!(rare.kind.is_none());
        let stripped = FindReferencesData {
            locations: vec![],
            kind: Some(LensKind::Tag),
            ..rare.clone()
        };
        assert_eq!(lens_locations(&ctx, &stripped).unwrap(), rare.locations);
    }
}
