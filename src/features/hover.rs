//! textDocument/hover. Owner: features worker.
//!
//! As on `main`, gated by `settings.hover`: a reference under the cursor shows its target's
//! preview (tags give no hover, see `ui::preview_reference`); a heading or block id under the
//! cursor previews itself with its backlinks (main 385b7b42). Other targets, including the file
//! itself on plain text, give no hover (a file preview anywhere in the note is #181).
use super::Ctx;
use crate::query::{self, Target};
use std::path::Path;
use tower_lsp::lsp_types::{Hover, HoverContents, Position};

pub fn hover(ctx: &Ctx, path: &Path, pos: Position) -> Option<Hover> {
    if !ctx.settings.hover {
        return None;
    }
    let file = ctx.file(path)?;
    let markup = match query::reference_at(ctx.vault, file, pos) {
        Some((_, reference)) => super::ui::preview_reference(ctx, path, reference)?,
        None => match query::target_at(ctx.vault, file, pos) {
            target @ (Target::Heading(..) | Target::Block(..)) => {
                super::ui::preview_target_with_dailynote(ctx, &target, &ctx.settings.dailynote)?
            }
            _ => return None,
        },
    };
    Some(Hover {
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
            let b = tv.path("b.md");
            assert!(hover(&ctx, &b, Position::new(0, 2)).is_none(), "plain text");
            assert!(
                hover(&ctx, &p, Position::new(0, 9)).is_none(),
                "tags have no hover"
            );
        }
        tv.settings.hover = false;
        assert!(hover(&tv.ctx(), &p, Position::new(0, 3)).is_none());
    }
}
