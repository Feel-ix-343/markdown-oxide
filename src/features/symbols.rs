//! documentSymbol + workspace/symbol. Owner: features worker.
use super::Ctx;
use crate::model::Heading;
use crate::query::{self, Target};
use nucleo_matcher::{
    pattern::{CaseMatching, Normalization, Pattern},
    Matcher, Utf32Str,
};
use std::path::Path;
use tower_lsp::lsp_types::{
    DocumentSymbol, DocumentSymbolResponse, Location, SymbolInformation, SymbolKind, Url,
};

/// Nested heading tree (`main`'s `construct_tree`); None for a file without headings.
pub fn document_symbol(ctx: &Ctx, path: &Path) -> Option<DocumentSymbolResponse> {
    let doc = ctx.vault.doc(ctx.file(path)?)?;
    let tree = construct_tree(&doc.headings)?;
    Some(DocumentSymbolResponse::Nested(tree))
}

/// A heading owns every following heading of a deeper level, up to the next heading of
/// the same or a shallower level. Leaves have `children: None`.
#[allow(deprecated)]
fn construct_tree(headings: &[Heading]) -> Option<Vec<DocumentSymbol>> {
    let (first, rest) = headings.split_first()?;
    let split = rest
        .iter()
        .position(|h| first.level >= h.level)
        .unwrap_or(rest.len());
    let (children, siblings) = rest.split_at(split);
    let node = DocumentSymbol {
        name: first.text.clone(),
        detail: None,
        kind: SymbolKind::STRUCT,
        tags: None,
        deprecated: None,
        range: first.range,
        selection_range: first.range,
        children: construct_tree(children),
    };
    Some(
        std::iter::once(node)
            .chain(construct_tree(siblings).into_iter().flatten())
            .collect(),
    )
}

/// One symbol per name of a target: its refname, plus frontmatter aliases for files
/// (`main`'s `to_symbol_informations`). Unresolved targets have no range and give none.
#[allow(deprecated)]
fn symbol_informations(ctx: &Ctx, target: &Target) -> Vec<SymbolInformation> {
    let vault = ctx.vault;
    let Some(range) = query::target_range(vault, target) else {
        return vec![];
    };
    let Ok(uri) = Url::from_file_path(query::target_path(vault, target)) else {
        return vec![];
    };
    let kind = match target {
        Target::File(..) => SymbolKind::FILE,
        Target::Tag(..) => SymbolKind::CONSTANT,
        _ => SymbolKind::KEY,
    };
    let name = query::refname(vault, target).map(|r| r.full);
    let aliases: Vec<String> = match target {
        Target::File(f) => vault
            .doc(*f)
            .and_then(|d| d.metadata.as_ref())
            .map(|m| m.aliases.clone())
            .unwrap_or_default(),
        _ => vec![],
    };
    name.into_iter()
        .chain(aliases)
        .map(|name| SymbolInformation {
            name,
            kind,
            tags: None,
            deprecated: None,
            location: Location {
                uri: uri.clone(),
                range,
            },
            container_name: None,
        })
        .collect()
}

/// Every target's symbols; an empty query returns all of them unfiltered (clients filter
/// themselves), otherwise nucleo-scored (smart case/normalization), score > 0, best first
/// (stable for ties).
pub fn workspace_symbol(ctx: &Ctx, query: &str) -> Option<Vec<SymbolInformation>> {
    let symbols: Vec<SymbolInformation> = query::all_targets(ctx.vault)
        .iter()
        .flat_map(|t| symbol_informations(ctx, t))
        .collect();
    if query.trim().is_empty() {
        return Some(symbols);
    }
    let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, SymbolInformation)> = symbols
        .into_iter()
        .map(|s| {
            let score = pattern
                .score(Utf32Str::new(s.name.as_str(), &mut buf), &mut matcher)
                .unwrap_or(0);
            (score, s)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by(|(a, _), (b, _)| b.cmp(a));
    Some(scored.into_iter().map(|(_, s)| s).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp::lsp_types::Range;

    fn h(level: u8, text: &str) -> Heading {
        Heading {
            text: text.into(),
            level,
            range: Range::default(),
        }
    }

    fn shape(nodes: &[DocumentSymbol]) -> String {
        nodes
            .iter()
            .map(|n| match &n.children {
                Some(c) => format!("{}({})", n.name, shape(c)),
                None => n.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn tree_like_main() {
        let t = construct_tree(&[
            h(1, "A"),
            h(2, "B"),
            h(3, "C"),
            h(2, "D"),
            h(1, "E"),
            h(1, "F"),
        ])
        .unwrap();
        assert_eq!(shape(&t), "A(B(C),D),E,F");
        let t = construct_tree(&[h(2, "A"), h(1, "B"), h(3, "C")]).unwrap();
        assert_eq!(shape(&t), "A,B(C)");
        assert!(construct_tree(&[]).is_none());
    }

    #[test]
    fn workspace_symbols_vault() {
        use crate::features::ui::test_util::TestVault;
        let tv = TestVault::new(&[
            (
                "notes/alpha.md",
                "---\naliases: [Ally]\n---\n# Intro\n#tag [[missing]]\n",
            ),
            ("beta.md", "b\n"),
        ]);
        let ctx = tv.ctx();
        let all = workspace_symbol(&ctx, "  ").unwrap();
        let names: Vec<_> = all.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"notes/alpha"));
        assert!(names.contains(&"Ally"));
        assert!(names.contains(&"notes/alpha#Intro"));
        assert!(names.contains(&"#tag"));
        assert!(
            !names.contains(&"missing"),
            "unresolved targets have no symbol"
        );
        let hits = workspace_symbol(&ctx, "beta").unwrap();
        assert_eq!(hits[0].name, "beta");
        assert_eq!(hits[0].kind, SymbolKind::FILE);
    }
}
