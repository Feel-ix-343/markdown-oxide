//! textDocument/codeLens. Owner: features worker.
use super::Ctx;
use crate::query::{self, Target};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tower_lsp::lsp_types::{CodeLens, Command, Location, Position, Url};

/// Argument of the `moxide.findReferences` command (same JSON as `main`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindReferencesData {
    pub uri: Url,
    pub position: Position,
    pub locations: Vec<Location>,
}

/// One lens per target in the file that has at least one reference. Titles are `main`'s,
/// including the trailing space in "{n} references to file ".
pub fn code_lens(ctx: &Ctx, path: &Path) -> Option<Vec<CodeLens>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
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
            let locations = refs
                .into_iter()
                .filter_map(|loc| {
                    Some(Location {
                        uri: Url::from_file_path(vault.path(loc.file)?).ok()?,
                        range: vault.reference(loc)?.range,
                    })
                })
                .collect();
            let range = query::target_range(vault, &target)?;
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
        let data: FindReferencesData = serde_json::from_value(arg).unwrap();
        assert_eq!(data.position, Position::new(1, 0));
        assert_eq!(data.locations.len(), 2);
    }
}
