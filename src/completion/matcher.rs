use std::ops::Deref;

use nucleo_matcher::{
    pattern::{self, Normalization},
    Matcher,
};
use tower_lsp::lsp_types::CompletionItem;

use crate::config::Case;

use super::{Completable, Completer};

pub trait Matchable {
    fn match_string(&self) -> &str;
}

struct NucleoMatchable<T: Matchable>(T);
impl<T: Matchable> Deref for NucleoMatchable<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T: Matchable> AsRef<str> for NucleoMatchable<T> {
    fn as_ref(&self) -> &str {
        self.match_string()
    }
}

pub struct OrderedCompletion<'a, C, T>
where
    C: Completer<'a>,
    T: Completable<'a, C>,
{
    completable: T,
    rank: String,
    __phantom: std::marker::PhantomData<&'a T>,
    __phantom2: std::marker::PhantomData<C>,
}

impl<'a, C: Completer<'a>, T: Completable<'a, C>> OrderedCompletion<'a, C, T> {
    pub fn new(completable: T, rank: String) -> Self {
        Self {
            completable,
            rank,
            __phantom: std::marker::PhantomData,
            __phantom2: std::marker::PhantomData,
        }
    }
}

impl<'a, C: Completer<'a>, T: Completable<'a, C>> Completable<'a, C>
    for OrderedCompletion<'a, C, T>
{
    fn completions(&self, completer: &C) -> Option<CompletionItem> {
        let completion = self.completable.completions(completer);

        completion.map(|completion| CompletionItem {
            sort_text: Some(self.rank.to_string()),
            ..completion
        })
    }
}

pub fn fuzzy_match_completions<'a, 'b, C: Completer<'a>, T: Matchable + Completable<'a, C>>(
    filter_text: &'b str,
    items: impl IntoIterator<Item = T>,
    case: &Case,
) -> Vec<OrderedCompletion<'a, C, T>> {
    let normal_fuzzy_match = fuzzy_match(filter_text, items, case);

    normal_fuzzy_match
        .into_iter()
        .map(|(item, score)| OrderedCompletion::new(item, score_sort_text(score)))
        .collect::<Vec<_>>()
}

/// `fuzzy_match_completions` for a wikilink query, where whitespace is part of the
/// note name rather than a separator between independent patterns.
///
/// nucleo splits `Q7 0` into the atoms `Q7` and `0` and matches each anywhere,
/// so `2025-01-14#Tuesday, 14 January 2025` matches `T1 0`. For a multi-word
/// query, keep only the matches in which every query word starts at a word
/// start of the candidate, in order ([`words_match`]). If none does (a typo,
/// say), fall back to the plain fuzzy matches. Single-word queries are
/// unchanged.
pub fn fuzzy_match_link_completions<'a, 'b, C: Completer<'a>, T: Matchable + Completable<'a, C>>(
    filter_text: &'b str,
    items: impl IntoIterator<Item = T>,
    case: &Case,
) -> Vec<OrderedCompletion<'a, C, T>> {
    let mut matches = fuzzy_match(filter_text, items, case);
    let words: Vec<&str> = filter_text.split_whitespace().collect();
    if words.len() > 1
        && matches
            .iter()
            .any(|(item, _)| words_match(&words, item.match_string(), case))
    {
        matches.retain(|(item, _)| words_match(&words, item.match_string(), case));
    }
    matches
        .into_iter()
        .map(|(item, score)| OrderedCompletion::new(item, score_sort_text(score)))
        .collect()
}

/// True when each of `words` is a prefix of `candidate` at a word start (the
/// start, a non-alphanumeric character, or an alphanumeric one after a
/// non-alphanumeric one), each
/// word starting after the previous one ended. Case follows `case`: smart
/// case is sensitive only for words containing an uppercase letter.
fn words_match(words: &[&str], candidate: &str, case: &Case) -> bool {
    let chars: Vec<char> = candidate.chars().collect();
    let mut from = 0;
    for word in words {
        let word: Vec<char> = word.chars().collect();
        let sensitive = match case {
            Case::Respect => true,
            Case::Ignore => false,
            Case::Smart => word.iter().any(|c| c.is_uppercase()),
        };
        let eq = |a: char, b: char| {
            if sensitive {
                a == b
            } else {
                a.to_lowercase().eq(b.to_lowercase())
            }
        };
        let found = (from..chars.len()).find(|&start| {
            let at_word_start = start == 0
                || !chars[start - 1].is_alphanumeric()
                || !chars[start].is_alphanumeric();
            at_word_start
                && chars.len() - start >= word.len()
                && word.iter().zip(&chars[start..]).all(|(&w, &c)| eq(w, c))
        });
        match found {
            Some(start) => from = start + word.len(),
            None => return false,
        }
    }
    true
}

/// LSP clients sort `sortText` ascending and lexically, while nucleo scores are
/// "higher is better". Invert and zero-pad the score so the best match sorts first
/// (a raw `"88"` would otherwise sort after `"76"`, and `"100"` before `"88"`).
fn score_sort_text(score: u32) -> String {
    format!("{:010}", u32::MAX - score)
}

pub fn fuzzy_match<T: Matchable>(
    filter_text: &str,
    items: impl IntoIterator<Item = T>,
    case: &Case,
) -> Vec<(T, u32)> {
    let items = items.into_iter().map(NucleoMatchable);

    let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
    let matches = pattern::Pattern::parse(
        filter_text,
        match case {
            Case::Smart => pattern::CaseMatching::Smart,
            Case::Ignore => pattern::CaseMatching::Ignore,
            Case::Respect => pattern::CaseMatching::Respect,
        },
        Normalization::Smart,
    )
    .match_list(items, &mut matcher);

    // Equal scores keep the input order, which comes from parallel iteration;
    // break ties by match string so the list is the same on every request.
    let mut matches: Vec<(T, u32)> = matches
        .into_iter()
        .map(|(item, score)| (item.0, score))
        .collect();
    matches.sort_by(|(a, a_score), (b, b_score)| {
        b_score
            .cmp(a_score)
            .then_with(|| a.match_string().cmp(b.match_string()))
    });
    matches
}

#[cfg(test)]
mod tests {
    use super::{score_sort_text, words_match};
    use crate::config::Case;

    #[test]
    fn query_words_match_at_word_starts_in_order() {
        let m = |q: &str, c: &str| {
            words_match(&q.split_whitespace().collect::<Vec<_>>(), c, &Case::Smart)
        };
        assert!(m("Q7 0", "Q7 0 Launch plan"));
        assert!(m("Q7 0", "Q7 01 Draft"));
        assert!(m("q7 lau", "Q7 0 Launch plan"));
        assert!(m("foo-bar baz", "foo-bar baz"));
        assert!(!m("Q7 0", "Q7 10 Retro"));
        assert!(!m("T1 0", "2025-01-14#Tuesday, 14 January 2025"));
        assert!(!m("0 Q7", "Q7 0 Launch plan"));
        assert!(!m("Q7 0", "q7 0 lower"));
    }

    #[test]
    fn higher_scores_sort_first() {
        let mut scores = vec![76u32, 88, 100, 9, 124];
        scores.sort_by_key(|s| score_sort_text(*s));
        assert_eq!(scores, vec![124, 100, 88, 76, 9]);
    }
}
