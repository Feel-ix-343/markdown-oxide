//! Fuzzy matching (nucleo, as on `main`) and `sortText`.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Matcher, Utf32Str};
use rayon::prelude::*;

use crate::config::Case;

/// Above this many candidates, score in parallel.
const PAR_THRESHOLD: usize = 4096;

/// `main`'s `fuzzy_match`: nucleo `Pattern::match_list` semantics. Items that don't match are
/// dropped; the rest are sorted by score, best first (stable, so ties keep input order). An
/// empty (or all-whitespace) pattern keeps every item with score 0 in input order.
pub(super) fn fuzzy_match<T, F>(needle: &str, items: Vec<T>, key: F, case: &Case) -> Vec<(T, u32)>
where
    T: Send,
    F: Fn(&T) -> &str + Sync,
{
    let pattern = Pattern::parse(
        needle,
        match case {
            Case::Smart => CaseMatching::Smart,
            Case::Ignore => CaseMatching::Ignore,
            Case::Respect => CaseMatching::Respect,
        },
        Normalization::Smart,
    );
    if pattern.atoms.is_empty() {
        return items.into_iter().map(|item| (item, 0)).collect();
    }

    let mut matched: Vec<(T, u32)> = if items.len() > PAR_THRESHOLD {
        items
            .into_par_iter()
            .with_min_len(1024)
            .map_init(
                || (Matcher::new(nucleo_matcher::Config::DEFAULT), Vec::new()),
                |(matcher, buf), item| {
                    let score = pattern.score(Utf32Str::new(key(&item), buf), matcher)?;
                    Some((item, score))
                },
            )
            .flatten()
            .collect()
    } else {
        let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
        let mut buf = Vec::new();
        items
            .into_iter()
            .filter_map(|item| {
                let score = pattern.score(Utf32Str::new(key(&item), &mut buf), &mut matcher)?;
                Some((item, score))
            })
            .collect()
    };
    matched.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    matched
}

/// LSP clients sort `sortText` ascending and lexically, while nucleo scores are
/// "higher is better". Invert and zero-pad the score so the best match sorts first
/// (`main` used the raw score: `"88"` sorted after `"76"`, and `"100"` before `"88"`).
pub(super) fn score_sort_text(score: u32) -> String {
    format!("{:010}", u32::MAX - score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn higher_scores_sort_first() {
        let mut scores = vec![76u32, 88, 100, 9, 124];
        scores.sort_by_key(|s| score_sort_text(*s));
        assert_eq!(scores, vec![124, 100, 88, 76, 9]);
    }

    #[test]
    fn match_list_semantics() {
        let items = vec!["zzz", "abc", "aXbXc", "ab"];
        let m = fuzzy_match("abc", items.clone(), |s| s, &Case::Smart);
        assert_eq!(m[0].0, "abc");
        assert!(m.iter().all(|(s, _)| *s != "zzz" && *s != "ab"));
        let all = fuzzy_match("  ", items.clone(), |s| s, &Case::Smart);
        assert_eq!(all.iter().map(|x| x.0).collect::<Vec<_>>(), items);
        // parallel path agrees with the serial one
        let many: Vec<String> = (0..10_000).map(|i| format!("note {i}")).collect();
        let m = fuzzy_match("note 9999", many, |s| s.as_str(), &Case::Smart);
        assert_eq!(m[0].0, "note 9999");
    }
}
