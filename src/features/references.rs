//! textDocument/references. Owner: features worker.
use super::Ctx;
use crate::query::{self, Target};
use std::path::Path;
use tower_lsp::lsp_types::{Location, Position, Url};

/// `main`'s references: a tag under the cursor, or a target with no reference under the
/// cursor, lists its own backlinks; a reference lists the backlinks of what it resolves to.
pub fn references(ctx: &Ctx, path: &Path, pos: Position) -> Option<Vec<Location>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let target = query::target_at(vault, file, pos);
    let refs = match query::reference_at(vault, file, pos) {
        Some(_) if matches!(target, Target::Tag(..)) => query::references_to(vault, &target),
        None => query::references_to(vault, &target),
        Some((_, reference)) => query::resolve(vault, file, reference)
            .iter()
            .flat_map(|t| query::references_to(vault, t))
            .collect(),
    };
    Some(
        refs.into_iter()
            .filter_map(|loc| {
                let uri = Url::from_file_path(vault.path(loc.file)?).ok()?;
                Some(Location {
                    uri,
                    range: vault.reference(loc)?.range,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::features::ui::test_util::TestVault;

    #[test]
    fn references_from_link_heading_and_tag() {
        let tv = TestVault::new(&[
            ("a.md", "[[b]] [[b#Two]] #t\n"),
            ("b.md", "one #t/sub\n## Two\n"),
        ]);
        let ctx = tv.ctx();
        let a = tv.path("a.md");
        let b = tv.path("b.md");
        // From a link: both links in a.md point at file b (heading links count).
        assert_eq!(references(&ctx, &a, Position::new(0, 2)).unwrap().len(), 2);
        // On the heading in b.md: only the heading link.
        let locs = references(&ctx, &b, Position::new(1, 3)).unwrap();
        assert_eq!(locs.len(), 1);
        assert_eq!(locs[0].range.start, Position::new(0, 6));
        // On a tag: tag targets match children by prefix.
        assert_eq!(references(&ctx, &a, Position::new(0, 17)).unwrap().len(), 2);
    }
}
