//! textDocument/definition. Owner: features worker.
use super::Ctx;
use crate::query;
use std::path::Path;
use tower_lsp::lsp_types::{Location, Position, Url};

/// `main`'s goto_definition: every resolved target of the reference under the cursor
/// (files at 0:0..0:1). Unresolved targets have no range and are dropped.
pub fn definition(ctx: &Ctx, path: &Path, pos: Position) -> Option<Vec<Location>> {
    let file = ctx.file(path)?;
    let (_, reference) = query::reference_at(ctx.vault, file, pos)?;
    Some(
        query::resolve(ctx.vault, file, reference)
            .into_iter()
            .filter_map(|target| {
                let range = query::target_range(ctx.vault, &target)?;
                // `main` unwrapped here; odd paths are skipped instead (#536).
                let uri = Url::from_file_path(query::target_path(ctx.vault, &target)).ok()?;
                Some(Location { uri, range })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;
    use tower_lsp::lsp_types::Range;

    #[test]
    fn goes_to_file_and_heading() {
        let tv = TestVault::new(&[
            ("a.md", "[[b]] [[b#Two]] [[missing]]\n"),
            ("b.md", "one\n## Two\n"),
        ]);
        let ctx = tv.ctx();
        let p = tv.path("a.md");
        let uri = Url::from_file_path(tv.path("b.md")).unwrap();
        assert_eq!(
            definition(&ctx, &p, Position::new(0, 2)).unwrap(),
            vec![Location {
                uri: uri.clone(),
                range: Range::new(Position::new(0, 0), Position::new(0, 1))
            }]
        );
        let locs = definition(&ctx, &p, Position::new(0, 8)).unwrap();
        assert_eq!(locs.len(), 1);
        assert_eq!(locs[0].range.start, Position::new(1, 0));
        assert_eq!(definition(&ctx, &p, Position::new(0, 20)).unwrap(), vec![]);
        assert!(definition(&ctx, &p, Position::new(1, 0)).is_none());
    }
}
