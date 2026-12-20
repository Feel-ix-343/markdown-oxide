//! Inline constructs: wikilinks, markdown links, tags, footnote references and definitions,
//! shortcut link references and block ids.
//!
//! The patterns are `main`'s (same regex semantics, including what may span lines), each run
//! once over the whole text with a linear-time regex engine. Results are byte spans; code
//! filtering and position conversion happen in `mod.rs`.

use std::collections::HashSet;
use std::ops::Range;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::model::RefKind;
use crate::text::memchr;

use super::block::{collapse_whitespace, RawLinkRefDef};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawRef {
    pub span: Range<usize>,
    pub kind: RefKind,
    pub text: String,
    pub file: String,
    pub infile: Option<String>,
    pub display: Option<String>,
}

#[cfg(test)]
pub(crate) static WIKI_LINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[\[(?<filepath>[^\[\]\|\#]+?)?(?<ending>\.md)?(\#(?<infileref>[^\[\]\|]+))?(\|(?<display>[^\[\]\|]+))?\]\]")
        .expect("wikilink regex")
});

/// main's markdown link pattern (#633). Two destination forms: `<...>` may contain spaces and
/// parentheses (#591); a bare destination allows only balanced parentheses, so `[]()`
/// followed by `)` stays an empty link (#289). Neither destination spans lines. The `<...>`
/// form captures under `a`-prefixed names.
static MD_LINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"\[(?<display>[^\[\]]*?)\]\(",
        r"(?:<(?<afilepath>(\.?\/)?[^\[\]\|\#<>\n]+?)?(?<aending>\.md)?(\#(?<ainfileref>[^\[\]\|<>\n]+?))?>",
        r"|(?<filepath>(\.?\/)?(?:[^\[\]\|\#<>()\n]|\([^\[\]\|\#<>()\n]*\))+?)?(?<ending>\.md)?",
        r"(\#(?<infileref>(?:[^\[\]\|<>()\n]|\([^\[\]\|<>()\n]*\))+?))?)",
        r"\)"
    ))
    .expect("md link regex")
});

static TAG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?:\A|\n|\s)(?<full>\#(?<tag>[\p{L}_/'"‘’“”-][\p{L}0-9_/'"‘’“”-]*))"#)
        .expect("tag regex")
});

#[cfg(test)]
pub(crate) static FOOTNOTE_REF_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?<start>\[?)(?<full>\[(?<index>\^[^\[\] ]+)\])(?<end>:?)")
        .expect("footnote regex")
});

static FOOTNOTE_DEF_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[(?<index>\^[^ \[\]]+)\]\:(?<text>.+)").expect("footnote def regex")
});

#[cfg(test)]
pub(crate) static LINK_REF_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"([^\[]|^)(?<full>\[(?<index>[^\^\[\]][^\[\]]*)\])([^\]\(\:]|$)")
        .expect("link ref regex")
});

#[cfg(test)]
pub(crate) static BLOCK_ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r".+ (\^(?<index>\w+))").expect("block id regex"));

static NON_MD_EXT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\.(png|jpe?g|gif|svg|bmp|webp|ico|tiff?|pdf|mp[34]|webm|mov|avi|mkv|flac|wav|ogg|mp3|aac|zip|tar|gz|bz2|xz|rar|7z|exe|dll|so|wasm|csv|xlsx?|docx?|pptx?|odt|ods|odp|epub|db|sqlite)$")
        .expect("extension regex")
});

/// True if `path` ends with a known non-markdown extension (attachments, media, documents,
/// archives), main's list since #633. Source-code and text extensions are not listed: dotted
/// note names like `meeting.log` or `notes.py` are common (#292).
pub fn has_non_markdown_extension(path: &str) -> bool {
    NON_MD_EXT_RE.is_match(path)
}

/// Wikilinks, with exactly the semantics of main's regex
/// `\[\[(?<filepath>[^\[\]\|\#]+?)?(?<ending>\.md)?(\#(?<infileref>[^\[\]\|]+))?(\|(?<display>[^\[\]\|]+))?\]\]`
/// (kept as `WIKI_LINK_RE` for the equivalence test), hand-written because capture
/// extraction dominated parse time.
pub(crate) fn wiki_links(text: &str, file_stem: &str, out: &mut Vec<RawRef>) {
    let b = text.as_bytes();
    let mut i = 0;
    while let Some(off) = find2(&b[i..], b'[', b'[') {
        let start = i + off;
        match wiki_at(text, start) {
            Some(m) => {
                if let Some(r) = link(
                    start..m.end,
                    [RefKind::WikiFile, RefKind::WikiHeading, RefKind::WikiBlock],
                    m.filepath,
                    m.has_md_ending,
                    m.infile,
                    m.display,
                    file_stem,
                ) {
                    out.push(r);
                }
                i = m.end;
            }
            None => i = start + 1,
        }
    }
}

/// Offset of the first `a b` byte pair in `hay`.
fn find2(hay: &[u8], a: u8, b: u8) -> Option<usize> {
    let mut from = 0;
    while let Some(p) = memchr(a, &hay[from..]) {
        let p = from + p;
        if hay.get(p + 1) == Some(&b) {
            return Some(p);
        }
        from = p + 1;
    }
    None
}

pub(crate) struct WikiMatch<'t> {
    pub end: usize,
    pub filepath: Option<&'t str>,
    pub has_md_ending: bool,
    pub infile: Option<&'t str>,
    pub display: Option<&'t str>,
}

/// Match a wikilink whose `[[` is at `start`.
pub(crate) fn wiki_at(text: &str, start: usize) -> Option<WikiMatch<'_>> {
    let b = text.as_bytes();
    let body_start = start + 2;
    // The body runs to the first `]`, must not contain `[`, and must be followed by `]]`.
    let rel = b[body_start..]
        .iter()
        .position(|&c| c == b'[' || c == b']')?;
    let close = body_start + rel;
    if b[close] != b']' || b.get(close + 1) != Some(&b']') {
        return None;
    }
    let body = &text[body_start..close];
    let (before, display) = match body.split_once('|') {
        Some((_, d)) if d.is_empty() || d.contains('|') => return None,
        Some((pre, d)) => (pre, Some(d)),
        None => (body, None),
    };
    let (fp, infile) = match before.split_once('#') {
        Some((_, inf)) if inf.is_empty() => return None,
        Some((fp, inf)) => (fp, Some(inf)),
        None => (before, None),
    };
    let (filepath, has_md_ending) = if fp.len() > 3 && fp.ends_with(".md") {
        (Some(&fp[..fp.len() - 3]), true)
    } else if fp.is_empty() {
        (None, false)
    } else {
        (Some(fp), false)
    };
    Some(WikiMatch {
        end: close + 2,
        filepath,
        has_md_ending,
        infile,
        display,
    })
}

pub(crate) fn md_links(text: &str, file_stem: &str, out: &mut Vec<RawRef>) {
    if !text.contains("](") {
        return;
    }
    for c in MD_LINK_RE.captures_iter(text) {
        let Some(full) = c.get(0) else { continue };
        let group = |name: &str, angle: &str| c.name(name).or_else(|| c.name(angle));
        if let Some(r) = link(
            full.range(),
            [RefKind::MdFile, RefKind::MdHeading, RefKind::MdBlock],
            group("filepath", "afilepath").map(|m| m.as_str()),
            group("ending", "aending").is_some(),
            group("infileref", "ainfileref").map(|m| m.as_str()),
            c.name("display").map(|m| m.as_str()),
            file_stem,
        ) {
            out.push(r);
        }
    }
}

/// `scheme:rest` with an RFC 3986 scheme of 2+ chars (so `C:/x` drive letters don't count)
/// and no space right after the colon (so a note called `Re: notes` still links).
fn has_uri_scheme(path: &str) -> bool {
    let Some((scheme, rest)) = path.split_once(':') else {
        return false;
    };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && rest.starts_with(|c: char| !c.is_whitespace())
}

/// main's `generic_link_constructor`.
fn link(
    span: Range<usize>,
    [file_kind, heading_kind, block_kind]: [RefKind; 3],
    file_path: Option<&str>,
    has_md_ending: bool,
    infile: Option<&str>,
    display: Option<&str>,
    file_stem: &str,
) -> Option<RawRef> {
    // `[[ note | Custom ]]`: whitespace around the parts is not part of the name (#418, as
    // main since #633). An all-blank file part is the current file.
    let file_path = file_path.map(str::trim).filter(|p| !p.is_empty());
    let infile = infile.map(str::trim);
    let display = display.map(str::trim);
    if let Some(path) = file_path {
        if path.starts_with("http://") || path.starts_with("https://") || path.starts_with("data:")
        {
            return None;
        }
        // Fix (#413): other URI schemes in markdown links (`tel:+1234`, `mailto:a@b.org`) are
        // not notes either; `main` reported them as unresolved.
        if file_kind == RefKind::MdFile && has_uri_scheme(path) {
            return None;
        }
        if !has_md_ending && has_non_markdown_extension(path) {
            return None;
        }
    }
    let file = match file_path {
        Some(p) => urlencoding::decode(p).map_or_else(|_| p.to_string(), |d| d.into_owned()),
        None => file_stem.to_string(),
    };
    let display = display.map(str::to_string);
    Some(match infile {
        None => RawRef {
            span,
            kind: file_kind,
            text: file.clone(),
            file,
            infile: None,
            display,
        },
        Some(raw_inf) => {
            let text = format!("{file}#{raw_inf}");
            // Markdown links percent-encode the anchor (`[t](a#Old%20Name)`, as Obsidian
            // writes them); decode it so it can match the heading. main left it encoded and
            // never resolved such links. Wikilinks are taken verbatim.
            let decoded;
            let inf = if file_kind == RefKind::MdFile {
                decoded = urlencoding::decode(raw_inf)
                    .map_or_else(|_| raw_inf.to_string(), |d| d.into_owned());
                decoded.as_str()
            } else {
                raw_inf
            };
            match inf.strip_prefix('^') {
                Some(id) => RawRef {
                    span,
                    kind: block_kind,
                    text,
                    file,
                    infile: Some(id.to_string()),
                    display,
                },
                None => RawRef {
                    span,
                    kind: heading_kind,
                    text,
                    file,
                    infile: Some(inf.to_string()),
                    display,
                },
            }
        }
    })
}

/// Body tags: `(span of #tag, tag name)`.
pub(crate) fn tags(text: &str) -> Vec<(Range<usize>, String)> {
    if !text.contains('#') {
        return Vec::new();
    }
    TAG_RE
        .captures_iter(text)
        .filter_map(|c| {
            let full = c.name("full")?;
            let tag = c.name("tag")?;
            tag.as_str()
                .chars()
                .any(char::is_alphabetic)
                .then(|| (full.range(), tag.as_str().to_string()))
        })
        .collect()
}

/// Footnote references `[^1]` (not definitions, not `[[^1]]`): `(span, "^1")`.
pub(crate) fn footnote_refs(text: &str) -> Vec<(Range<usize>, String)> {
    footnote_ref_matches(text)
        .into_iter()
        .filter(|m| !m.bracket_before && !m.colon_after)
        .map(|m| {
            (
                m.full.clone(),
                text[m.full.start + 1..m.full.end - 1].to_string(),
            )
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FootnoteRefMatch {
    /// `[^index]`.
    pub full: Range<usize>,
    pub bracket_before: bool,
    pub colon_after: bool,
}

/// All matches of main's `(?<start>\[?)(?<full>\[(?<index>\^[^\[\] ]+)\])(?<end>:?)`
/// (kept as `FOOTNOTE_REF_RE` for the equivalence test), unfiltered.
pub(crate) fn footnote_ref_matches(text: &str) -> Vec<FootnoteRefMatch> {
    let b = text.as_bytes();
    // `[^index]` at `k`: returns the end offset.
    let full_at = |k: usize| -> Option<usize> {
        if b.get(k) != Some(&b'[') || b.get(k + 1) != Some(&b'^') {
            return None;
        }
        let rel = b[k + 2..]
            .iter()
            .position(|&c| matches!(c, b'[' | b']' | b' '))?;
        (rel > 0 && b[k + 2 + rel] == b']').then_some(k + 2 + rel + 1)
    };
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = memchr(b'[', &b[i..]) {
        let k = i + off;
        let (full_start, bracket_before) = if b.get(k + 1) == Some(&b'[') {
            (k + 1, true)
        } else {
            (k, false)
        };
        match full_at(full_start) {
            Some(full_end) => {
                let colon_after = b.get(full_end) == Some(&b':');
                out.push(FootnoteRefMatch {
                    full: full_start..full_end,
                    bracket_before,
                    colon_after,
                });
                i = full_end + usize::from(colon_after);
            }
            None => i = k + 1,
        }
    }
    out
}

/// Footnote definitions `[^1]: text`: `(span to end of line, "^1", left-trimmed text)`.
pub(crate) fn footnote_defs(text: &str) -> Vec<(Range<usize>, String, String)> {
    if !text.contains("[^") {
        return Vec::new();
    }
    FOOTNOTE_DEF_RE
        .captures_iter(text)
        .filter_map(|c| {
            let full = c.get(0)?;
            let body = c.name("text")?.as_str();
            // `.` matches `\r`: keep CRLF line ends out of the range and the text.
            let cr = usize::from(body.ends_with('\r'));
            let body = &body[..body.len() - cr];
            Some((
                full.start()..full.end() - cr,
                c.name("index")?.as_str().to_string(),
                body.trim_start().to_string(),
            ))
        })
        .collect()
}

/// Block ids: the last ` ^id` on a line with text before it: `(span of ^id, id)`.
/// Same matches as main's `.+ (\^(?<index>\w+))` (kept as `BLOCK_ID_RE` for the
/// equivalence test): greedy `.+` picks the last ` ^\w` on the line.
pub(crate) fn block_ids(text: &str) -> Vec<(Range<usize>, String)> {
    static WORD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\w+").expect("word regex"));
    let b = text.as_bytes();
    let mut out = Vec::new();
    // Only lines holding a ` ^` can have a block id: jump from one `^` (memchr) to the next
    // and scan just the lines where one follows a space.
    let mut from = 0;
    while let Some(off) = text[from..].find('^') {
        let caret = from + off;
        if caret == 0 || b[caret - 1] != b' ' {
            from = caret + 1;
            continue;
        }
        let line_start = b[..caret]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |p| p + 1);
        let line_end = text[caret..].find('\n').map_or(b.len(), |p| caret + p);
        let line = &text[line_start..line_end];
        let mut search_end = line.len();
        while let Some(sp) = line[..search_end].rfind(" ^") {
            // `.+` needs at least one char before the space.
            if sp == 0 {
                break;
            }
            if let Some(m) = WORD_RE.find(&line[sp + 2..]) {
                let caret = line_start + sp + 1;
                out.push((caret..caret + 1 + m.end(), m.as_str().to_string()));
                break;
            }
            search_end = sp;
        }
        from = line_end + 1;
        if from >= b.len() {
            break;
        }
    }
    out
}

/// `full` spans (`[label]`) of all matches of main's (#535-widened) shortcut reference
/// pattern `([^\[]|^)(?<full>\[(?<index>[^\^\[\]][^\[\]]*)\])([^\]\(\:]|$)` (kept as
/// `LINK_REF_RE` for the equivalence test). The chars before and after are consumed, so
/// e.g. in `[a][b]` only `[a]` matches.
pub(crate) fn link_ref_matches(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    // End of the previous match: the char before the next `[` must start at or after it.
    let mut pos = 0;
    let mut i = 0;
    while let Some(off) = memchr(b'[', &b[i..]) {
        let k = i + off;
        i = k + 1;
        let lead_ok = if k == 0 {
            true
        } else {
            k > pos && b[k - 1] != b'['
        };
        if !lead_ok || matches!(b.get(k + 1), None | Some(b'^' | b'[' | b']')) {
            continue;
        }
        let Some(rel) = b[k + 1..].iter().position(|&c| c == b'[' || c == b']') else {
            continue;
        };
        let close = k + 1 + rel;
        if b[close] != b']' {
            continue;
        }
        let end = match text[close + 1..].chars().next() {
            None => close + 1,
            Some(']' | '(' | ':') => continue,
            Some(c) => close + 1 + c.len_utf8(),
        };
        out.push(k..close + 1);
        pos = end;
        i = end;
    }
    out
}

/// Normalize a link label for matching: case-insensitive, whitespace collapsed.
pub fn normalize_label(label: &str) -> String {
    collapse_whitespace(label).to_lowercase()
}

/// Shortcut link references `[label]` whose label has a definition in this file. The label
/// may wrap lines (no blank line); the definitions' own labels are not references.
pub(crate) fn link_refs(text: &str, defs: &[RawLinkRefDef]) -> Vec<(Range<usize>, String)> {
    if defs.is_empty() {
        return Vec::new();
    }
    let labels: HashSet<String> = defs.iter().map(|d| normalize_label(&d.label)).collect();
    let in_def = |pos: usize| {
        let idx = defs.partition_point(|d| d.span.start <= pos);
        idx > 0 && defs[idx - 1].span.contains(&pos)
    };
    let accept = |full: &Range<usize>| -> Option<String> {
        let index = &text[full.start + 1..full.end - 1];
        if in_def(full.start)
            || index.split('\n').skip(1).any(|l| l.trim().is_empty())
            || !labels.contains(&normalize_label(index))
        {
            return None;
        }
        Some(collapse_whitespace(index))
    };
    link_ref_matches(text)
        .into_iter()
        .filter_map(|full| {
            if let Some(label) = accept(&full) {
                return Some((full, label));
            }
            // Full reference link `[text][label]` whose text is not a label: the reference is
            // the second bracket. `main`'s regex (no spaces in a label) skipped a `[text]` with a
            // space and matched `[label]` (e.g. `[2-Category ref][2-category]`); the scan above
            // consumes the `[` after `[text]` like main's regex, so recover it here.
            let second = full_reference_label(text, full.end)?;
            accept(&second).map(|label| (second, label))
        })
        .collect()
}

/// The `[label]` that starts right at `start` (a `[`), if it is a bracket pair with no `[`
/// inside, a non-empty label not starting with `^`, and not followed by `]`, `(` or `:`.
fn full_reference_label(text: &str, start: usize) -> Option<Range<usize>> {
    let b = text.as_bytes();
    if b.get(start) != Some(&b'[') || matches!(b.get(start + 1), None | Some(b'^' | b'[' | b']')) {
        return None;
    }
    let rel = b[start + 1..]
        .iter()
        .position(|&c| c == b'[' || c == b']')?;
    let close = start + 1 + rel;
    if b[close] != b']' || matches!(b.get(close + 1), Some(b']' | b'(' | b':')) {
        return None;
    }
    Some(start..close + 1)
}
