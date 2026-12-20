//! textDocument/hover. Owner: features worker.
//!
//! As on `main`: only references show a hover (targets under the cursor don't), gated by
//! `settings.hover`; tags give no hover (see `ui::preview_reference`).
use super::Ctx;
use std::path::Path;
use tower_lsp::lsp_types::{Hover, HoverContents, Position};

pub fn hover(ctx: &Ctx, path: &Path, pos: Position) -> Option<Hover> {
    if !ctx.settings.hover {
        return None;
    }
    let file = ctx.file(path)?;
    let (_, reference) = crate::query::reference_at(ctx.vault, file, pos)?;
    super::ui::preview_reference(ctx, path, reference).map(|markup| Hover {
        contents: HoverContents::Markup(markup),
        range: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;

    #[test]
    fn hover_on_link_only_and_gated() {
        let mut tv =
            TestVault::new(&[("a.md", "x [[b]] #tag\n"), ("b.md", "line one\nline two\n")]);
        let p = tv.path("a.md");
        {
            let ctx = tv.ctx();
            let h = hover(&ctx, &p, Position::new(0, 3)).expect("hover on link");
            let HoverContents::Markup(m) = h.contents else {
                panic!()
            };
            assert!(m.value.starts_with("`File Preview:`"), "{}", m.value);
            assert!(m.value.ends_with("No Backlinks"), "{}", m.value);
            assert!(hover(&ctx, &p, Position::new(0, 0)).is_none());
            assert!(
                hover(&ctx, &p, Position::new(0, 9)).is_none(),
                "tags have no hover"
            );
        }
        tv.settings.hover = false;
        assert!(hover(&tv.ctx(), &p, Position::new(0, 3)).is_none());
    }
}
