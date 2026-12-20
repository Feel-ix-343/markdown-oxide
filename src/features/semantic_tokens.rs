//! semanticTokens/full. Owner: features worker.
//!
//! One token per reference, sorted by start; legend index 0 (decorator) = resolved,
//! 1 (comment) = unresolved link, as on `main`.
use super::Ctx;
use std::collections::HashSet;
use std::path::Path;
use tower_lsp::lsp_types::{SemanticToken, SemanticTokens, SemanticTokensResult};

pub fn semantic_tokens_full(ctx: &Ctx, path: &Path) -> Option<SemanticTokensResult> {
    if !ctx.settings.semantic_tokens {
        return None;
    }
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let doc = vault.doc(file)?;
    let unresolved: HashSet<usize> = crate::query::unresolved_in_file(vault, file)
        .into_iter()
        .collect();

    let mut order: Vec<usize> = (0..doc.references.len()).collect();
    // Stable sort, like `main`'s `sorted_by_key`.
    order.sort_by_key(|&i| {
        let r = &doc.references[i].range;
        (r.start.line, r.start.character)
    });

    let mut prev: Option<tower_lsp::lsp_types::Position> = None;
    let data = order
        .into_iter()
        .map(|i| {
            let range = doc.references[i].range;
            let (delta_line, delta_start) = match prev {
                None => (range.start.line, range.start.character),
                Some(p) if p.line == range.start.line => (0, range.start.character - p.character),
                Some(p) => (range.start.line - p.line, range.start.character),
            };
            prev = Some(range.start);
            SemanticToken {
                delta_line,
                delta_start,
                // Fix (#466): `main` computed end.character - start.character even for
                // references that span lines (u32 underflow). A multi-line reference's token
                // is clamped to the rest of its first line.
                length: if range.end.line == range.start.line {
                    range.end.character.saturating_sub(range.start.character)
                } else {
                    let line_len = doc
                        .line_with_eol(range.start.line as usize)
                        .map(|l| l.trim_end_matches(['\n', '\r']).chars().count() as u32)
                        .unwrap_or(0);
                    line_len.saturating_sub(range.start.character)
                },
                token_type: if unresolved.contains(&i) { 1 } else { 0 },
                token_modifiers_bitset: 0,
            }
        })
        .collect();

    Some(SemanticTokensResult::Tokens(SemanticTokens {
        result_id: None,
        data,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;

    #[test]
    fn encodes_deltas_and_unresolved() {
        let tv = TestVault::new(&[("a.md", "[[b]] [[x]]\n  #tag\n"), ("b.md", "b\n")]);
        let Some(SemanticTokensResult::Tokens(t)) =
            semantic_tokens_full(&tv.ctx(), &tv.path("a.md"))
        else {
            panic!()
        };
        let got: Vec<_> = t
            .data
            .iter()
            .map(|t| (t.delta_line, t.delta_start, t.length, t.token_type))
            .collect();
        assert_eq!(got, vec![(0, 0, 5, 0), (0, 6, 5, 1), (1, 2, 4, 0)]);
    }

    #[test]
    fn wrapped_link_token_is_clamped_to_its_first_line() {
        let tv = TestVault::new(&[("a.md", "see ([long\nname](b.md))\n"), ("b.md", "b\n")]);
        let Some(SemanticTokensResult::Tokens(t)) =
            semantic_tokens_full(&tv.ctx(), &tv.path("a.md"))
        else {
            panic!()
        };
        assert_eq!(t.data.len(), 1);
        for tok in &t.data {
            assert!(
                tok.delta_start + tok.length <= "see ([long".len() as u32,
                "{tok:?}"
            );
        }
    }
}
