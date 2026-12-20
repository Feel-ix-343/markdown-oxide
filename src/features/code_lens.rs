//! textDocument/codeLens. Owner: features worker.
use super::Ctx;
use crate::query::{self, Target};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use tower_lsp::lsp_types::{CodeLens, Command, Location, Position, Url};

/// Argument of the `moxide.findReferences` command (same JSON as `main`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindReferencesData {
    pub uri: Url,
    pub position: Position,
    pub locations: Vec<Location>,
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

/// One lens per target in the file that has at least one reference; every lens embeds all of
/// its locations (main after #622). A tag gets one lens, on its first occurrence in the file:
/// its matches don't depend on where it is written, so a lens per occurrence would repeat the
/// same list N times. Titles are `main`'s, including the trailing space in
/// "{n} references to file ".
pub fn code_lens(ctx: &Ctx, path: &Path) -> Option<Vec<CodeLens>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let uri = Url::from_file_path(path).ok()?;
    let doc = vault.doc(file);
    let mut seen_tags: HashSet<&str> = HashSet::new();
    let lens = query::targets_in_file(vault, file)
        .into_iter()
        .filter(|target| match target {
            Target::Tag(_, i) => match doc.and_then(|d| d.tags.get(*i)) {
                Some(tag) => seen_tags.insert(tag.name.as_str()),
                None => true,
            },
            _ => true,
        })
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
            Some(CodeLens {
                range,
                command: Some(Command {
                    title,
                    command: "moxide.findReferences".into(),
                    arguments: Some(vec![serde_json::to_value(FindReferencesData {
                        uri: uri.clone(),
                        position: range.start,
                        locations: to_locations(ctx, &refs),
                    })
                    .ok()?]),
                }),
                data: None,
            })
        })
        .collect();
    Some(lens)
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
        assert!(arg.get("kind").is_none());
        let data: FindReferencesData = serde_json::from_value(arg).unwrap();
        assert_eq!(data.position, Position::new(1, 0));
        assert_eq!(data.locations.len(), 2);
    }

    #[test]
    fn tag_gets_one_lens_on_first_occurrence_with_all_locations() {
        let n = 600;
        let text = format!("# Title #rare\n{}#rare\n", "line #busy\n".repeat(n));
        let tv = TestVault::new(&[("note.md", &text)]);
        let lenses = code_lens(&tv.ctx(), &tv.path("note.md")).unwrap();
        let tag_lenses: Vec<_> = lenses
            .iter()
            .filter(|l| l.range.start.character > 0)
            .collect();
        assert_eq!(tag_lenses.len(), 2, "one lens per distinct tag");
        let data = |l: &CodeLens| -> (String, FindReferencesData) {
            let command = l.command.as_ref().unwrap();
            (
                command.title.clone(),
                serde_json::from_value(command.arguments.as_ref().unwrap()[0].clone()).unwrap(),
            )
        };
        let (title, rare) = data(tag_lenses[0]);
        assert_eq!(tag_lenses[0].range.start.line, 0);
        assert_eq!(title, "2 references");
        assert_eq!(rare.locations.len(), 2);
        let (title, busy) = data(tag_lenses[1]);
        assert_eq!(tag_lenses[1].range.start.line, 1);
        assert_eq!(title, format!("{n} references"));
        assert_eq!(busy.locations.len(), n);
    }
}
