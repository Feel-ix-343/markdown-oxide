//! Unresolved-reference diagnostics (published by the server). Owner: features worker.
//!
//! Same output as `main` ("Unresolved Reference" / "Unresolved Reference used N times",
//! INFORMATION, source "markdown-oxide"), but built from per-file index lookups
//! (`query::unresolved_in_file` + `Vault::ref_text_count`) instead of a vault-wide scan.
use super::Ctx;
use std::path::Path;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity};

/// None when `unresolved_diagnostics` is off or the file is unknown.
pub fn diagnostics(ctx: &Ctx, path: &Path) -> Option<Vec<Diagnostic>> {
    if !ctx.settings.unresolved_diagnostics {
        return None;
    }
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let doc = vault.doc(file)?;
    let unresolved = crate::query::unresolved_in_file(vault, file);
    let diagnostic = |i: usize| {
        let reference = doc.references.get(i)?;
        Some(Diagnostic {
            range: reference.range,
            message: match vault.ref_text_count(reference.kind, &reference.text, file) {
                n if n > 1 => format!("Unresolved Reference used {} times", n),
                _ => "Unresolved Reference".to_string(),
            },
            source: Some("markdown-oxide".into()),
            severity: Some(DiagnosticSeverity::INFORMATION),
            ..Default::default()
        })
    };
    // Each count scans the posting list of the link's key: spread a large file's over rayon
    // threads (same order).
    if unresolved.len() >= crate::query::PAR_REFS_MIN / 4 {
        use rayon::prelude::*;
        return Some(unresolved.into_par_iter().filter_map(diagnostic).collect());
    }
    Some(unresolved.into_iter().filter_map(diagnostic).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;
    use tower_lsp::lsp_types::Position;

    #[test]
    fn unresolved_with_counts() {
        let mut tv = TestVault::new(&[
            ("a.md", "[[b]] [[nope]] [[gone#H]]\n"),
            ("b.md", "[[nope]]\n"),
        ]);
        let p = tv.path("a.md");
        let d = diagnostics(&tv.ctx(), &p).unwrap();
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].message, "Unresolved Reference used 2 times");
        assert_eq!(d[0].range.start, Position::new(0, 6));
        assert_eq!(d[1].message, "Unresolved Reference");
        assert_eq!(d[1].severity, Some(DiagnosticSeverity::INFORMATION));
        assert_eq!(d[1].source.as_deref(), Some("markdown-oxide"));
        tv.settings.unresolved_diagnostics = false;
        assert!(diagnostics(&tv.ctx(), &p).is_none());
    }
}
