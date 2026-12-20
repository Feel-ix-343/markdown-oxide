//! textDocument/inlayHint (block transclusion). Owner: features worker.
//!
//! Port of `main`'s inlay_hint handler: for every embedded block link (`![[f#^id]]`,
//! `![..](f#^id)`) whose lines are inside the requested range, show the block text (without
//! its `^id`) after the link, cut to `block_transclusion_length`.
use super::Ctx;
use crate::config::EmbeddedBlockTransclusionLength;
use crate::model::RefKind;
use crate::query::{self, Preview};
use std::path::Path;
use tower_lsp::lsp_types::{InlayHint, InlayHintLabel, Position, Range};

pub fn inlay_hints(ctx: &Ctx, path: &Path, range: Range) -> Option<Vec<InlayHint>> {
    if !ctx.settings.inlay_hints || !ctx.settings.block_transclusion {
        return None;
    }
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let doc = vault.doc(file)?;

    let hints = doc
        .references
        .iter()
        .filter(|r| r.range.start.line >= range.start.line && r.range.end.line <= range.end.line)
        .filter(|r| matches!(r.kind, RefKind::MdBlock | RefKind::WikiBlock) && r.embed)
        .filter_map(|r| {
            let target = query::resolve(vault, file, r).into_iter().next()?;
            let Preview::Text(text) = query::preview(vault, &target)? else {
                return None;
            };
            let preview = text.trim();
            let preview = preview.get(0..preview.rfind('^')?)?.trim();
            // `partial = N` keeps the first N characters (not bytes) and adds `...` only when
            // the block is longer (main e9f1f41b).
            let preview = match ctx.settings.block_transclusion_length {
                EmbeddedBlockTransclusionLength::Partial(x) if preview.chars().count() > x => {
                    format!("{}...", preview.chars().take(x).collect::<String>())
                }
                _ => preview.to_string(),
            };
            Some(InlayHint {
                position: Position {
                    line: r.range.start.line,
                    character: r.range.end.character,
                },
                label: InlayHintLabel::String(preview),
                kind: None,
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            })
        })
        .collect();
    Some(hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;

    fn labels(h: Vec<InlayHint>) -> Vec<(Position, String)> {
        h.into_iter()
            .map(|h| match h.label {
                InlayHintLabel::String(s) => (h.position, s),
                _ => panic!(),
            })
            .collect()
    }

    #[test]
    fn embedded_block_previews() {
        let mut tv = TestVault::new(&[
            ("a.md", "![[b#^blk]] [[b#^blk]]\n"),
            ("b.md", "intro\nthe block text ^blk\n"),
        ]);
        let p = tv.path("a.md");
        let all = Range::new(Position::new(0, 0), Position::new(10, 0));
        assert_eq!(
            labels(inlay_hints(&tv.ctx(), &p, all).unwrap()),
            vec![(Position::new(0, 11), "the block text".to_string())]
        );
        tv.settings.block_transclusion_length = EmbeddedBlockTransclusionLength::Partial(2);
        assert_eq!(
            labels(inlay_hints(&tv.ctx(), &p, all).unwrap()),
            vec![(Position::new(0, 11), "th...".to_string())]
        );
        // Characters, not bytes; no `...` when nothing is cut.
        tv.settings.block_transclusion_length = EmbeddedBlockTransclusionLength::Partial(14);
        assert_eq!(
            labels(inlay_hints(&tv.ctx(), &p, all).unwrap()),
            vec![(Position::new(0, 11), "the block text".to_string())]
        );
        tv.settings.block_transclusion = false;
        assert!(inlay_hints(&tv.ctx(), &p, all).is_none());
    }
}
