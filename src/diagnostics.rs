use std::{
    collections::HashMap,
    mem::{discriminant, Discriminant},
    path::{Path, PathBuf},
};

use rayon::prelude::*;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, Url};

use crate::{
    config::Settings,
    vault::{link_candidate_key, Reference, Referenceable, Vault},
};

pub fn path_unresolved_references<'a>(
    vault: &'a Vault,
    path: &'a Path,
) -> Option<Vec<(&'a Path, &'a Reference)>> {
    let referenceables = vault.select_referenceable_nodes(None);
    let pathreferences = vault.select_references(Some(path))?;

    // Only file/heading/block links can resolve to an unresolved referenceable
    // (tags, footnotes and link refs never match one), and such a link can only
    // match referenceables that share its candidate key. Bucket the
    // referenceables by that key, keeping their original order, so the first
    // match found below is the same one a full linear scan would find.
    let mut buckets: HashMap<String, Vec<&Referenceable>> = HashMap::new();
    for referenceable in &referenceables {
        if let Some(key) = referenceable.link_candidate_key(vault.root_dir()) {
            buckets.entry(key).or_default().push(referenceable);
        }
    }

    let unresolved = pathreferences
        .into_par_iter()
        .filter(|(path, reference)| {
            let Some(candidates) = link_candidate_key(reference).and_then(|key| buckets.get(&key))
            else {
                return false;
            };

            let matched_option = candidates
                .iter()
                .find(|referenceable| reference.references(vault.root_dir(), path, referenceable));

            matched_option.is_some_and(|matched| matched.is_unresolved())
        })
        .collect::<Vec<_>>();

    Some(unresolved)
}

/// Groups wikilinks and markdown links of the same kind (file, heading,
/// block); other references keep their own variant.
fn link_kind(reference: &Reference) -> Discriminant<Reference> {
    match reference {
        Reference::MDFileLink(data) => discriminant(&Reference::WikiFileLink(data.clone())),
        Reference::MDHeadingLink(data, file, infile) => discriminant(&Reference::WikiHeadingLink(
            data.clone(),
            file.clone(),
            infile.clone(),
        )),
        Reference::MDIndexedBlockLink(data, file, infile) => discriminant(
            &Reference::WikiIndexedBlockLink(data.clone(), file.clone(), infile.clone()),
        ),
        other => discriminant(other),
    }
}

pub fn diagnostics(
    vault: &Vault,
    settings: &Settings,
    (path, _uri): (&PathBuf, &Url),
) -> Option<Vec<Diagnostic>> {
    if !settings.unresolved_diagnostics {
        return None;
    }

    let unresolved = path_unresolved_references(vault, path)?;
    if unresolved.is_empty() {
        return Some(vec![]);
    }

    // Unresolved references are always file/heading/block links (never
    // footnotes), so "used N times" counts every reference in the vault of the
    // same link kind and with the same reference text, whether written as a
    // wikilink or a markdown link.
    let allreferences = vault.select_references(None)?;
    let mut usage_counts: HashMap<_, usize> = HashMap::new();
    for (_, reference) in &allreferences {
        *usage_counts
            .entry((
                link_kind(reference),
                reference.data().reference_text.as_str(),
            ))
            .or_default() += 1;
    }

    let diags: Vec<Diagnostic> = unresolved
        .into_par_iter()
        .map(|(_path, reference)| Diagnostic {
            range: *reference.data().range,
            message: match usage_counts
                .get(&(
                    link_kind(reference),
                    reference.data().reference_text.as_str(),
                ))
                .copied()
                .unwrap_or(0)
            {
                num if num > 1 => format!("Unresolved Reference used {} times", num),
                _ => "Unresolved Reference".to_string(),
            },
            source: Some("markdown-oxide".into()),
            severity: Some(DiagnosticSeverity::INFORMATION),
            ..Default::default()
        })
        .collect();

    Some(diags)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use itertools::Itertools;
    use tower_lsp::lsp_types::ClientCapabilities;

    use super::path_unresolved_references;
    use crate::{
        config::Settings,
        vault::{Reference, Referenceable, Vault},
    };

    /// The original O(references × referenceables) implementation.
    fn naive_unresolved<'a>(vault: &'a Vault, path: &'a Path) -> Vec<(&'a Path, &'a Reference)> {
        let referenceables = vault.select_referenceable_nodes(None);
        vault
            .select_references(Some(path))
            .unwrap()
            .into_iter()
            .filter(|(path, reference)| {
                referenceables
                    .iter()
                    .find(|r| reference.references(vault.root_dir(), path, r))
                    .is_some_and(Referenceable::is_unresolved)
            })
            .collect()
    }

    /// A small vault with tricky links (case, `./` and nested paths, `%20`,
    /// slugged headings, missing targets), nested tags, footnotes and link
    /// reference definitions. Returns (root, source.md path, vault).
    fn fixture(name: &str) -> (PathBuf, PathBuf, Vault) {
        let root = std::env::temp_dir().join(format!("moxide-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub/deeper")).unwrap();
        let files = [
            (
                "Alpha.md",
                "# Alpha\n## Some Heading\nblock ^b1\n#tag/sub [^1]\n[^1]: other\n",
            ),
            ("sub/Beta Note.md", "# Beta\n#tag #Tag\n"),
            ("sub/deeper/gamma.md", "text ^g1\n[Ref]\n"),
            (
                "source.md",
                "[[alpha]] [[Alpha#Some Heading]] [[alpha#Some-Heading]] [[Alpha#Missing]]
[[Alpha#^b1]] [[Alpha#^nope]] [[missing]] [[Missing]] [[missing#Head]]
[[sub/Beta Note]] [[./sub/Beta Note]] [[/sub/Beta Note]] [[sub/beta note]]
[x](sub/Beta%20Note.md) [y](sub/deeper/gamma.md#^g1) [z](sub/deeper/gamma.md#^zz)
[[gamma]] [[GAMMA#^g1]] [[other/gamma]] #tag #tag/sub/deep #tagged [^1] [ref] [REF]
[^1]: footnote
[ref]: https://example.com
",
            ),
        ];
        for (name, text) in files {
            std::fs::write(root.join(name), text).unwrap();
        }
        let settings = Settings::new(&root, &ClientCapabilities::default()).unwrap();
        let vault = Vault::construct_vault(&settings, &root).unwrap();
        (root.clone(), root.join("source.md"), vault)
    }

    #[test]
    fn indexed_reference_lookup_matches_linear_scan() {
        let (root, _, vault) = fixture("refindex");
        let index = vault.reference_index();
        let referenceables = vault.select_referenceable_nodes(None);
        let mut nonempty = 0;
        for referenceable in &referenceables {
            let linear = vault
                .select_references_for_referenceable(referenceable)
                .unwrap();
            let indexed = vault.select_references_for_referenceable_indexed(&index, referenceable);
            if !linear.is_empty() {
                nonempty += 1;
            }
            assert_eq!(indexed, linear, "{:?}", referenceable);
        }
        let _ = std::fs::remove_dir_all(&root);
        assert!(nonempty > 10, "fixture should exercise real matches");
    }

    #[test]
    fn bucketed_unresolved_matches_linear_scan() {
        let (root, path, vault) = fixture("diag");
        let key = |v: Vec<(&Path, &Reference)>| {
            v.into_iter()
                .map(|(p, r)| (PathBuf::from(p), r.clone()))
                .sorted_by_key(|(_, r)| (r.data().range.start.line, r.data().range.start.character))
                .collect_vec()
        };
        let fast = key(path_unresolved_references(&vault, &path).unwrap());
        let naive = key(naive_unresolved(&vault, &path));

        let _ = std::fs::remove_dir_all(&root);
        assert!(!naive.is_empty());
        assert_eq!(fast, naive);
    }
}
