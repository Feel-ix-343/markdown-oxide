//! Fuzzy matching (nucleo, as on `main`) and `sortText`.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Matcher, Utf32Str};
use rayon::prelude::*;

use crate::config::Case;

/// Above this many candidates, score in parallel.
const PAR_THRESHOLD: usize = 4096;

/// `main`'s `fuzzy_match`: nucleo `Pattern::match_list` semantics. Items that don't match are
/// dropped; the rest are sorted by score, best first, and equal scores by match string (`main`
/// e4861b55; a stable sort, so equal strings keep input order). An empty (or all-whitespace)
/// pattern keeps every item with score 0, so they come out sorted by match string.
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
        let mut all: Vec<(T, u32)> = items.into_iter().map(|item| (item, 0)).collect();
        all.sort_by(|(a, _), (b, _)| key(a).cmp(key(b)));
        return all;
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
    matched.sort_by(|(a, a_score), (b, b_score)| {
        b_score.cmp(a_score).then_with(|| key(a).cmp(key(b)))
    });
    matched
}

/// The nucleo pattern for `needle`, or None when it has no atoms (empty or all-whitespace
/// needle: every item matches with score 0, in input order).
pub(super) fn pattern(needle: &str, case: &Case) -> Option<Pattern> {
    let pattern = Pattern::parse(
        needle,
        match case {
            Case::Smart => CaseMatching::Smart,
            Case::Ignore => CaseMatching::Ignore,
            Case::Respect => CaseMatching::Respect,
        },
        Normalization::Smart,
    );
    (!pattern.atoms.is_empty()).then_some(pattern)
}

thread_local! {
    static MATCHER: RefCell<(Matcher, Vec<char>)> =
        RefCell::new((Matcher::new(nucleo_matcher::Config::DEFAULT), Vec::new()));
}

/// Run `f` with this thread's matcher and haystack buffer (scoring an ASCII haystack through
/// `Utf32Str::new(s, buf)` then allocates nothing).
pub(super) fn with_matcher<R>(f: impl FnOnce(&mut Matcher, &mut Vec<char>) -> R) -> R {
    MATCHER.with(|m| {
        let (matcher, buf) = &mut *m.borrow_mut();
        f(matcher, buf)
    })
}

/// The best `k` of a stream of `(score, match string, index)` entries, ordered as
/// `fuzzy_match` (score descending, then match string, then input order) followed by
/// `take(k)` would order them. Indices must be unique; they encode the input order.
pub(super) struct TopK<'a> {
    k: usize,
    /// Max-heap on (Reverse(score), match string, index): the top is the worst kept entry.
    heap: BinaryHeap<(Reverse<u32>, Cow<'a, str>, u64)>,
}

impl<'a> TopK<'a> {
    pub fn new(k: usize) -> TopK<'a> {
        TopK {
            k,
            heap: BinaryHeap::with_capacity(k + 1),
        }
    }

    /// True when an entry with this score could still enter (cheap pre-check).
    #[inline]
    pub fn wants(&self, score: u32) -> bool {
        self.heap.len() < self.k || self.heap.peek().is_some_and(|w| score >= w.0 .0)
    }

    /// True when the entry would be kept.
    #[inline]
    fn enters(&self, score: u32, s: &str, index: u64) -> bool {
        if self.heap.len() < self.k {
            return true;
        }
        self.heap
            .peek()
            .is_some_and(|w| (Reverse(score), s, index) < (Reverse(w.0 .0), w.1.as_ref(), w.2))
    }

    #[inline]
    fn insert(&mut self, entry: (Reverse<u32>, Cow<'a, str>, u64)) {
        if self.heap.len() >= self.k {
            self.heap.pop();
        }
        self.heap.push(entry);
    }

    #[inline]
    pub fn push(&mut self, score: u32, s: &'a str, index: u64) {
        if self.enters(score, s, index) {
            self.insert((Reverse(score), Cow::Borrowed(s), index));
        }
    }

    /// `push` for a match string built for this request (copied only when it is kept).
    #[inline]
    pub fn push_owned(&mut self, score: u32, s: &str, index: u64) {
        if self.enters(score, s, index) {
            self.insert((Reverse(score), Cow::Owned(s.to_string()), index));
        }
    }

    pub fn merge(mut self, other: TopK<'a>) -> TopK<'a> {
        for (Reverse(score), s, index) in other.heap {
            if self.enters(score, &s, index) {
                self.insert((Reverse(score), s, index));
            }
        }
        self
    }

    /// `(score, index)`, best first.
    pub fn into_sorted(self) -> Vec<(u32, u64)> {
        let mut v = self.heap.into_vec();
        v.sort_unstable();
        v.into_iter().map(|(Reverse(s), _, i)| (s, i)).collect()
    }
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

    /// TopK (any merge order) == stable sort by (score descending, match string) + take(k).
    #[test]
    fn top_k_equals_stable_sort_take() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..200 {
            let n = (rnd() % 300) as usize;
            let range = 1 + rnd() % if round % 2 == 0 { 4 } else { 1000 };
            let scores: Vec<u32> = (0..n).map(|_| (rnd() % range) as u32).collect();
            let names: Vec<String> = (0..n).map(|_| format!("n{}", rnd() % 5)).collect();
            let k = (rnd() % 25) as usize;
            let mut expect: Vec<(u32, u64)> = scores
                .iter()
                .enumerate()
                .map(|(i, s)| (*s, i as u64))
                .collect();
            expect.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| names[a.1 as usize].cmp(&names[b.1 as usize]))
            });
            expect.truncate(k);
            // split into chunks merged in a scrambled order
            let mut parts: Vec<TopK> = vec![];
            for (i, s) in scores.iter().enumerate() {
                if i % 37 == 0 {
                    parts.push(TopK::new(k));
                }
                let t = parts.last_mut().unwrap();
                if t.wants(*s) {
                    if i % 2 == 0 {
                        t.push(*s, &names[i], i as u64);
                    } else {
                        t.push_owned(*s, &names[i], i as u64);
                    }
                }
            }
            parts.reverse();
            let got = parts
                .into_iter()
                .fold(TopK::new(k), TopK::merge)
                .into_sorted();
            assert_eq!(got, expect, "round {round}");
        }
    }

    #[test]
    fn match_list_semantics() {
        let items = vec!["zzz", "abc", "aXbXc", "ab"];
        let m = fuzzy_match("abc", items.clone(), |s| s, &Case::Smart);
        assert_eq!(m[0].0, "abc");
        assert!(m.iter().all(|(s, _)| *s != "zzz" && *s != "ab"));
        let all = fuzzy_match("  ", items.clone(), |s| s, &Case::Smart);
        assert_eq!(
            all.iter().map(|x| x.0).collect::<Vec<_>>(),
            vec!["aXbXc", "ab", "abc", "zzz"]
        );
        // equal scores order by match string
        let tied = fuzzy_match("pu", vec!["Pushout", "Pullback"], |s| s, &Case::Smart);
        assert_eq!(tied[0].1, tied[1].1);
        assert_eq!(tied[0].0, "Pullback");
        // parallel path agrees with the serial one
        let many: Vec<String> = (0..10_000).map(|i| format!("note {i}")).collect();
        let m = fuzzy_match("note 9999", many, |s| s.as_str(), &Case::Smart);
        assert_eq!(m[0].0, "note 9999");
    }
}
