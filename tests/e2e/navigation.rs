//! Navigation on the study vault: go-to-definition, hover, references,
//! document/workspace symbols, code lens, semantic tokens and inlay hints.
//!
//! The helpers at the top are shared with the other modules of the
//! `e2e_navigation` target (editing, commands, config).

#[allow(unused_imports)]
use crate::harness::*;
use regex::Regex;
use serde_json::{json, Value};
use std::time::Duration;
use tower_lsp::lsp_types::Url;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Vault-relative path of a `file://` URI.
pub fn rel_of(server: &Server, uri: &str) -> String {
    let path = Url::parse(uri).unwrap().to_file_path().unwrap();
    path.strip_prefix(server.root())
        .unwrap()
        .to_string_lossy()
        .to_string()
}

/// A position two characters into the first occurrence of `needle`
/// (inside the `[[`/`[` of a link).
pub fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

/// Bounded wait used only for negative checks ("nothing gets published"):
/// diagnostics are debounced by 300 ms, so 1.5 s is ample.
pub fn quiet_period(server: &Server) {
    let _ = server.try_response(i64::MAX, Duration::from_millis(1500));
}

/// Location of a file (definition/code-lens/symbol form): (0,0)-(0,1).
pub fn file_loc(rel: &str) -> (String, Value) {
    loc(rel, range(0, 0, 0, 1))
}

fn sort_locs(mut v: Vec<(String, Value)>) -> Vec<(String, Value)> {
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    v
}

/// Replace inline code spans by spaces (same char count) so that the link
/// oracle ignores them, like the server does.
fn blank_inline_code(line: &str) -> String {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"`[^`\n]+?`").unwrap());
    if !line.contains('`') {
        return line.to_string();
    }
    re.replace_all(line, |c: &regex::Captures| " ".repeat(c[0].chars().count()))
        .to_string()
}

fn char_col(line: &str, byte: usize) -> u32 {
    line[..byte].chars().count() as u32
}

/// Oracle: every wikilink / markdown link to the note `target` (vault path
/// without `.md`, e.g. "Functor" or "Limits/Pullback") anywhere in the vault,
/// including heading and block links, ignoring fenced (column-0 ```) code and
/// inline code. Wikilinks match on the file name case-insensitively, or on
/// the full folder path.
pub fn link_oracle(server: &Server, target: &str) -> Vec<(String, Value)> {
    let wiki = Regex::new(r"\[\[(?<f>[^\[\]\|#]+?)(?:\.md)?(?:#[^\[\]\|]+)?(?:\|[^\[\]\|]+)?\]\]")
        .unwrap();
    let md = Regex::new(r"\[[^\[\]]*?\]\(<?(?<f>[^\[\]\|#<>]+?)?(?:\.md)?(?:#[^\[\]\|<>]+?)?>?\)")
        .unwrap();
    let stem = target.rsplit('/').next().unwrap().to_lowercase();
    let mut out = vec![];
    for path in walk(server.root()) {
        let rel = path
            .strip_prefix(server.root())
            .unwrap()
            .to_string_lossy()
            .to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut in_fence = false;
        for (ln, line) in text.lines().enumerate() {
            if line.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            let line = blank_inline_code(line);
            for re in [&wiki, &md] {
                for c in re.captures_iter(&line) {
                    let Some(f) = c.name("f") else { continue };
                    let f = f.as_str();
                    let hit = if f.contains('/') {
                        f == target
                    } else {
                        f.to_lowercase() == stem
                    };
                    if hit {
                        let m = c.get(0).unwrap();
                        let (s, e) = (char_col(&line, m.start()), char_col(&line, m.end()));
                        out.push((rel.clone(), range(ln as u32, s, ln as u32, e)));
                    }
                }
            }
        }
    }
    sort_locs(out)
}

/// Oracle: frontmatter `tags: [...]` entries equal to `tag` or below it
/// (`tag/...`), as the server ranges them (the bare tag text, no `#`).
pub fn frontmatter_tag_oracle(server: &Server, tag: &str) -> Vec<(String, Value)> {
    let mut out = vec![];
    for path in walk(server.root()) {
        let rel = path
            .strip_prefix(server.root())
            .unwrap()
            .to_string_lossy()
            .to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.starts_with("---\n") {
            continue;
        }
        for (ln, line) in text.lines().enumerate().skip(1) {
            if line == "---" {
                break;
            }
            let Some(list) = line
                .strip_prefix("tags: [")
                .and_then(|l| l.strip_suffix(']'))
            else {
                continue;
            };
            let mut col = "tags: [".len() as u32;
            for item in list.split(", ") {
                if item == tag || item.starts_with(&format!("{tag}/")) {
                    let n = item.chars().count() as u32;
                    out.push((rel.clone(), range(ln as u32, col, ln as u32, col + n)));
                }
                col += item.chars().count() as u32 + 2;
            }
        }
    }
    sort_locs(out)
}

/// Splits a hover's markdown into (preview part, backlinks section).
pub fn split_hover(value: &str) -> (String, String) {
    let (preview, backlinks) = value.split_once(BACKLINKS_SEP).expect("hover layout");
    (preview.to_string(), backlinks.to_string())
}

/// Reference locations as (rel path, 0-based line) pairs, leaving out the
/// hovered reference at `(hovered_rel, hovered_range)`: rewrite/v2 does not
/// list the hovered link among its own backlinks (main did).
pub fn backlink_locs(
    refs: &[(String, Value)],
    hovered: Option<(&str, Value)>,
) -> Vec<(String, u32)> {
    let before = refs.len();
    let out: Vec<(String, u32)> = refs
        .iter()
        .filter(|(rel, r)| match &hovered {
            Some((hrel, hrange)) => !(rel.as_str() == *hrel && r == hrange),
            None => true,
        })
        .map(|(rel, r)| (rel.clone(), r["start"]["line"].as_u64().unwrap() as u32))
        .collect();
    if hovered.is_some() {
        assert_eq!(out.len() + 1, before, "hovered link is one of the refs");
    }
    out
}

/// Number of backlink items in a backlinks section; also checks the v2
/// grouping (each note appears in exactly one group).
pub fn count_backlinks(backlinks: &str) -> usize {
    let groups = parse_backlinks(backlinks);
    let mut notes: Vec<&String> = groups.iter().map(|(n, _)| n).collect();
    notes.sort();
    notes.dedup();
    assert_eq!(
        notes.len(),
        groups.len(),
        "a note is split over groups: {backlinks:?}"
    );
    groups.iter().map(|(_, items)| items.len()).sum()
}

/// The first `n` lines of `text`, each with its newline (hover preview form).
pub fn lines_from(text: &str, start: usize, n: usize) -> String {
    text.split_inclusive('\n').skip(start).take(n).collect()
}

fn text_of(server: &Server, rel: &str) -> String {
    server.vault.read(rel)
}

const MOC: &str = "MOCs/Category theory MOC.md";

// ---------------------------------------------------------------------------
// Go to definition
// ---------------------------------------------------------------------------

#[test]
fn goto_file_link_from_moc() {
    let mut s = Server::start("goto_file_moc");
    let moc = s.open(MOC);
    let res = s.definition(MOC, inside(&moc, "[[Functor]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Functor.md")]);
    // Literal cross-check of the wire format.
    assert_eq!(res[0]["range"], range(0, 0, 0, 1));
    assert!(res[0]["uri"].as_str().unwrap().ends_with("/Functor.md"));

    // Every link of the "Foundations" section resolves to its file.
    for name in [
        "Category",
        "Natural transformation",
        "Yoneda lemma",
        "Opposite category",
    ] {
        let res = s.definition(MOC, inside(&moc, &format!("[[{name}]]")));
        assert_eq!(
            locations(&s, &res),
            vec![file_loc(&format!("{name}.md"))],
            "{name}"
        );
    }
    // Links to other MOCs by folder path.
    let res = s.definition(MOC, inside(&moc, "[[MOCs/Study log MOC]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("MOCs/Study log MOC.md")]);
}

#[test]
fn goto_folder_path_link() {
    let mut s = Server::start("goto_folder");
    let moc = s.open(MOC);
    let res = s.definition(MOC, inside(&moc, "[[Limits/Pullback]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Limits/Pullback.md")]);
    // From inside the folder too: Pullback links [[Limits/Pushout]].
    let pb = s.open("Limits/Pullback.md");
    let res = s.definition("Limits/Pullback.md", inside(&pb, "[[Limits/Pushout]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Limits/Pushout.md")]);
    // A bare file name finds the note inside the folder: [[Product]].
    let res = s.definition("Limits/Pullback.md", inside(&pb, "[[Product]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Limits/Product.md")]);
}

#[test]
fn goto_heading_link() {
    let mut s = Server::start("goto_heading");
    let f = s.open("Functor.md");
    let adj = text_of(&s, "Adjoint functors.md");
    let res = s.definition("Functor.md", inside(&f, "[[Adjoint functors#Examples]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Adjoint functors.md", range_of(&adj, "## Examples"))]
    );
    assert_eq!(res[0]["range"], range(12, 0, 12, 11));
}

#[test]
fn goto_block_link() {
    let mut s = Server::start("goto_block");
    let moc = s.open(MOC);
    let f = text_of(&s, "Functor.md");
    let y = text_of(&s, "Yoneda lemma.md");
    let res = s.definition(MOC, inside(&moc, "![[Functor#^fdef]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "^fdef"))]
    );
    assert_eq!(res[0]["range"], range(6, 170, 6, 175));
    let res = s.definition(MOC, inside(&moc, "![[Yoneda lemma#^ystatement]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Yoneda lemma.md", range_of(&y, "^ystatement"))]
    );
}

#[test]
fn goto_is_case_insensitive() {
    let mut s = Server::start("goto_case");
    let text =
        "Lowercase [[functor]] and [[YONEDA LEMMA#definition]] and [[adjoint functors#^ADJDEF]].\n";
    s.open_with("Case.md", text);
    let y = text_of(&s, "Yoneda lemma.md");
    let adj = text_of(&s, "Adjoint functors.md");
    let res = s.definition("Case.md", inside(text, "[[functor]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Functor.md")]);
    let res = s.definition("Case.md", inside(text, "[[YONEDA LEMMA#definition]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Yoneda lemma.md", range_of(&y, "## Definition"))]
    );
    let res = s.definition("Case.md", inside(text, "[[adjoint functors#^ADJDEF]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Adjoint functors.md", range_of(&adj, "^adjdef"))]
    );
}

#[test]
fn goto_markdown_links() {
    let mut s = Server::start("goto_md");
    let text =
        "See [the properties](<Adjoint functors.md#Properties>), [adj](<Adjoint functors>), \
                [lim](Limit) and [pb](Limits/Pullback.md#Definition).\n";
    s.open_with("Md links.md", text);
    let adj = text_of(&s, "Adjoint functors.md");
    let pb = text_of(&s, "Limits/Pullback.md");
    let res = s.definition("Md links.md", inside(text, "[the properties]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Adjoint functors.md", range_of(&adj, "## Properties"))]
    );
    let res = s.definition("Md links.md", inside(text, "[adj]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Adjoint functors.md")]);
    let res = s.definition("Md links.md", inside(text, "[lim]"));
    assert_eq!(locations(&s, &res), vec![file_loc("Limit.md")]);
    let res = s.definition("Md links.md", inside(text, "[pb]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Limits/Pullback.md", range_of(&pb, "## Definition"))]
    );

    // Markdown links written by the vault itself: Curry–Howard–Lambek's
    // related list uses `[Cartesian closed category](<Cartesian closed category.md>)`.
    let ch = s.open("Curry–Howard–Lambek correspondence.md");
    let res = s.definition(
        "Curry–Howard–Lambek correspondence.md",
        inside(
            &ch,
            "[Cartesian closed category](<Cartesian closed category.md>)",
        ),
    );
    assert_eq!(
        locations(&s, &res),
        vec![file_loc("Cartesian closed category.md")]
    );
}

#[test]
fn goto_footnote() {
    let mut s = Server::start("goto_footnote");
    let f = s.open("Functor.md");
    let def_line = f.lines().position(|l| l.starts_with("[^cat]:")).unwrap();
    let def_len = f.lines().nth(def_line).unwrap().chars().count() as u32;
    let res = s.definition("Functor.md", inside(&f, "[^cat]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc(
            "Functor.md",
            range(def_line as u32, 0, def_line as u32, def_len)
        )]
    );
    assert_eq!(res[0]["range"], range(27, 0, 27, 99));
}

#[test]
fn goto_heading_slug_form() {
    let mut s = Server::start("goto_slug");
    let text = "Slugged: [[Functor#Covariant-vs.-contravariant]] and [[Yoneda lemma#Why-does-it-matter?]]\n";
    s.open_with("Slug.md", text);
    let f = text_of(&s, "Functor.md");
    let y = text_of(&s, "Yoneda lemma.md");
    let res = s.definition("Slug.md", inside(text, "[[Functor#"));
    assert_eq!(
        locations(&s, &res),
        vec![loc(
            "Functor.md",
            range_of(&f, "## Covariant vs. contravariant")
        )]
    );
    let res = s.definition("Slug.md", inside(text, "[[Yoneda lemma#"));
    assert_eq!(
        locations(&s, &res),
        vec![loc(
            "Yoneda lemma.md",
            range_of(&y, "## Why does it matter?")
        )]
    );
}

#[test]
fn goto_daily_note_links() {
    let mut s = Server::start("goto_daily");
    let d = s.open("2025-01-11.md");
    let res = s.definition("2025-01-11.md", inside(&d, "[[2025-01-10]]"));
    assert_eq!(locations(&s, &res), vec![file_loc("2025-01-10.md")]);
    // Markdown-style prev/next links in every fourth daily note.
    let d = s.open("2025-01-09.md");
    let res = s.definition("2025-01-09.md", inside(&d, "[tomorrow](2025-01-10)"));
    assert_eq!(locations(&s, &res), vec![file_loc("2025-01-10.md")]);
}

#[test]
fn goto_unresolved_is_empty() {
    let mut s = Server::start("goto_unresolved");
    let d = s.open("2025-01-11.md");
    assert_eq!(
        s.definition("2025-01-11.md", inside(&d, "[[Homotopy type theory]]")),
        json!([])
    );
    let d = s.open("2025-01-06.md");
    assert_eq!(
        s.definition("2025-01-06.md", inside(&d, "[[2025-01-05]]")),
        json!([])
    );
    // An unresolved heading of an existing file is unresolved too.
    s.open_with("Missing heading.md", "[[Functor#No such heading]]\n");
    assert_eq!(s.definition("Missing heading.md", (0, 3)), json!([]));
    // Not on a link at all: null.
    assert_eq!(s.definition("2025-01-11.md", (4, 3)), Value::Null);
}

// ---------------------------------------------------------------------------
// Exercise log: 12k lines, indexing cap at 10,000 lines (#480/#490)
// ---------------------------------------------------------------------------

fn exercise_log_with(s: &Server, edits: &[(usize, &str)]) -> String {
    let text = text_of(s, "Exercise log.md");
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    for (i, l) in edits {
        lines[*i] = l.to_string();
    }
    lines.join("\n")
}

#[test]
fn exercise_log_links_before_the_cap_work() {
    let mut s = Server::start("exlog_before");
    assert_eq!(text_of(&s, "Exercise log.md").lines().count(), 12_005);
    // Line 9,999 (0-based) is the last indexed line.
    let text = exercise_log_with(
        &s,
        &[
            (20, "- Early link to [[Monad]]"),
            (9_999, "- Boundary check of [[Functor#^flaws]]"),
        ],
    );
    s.open_with("Exercise log.md", &text);
    let f = text_of(&s, "Functor.md");
    let res = s.definition("Exercise log.md", (20, 19));
    assert_eq!(locations(&s, &res), vec![file_loc("Monad.md")]);
    let res = s.definition("Exercise log.md", (9_999, 23));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "^flaws"))]
    );
    // And the link shows up in the block's references.
    let refs = s.references("Functor.md", pos_of(&f, "^flaws"));
    assert!(locations(&s, &refs).contains(&loc("Exercise log.md", range(9_999, 20, 9_999, 38))));
}

// Fixed by the ported perf/large-file-indexing commits (a6ae60b9).
#[test]
fn exercise_log_links_after_line_10000_resolve() {
    let mut s = Server::start("exlog_after");
    let ex = s.open("Exercise log.md");
    let pos = inside(&ex, "[[Kan extension]]");
    assert!(pos.0 > 10_000, "fixture: late link at line {}", pos.0);
    let res = s.definition("Exercise log.md", pos);
    assert_eq!(locations(&s, &res), vec![file_loc("Kan extension.md")]);
    // The block id after the cap is referenceable as well.
    s.open_with("Late.md", "[[Exercise log#^latecheck]]\n");
    let res = s.definition("Late.md", (0, 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Exercise log.md", range_of(&ex, "^latecheck"))]
    );
}

// ---------------------------------------------------------------------------
// Hover
// ---------------------------------------------------------------------------

#[test]
fn hover_file_preview_and_backlinks() {
    let mut s = Server::start("hover_file");
    let moc = s.open(MOC);
    let f = text_of(&s, "Functor.md");
    let h = s.hover(MOC, inside(&moc, "[[Functor]]"));
    assert_eq!(h["contents"]["kind"], "markdown");
    let value = h["contents"]["value"].as_str().unwrap();
    let (preview, backlinks) = split_hover(value);
    assert_eq!(
        preview,
        format!("`File Preview:`\n\n{}", lines_from(&f, 0, 14))
    );
    // 26 references exist; the hover leaves out the hovered one and lists
    // the 20 newest of the other 25, grouped by note, oldest note first
    // (rewrite/v2 order; main listed 20 flat rows newest first).
    let refs = link_oracle(&s, "Functor");
    assert_eq!(refs.len(), 26);
    let locs = backlink_locs(&refs, Some((MOC, range_of(&moc, "[[Functor]]"))));
    assert_eq!(backlinks, expected_backlinks(s.root(), &locs));
    assert_eq!(count_backlinks(&backlinks), 20);
}

#[test]
fn hover_heading_exact() {
    let mut s = Server::start("hover_heading");
    let f = s.open("Functor.md");
    let adj = text_of(&s, "Adjoint functors.md");
    let h = s.hover("Functor.md", inside(&f, "[[Adjoint functors#Examples]]"));
    let (preview, backlinks) = split_hover(h["contents"]["value"].as_str().unwrap());
    let heading_line = pos_of(&adj, "## Examples").0 as usize;
    assert_eq!(
        preview,
        format!(
            "`Heading Preview:`\n\n{}",
            lines_from(&adj, heading_line, 11)
        )
    );
    assert!(preview.starts_with("`Heading Preview:`\n\n## Examples\n\n- Free group"));
    let refs = sort_locs(occurrences(&s, &["[[Adjoint functors#Examples]]"]));
    assert_eq!(refs.len(), 2);
    // The hovered link (in Functor.md) is left out: the other one remains.
    let locs = backlink_locs(
        &refs,
        Some(("Functor.md", range_of(&f, "[[Adjoint functors#Examples]]"))),
    );
    assert_eq!(backlinks, expected_backlinks(s.root(), &locs));
    assert_eq!(count_backlinks(&backlinks), 1);
}

#[test]
fn hover_block_exact() {
    let mut s = Server::start("hover_block");
    let moc = s.open(MOC);
    let f = text_of(&s, "Functor.md");
    let h = s.hover(MOC, inside(&moc, "![[Functor#^fdef]]"));
    // The MOC embed is the only link to ^fdef and it is the hovered one, so
    // rewrite/v2 lists no backlinks (main listed the hovered link itself).
    assert_eq!(
        occurrences(&s, &["#^fdef]]"]),
        vec![loc(MOC, range_of(&moc, "#^fdef]]"))]
    );
    let expected = format!(
        "`Block Preview:`\n\n{}{BACKLINKS_SEP}No Backlinks",
        lines_from(&f, 6, 1)
    );
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": expected}})
    );
}

#[test]
fn hover_footnote_exact() {
    let mut s = Server::start("hover_footnote");
    let f = s.open("Functor.md");
    let h = s.hover("Functor.md", inside(&f, "[^cat]"));
    let expected = "`Footnote Preview:`\n\n[^cat]: Cat itself is large, so it is not one of its own objects. \
                    See [[Mac Lane I.7 Foundations]].\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks";
    // `[^cat]` is used once, by the hovered reference itself, which rewrite/v2
    // leaves out of the backlinks (main listed it).
    assert_eq!(f.matches("[^cat]").count(), 2, "one use + the definition");
    assert_eq!(h["contents"]["value"], json!(expected));
}

#[test]
fn hover_tag_is_null() {
    let mut s = Server::start("hover_tag");
    let d = s.open("2025-01-11.md");
    assert_eq!(s.hover("2025-01-11.md", inside(&d, "#review")), Value::Null);
    // Frontmatter tag.
    assert_eq!(s.hover("2025-01-11.md", inside(&d, "daily")), Value::Null);
    // Plain text: null as well. (Line 4 is the H1 heading, which hover
    // previews; "Previous:" on line 6 is plain text.)
    assert_eq!(s.hover("2025-01-11.md", (6, 4)), Value::Null);
}

// ---------------------------------------------------------------------------
// References
// ---------------------------------------------------------------------------

#[test]
fn references_to_file_match_oracle() {
    let mut s = Server::start("refs_file");
    let f = s.open("Functor.md");
    let expected = link_oracle(&s, "Functor");
    assert_eq!(expected.len(), 26);
    // Includes heading and block links, aliased links and the MOC embed.
    assert!(expected.contains(&loc(MOC, range(40, 1, 40, 18))));
    assert!(expected.contains(&loc("Natural transformation.md", range(6, 55, 6, 75))));

    // Cursor on a plain line of Functor.md: the file itself.
    let blank = (f.lines().position(|l| l.is_empty()).unwrap()) as u32;
    let res = s.references("Functor.md", (blank, 0));
    assert_eq!(locations(&s, &res), expected);

    // Cursor on a link to Functor elsewhere: same answer.
    let moc = s.open(MOC);
    let res = s.references(MOC, inside(&moc, "[[Functor]]"));
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn references_to_folder_note_match_oracle() {
    let mut s = Server::start("refs_folder");
    let pb = s.open("Limits/Pullback.md");
    let expected = link_oracle(&s, "Limits/Pullback");
    assert!(expected.len() >= 5, "{expected:?}");
    let res = s.references("Limits/Pullback.md", (pos_of(&pb, "# Pullback").0 + 1, 0));
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn references_to_heading() {
    let mut s = Server::start("refs_heading");
    let c = s.open("Category.md");
    let expected = sort_locs(occurrences(&s, &["[[Category#Definition]]"]));
    assert!(!expected.is_empty());
    let res = s.references("Category.md", pos_of(&c, "## Definition"));
    assert_eq!(locations(&s, &res), expected);

    let f = s.open("Functor.md");
    let res = s.references("Functor.md", pos_of(&f, "## Examples"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("2025-01-20.md", range(11, 21, 11, 41))]
    );
}

#[test]
fn references_to_block() {
    let mut s = Server::start("refs_block");
    let f = s.open("Functor.md");
    let expected = sort_locs(occurrences(&s, &["[[Functor#^flaws]]"]));
    assert_eq!(expected.len(), 13);
    let res = s.references("Functor.md", inside(&f, "^flaws"));
    assert_eq!(locations(&s, &res), expected);
    // From a link to the block.
    let d = s.open("2025-01-09.md");
    let res = s.references("2025-01-09.md", inside(&d, "[[Functor#^flaws]]"));
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn references_to_tag_include_subtags() {
    let mut s = Server::start("refs_tag");
    let text = "Parent tag #ct here.\n";
    s.open_with("Tags.md", text);
    let mut expected = frontmatter_tag_oracle(&s, "ct");
    assert_eq!(expected.len(), 99);
    expected.push(loc("Tags.md", range_of(text, "#ct")));
    let res = s.references("Tags.md", inside(text, "#ct"));
    assert_eq!(locations(&s, &res), sort_locs(expected));

    // From a frontmatter tag: exactly that tag and its subtags.
    let f = s.open("Functor.md");
    let expected = frontmatter_tag_oracle(&s, "ct/basics");
    assert_eq!(expected.len(), 41);
    let res = s.references("Functor.md", inside(&f, "ct/basics"));
    assert_eq!(locations(&s, &res), expected);

    // Body tags: #review appears once in every daily note.
    let d = s.open("2025-01-11.md");
    let expected = sort_locs(occurrences(&s, &["#review"]));
    assert_eq!(expected.len(), 100);
    let res = s.references("2025-01-11.md", inside(&d, "#review"));
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn references_to_footnote() {
    let mut s = Server::start("refs_footnote");
    let f = s.open("Functor.md");
    let def = pos_of(&f, "[^cat]:");
    let res = s.references("Functor.md", (def.0, 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "[^cat]"))]
    );
    assert_eq!(res[0]["range"], range(25, 124, 25, 130));
    // From the footnote reference itself.
    let res = s.references("Functor.md", inside(&f, "[^cat]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "[^cat]"))]
    );
}

#[test]
fn references_to_unresolved_link() {
    let mut s = Server::start("refs_unresolved");
    let d = s.open("2025-01-11.md");
    let expected = sort_locs(occurrences(
        &s,
        &[
            "[[Homotopy type theory]]",
            "[Homotopy type theory](<Homotopy type theory.md>)",
        ],
    ));
    assert_eq!(expected.len(), 12);
    let res = s.references("2025-01-11.md", inside(&d, "[[Homotopy type theory]]"));
    assert_eq!(locations(&s, &res), expected);
}

// ---------------------------------------------------------------------------
// Symbols
// ---------------------------------------------------------------------------

fn sym(name: &str, r: Value, children: Option<Vec<Value>>) -> Value {
    let mut v = json!({"name": name, "kind": 23, "range": r, "selectionRange": r});
    if let Some(c) = children {
        v["children"] = json!(c);
    }
    v
}

#[test]
fn document_symbols_functor_tree() {
    let mut s = Server::start("docsym");
    let f = s.open("Functor.md");
    let h2 = |name: &str| sym(name, range_of(&f, &format!("## {name}")), None);
    let expected = json!([sym(
        "Functor",
        range_of(&f, "# Functor"),
        Some(vec![
            h2("Definition"),
            h2("Examples"),
            h2("Covariant vs. contravariant"),
            h2("Composition"),
            h2("Related")
        ]),
    )]);
    assert_eq!(s.document_symbols("Functor.md"), expected);
    // Literal cross-check.
    assert_eq!(expected[0]["range"], range(4, 0, 4, 9));
    assert_eq!(expected[0]["children"][2]["range"], range(19, 0, 19, 30));
}

#[test]
fn document_symbols_nested_levels() {
    let mut s = Server::start("docsym_nested");
    let text = "# A\n\n## B\n\n### C\n\n## D\n\n# E\n";
    s.open_with("Nested.md", text);
    let r = |n: &str| range_of(text, n);
    let expected = json!([
        sym(
            "A",
            r("# A"),
            Some(vec![
                sym("B", r("## B"), Some(vec![sym("C", r("### C"), None)])),
                sym("D", r("## D"), None)
            ])
        ),
        sym("E", r("# E"), None),
    ]);
    assert_eq!(s.document_symbols("Nested.md"), expected);
    // A note without headings: null.
    s.open_with("Flat.md", "no headings here\n");
    assert_eq!(s.document_symbols("Flat.md"), Value::Null);
}

fn ws_entry(s: &Server, v: &Value) -> (String, u64, String, Value) {
    (
        v["name"].as_str().unwrap().to_string(),
        v["kind"].as_u64().unwrap(),
        rel_of(s, v["location"]["uri"].as_str().unwrap()),
        v["location"]["range"].clone(),
    )
}

#[test]
fn workspace_symbols_query_aliases_and_tags() {
    let mut s = Server::start("wssym");
    let f = text_of(&s, "Functor.md");
    let res = s.workspace_symbols("functors");
    let entries: Vec<_> = res.iter().map(|v| ws_entry(&s, v)).collect();
    // Alias symbols point at the file.
    assert!(
        entries.contains(&("functors".into(), 1, "Functor.md".into(), range(0, 0, 0, 1))),
        "{entries:?}"
    );
    assert!(entries.contains(&(
        "Full and faithful functors".into(),
        1,
        "Full and faithful functors.md".into(),
        range(0, 0, 0, 1)
    )));
    // Heading symbols are KEY (20) named file#heading.
    let res = s.workspace_symbols("Covariant vs");
    let entries: Vec<_> = res.iter().map(|v| ws_entry(&s, v)).collect();
    assert!(entries.contains(&(
        "Functor#Covariant vs. contravariant".into(),
        20,
        "Functor.md".into(),
        range_of(&f, "## Covariant vs. contravariant")
    )));
    let res = s.workspace_symbols("covariant functor");
    let entries: Vec<_> = res.iter().map(|v| ws_entry(&s, v)).collect();
    assert!(entries.contains(&(
        "covariant functor".into(),
        1,
        "Functor.md".into(),
        range(0, 0, 0, 1)
    )));
    // Block symbols: file#^id.
    let res = s.workspace_symbols("Functor#^fdef");
    let entries: Vec<_> = res.iter().map(|v| ws_entry(&s, v)).collect();
    assert!(entries.contains(&(
        "Functor#^fdef".into(),
        20,
        "Functor.md".into(),
        range_of(&f, "^fdef")
    )));
    // Tags are CONSTANT (14), one per occurrence.
    let res = s.workspace_symbols("#ct/basics");
    let mut tags: Vec<_> = res
        .iter()
        .map(|v| ws_entry(&s, v))
        .filter(|e| e.0 == "#ct/basics")
        .map(|e| {
            assert_eq!(e.1, 14);
            (e.2, e.3)
        })
        .collect();
    tags.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    assert_eq!(tags, frontmatter_tag_oracle(&s, "ct/basics"));
    // No match: empty.
    assert!(s.workspace_symbols("zzqqxxj").is_empty());
}

const STABLE_SYMBOLS: usize = 1585;

#[test]
fn workspace_symbols_empty_query_returns_everything() {
    let mut s = Server::start("wssym_all");
    let all = s.workspace_symbols("");
    let blank = s.workspace_symbols("   ");
    assert_eq!(blank.len(), all.len());
    let entries: Vec<_> = all.iter().map(|v| ws_entry(&s, v)).collect();
    // One FILE symbol per note named by its vault path.
    let mut files: Vec<String> = entries
        .iter()
        .filter(|e| e.1 == 1 && e.2.trim_end_matches(".md") == e.0)
        .map(|e| e.2.clone())
        .collect();
    files.sort();
    let mut expected: Vec<String> = walk(s.root())
        .iter()
        .map(|p| {
            p.strip_prefix(s.root())
                .unwrap()
                .to_string_lossy()
                .to_string()
        })
        .collect();
    expected.sort();
    assert_eq!(expected.len(), 208);
    assert_eq!(files, expected);
    // Exact total, leaving out the two notes whose symbols depend on known
    // bugs: Code snippets.md (headings parsed inside a ~~~ fence; #471/#487)
    // and the 12k-line Exercise log.md (10k-line cap; #480/#490). Those are
    // covered by their own tests, so this count stays valid when the fixes land.
    let stable = entries
        .iter()
        .filter(|e| e.2 != "Code snippets.md" && e.2 != "Exercise log.md")
        .count();
    assert_eq!(stable, STABLE_SYMBOLS);
    for e in [
        (
            "categories".to_string(),
            1,
            "Category.md".to_string(),
            range(0, 0, 0, 1),
        ),
        (
            "Limits/Pullback#^pbdef".to_string(),
            20,
            "Limits/Pullback.md".to_string(),
            range(6, 167, 6, 173),
        ),
        (
            "^cat".to_string(),
            20,
            "Functor.md".to_string(),
            range(27, 0, 27, 99),
        ),
    ] {
        assert!(entries.contains(&e), "missing {e:?}");
    }
}

// ---------------------------------------------------------------------------
// Code lens
// ---------------------------------------------------------------------------

#[test]
fn code_lens_functor_exact() {
    let mut s = Server::start("lens");
    let f = s.open("Functor.md");
    let lenses = s.code_lens("Functor.md");
    let uri = s.uri("Functor.md");
    let expected: Vec<(&str, Value, Vec<(String, Value)>)> = vec![
        (
            "26 references to file ",
            range(0, 0, 0, 1),
            link_oracle(&s, "Functor"),
        ),
        (
            "1 reference",
            range_of(&f, "## Definition"),
            sort_locs(occurrences(&s, &["[[Functor#Definition]]"])),
        ),
        (
            "1 reference",
            range_of(&f, "## Examples"),
            sort_locs(occurrences(&s, &["[[Functor#Examples]]"])),
        ),
        (
            "1 reference",
            range_of(&f, "^fdef"),
            sort_locs(occurrences(&s, &["[[Functor#^fdef]]"])),
        ),
        (
            "13 references",
            range_of(&f, "^flaws"),
            sort_locs(occurrences(&s, &["[[Functor#^flaws]]"])),
        ),
        (
            "41 references",
            range_of(&f, "ct/basics"),
            frontmatter_tag_oracle(&s, "ct/basics"),
        ),
        (
            "1 reference",
            range(27, 0, 27, 99),
            vec![loc("Functor.md", range_of(&f, "[^cat]"))],
        ),
    ];
    assert_eq!(lenses.len(), expected.len(), "{lenses:#?}");
    for (lens, (title, r, locs)) in lenses.iter().zip(expected) {
        assert_eq!(lens["range"], r, "{title}");
        assert_eq!(lens["command"]["title"], json!(title));
        assert_eq!(lens["command"]["command"], "moxide.findReferences");
        let arg = &lens["command"]["arguments"][0];
        assert_eq!(arg["uri"], json!(uri));
        assert_eq!(arg["position"], r["start"]);
        assert_eq!(locations(&s, &arg["locations"]), locs, "{title}");
        assert!(lens.get("data").map_or(true, |d| d.is_null()));
    }
}

#[test]
fn code_lens_single_file_reference_title() {
    let mut s = Server::start("lens_single");
    // Limits MOC has exactly one backlink (from the Category theory MOC).
    let rel = "MOCs/Limits MOC.md";
    s.open(rel);
    let expected = link_oracle(&s, "MOCs/Limits MOC");
    assert_eq!(
        expected.len(),
        1,
        "fixture: Limits MOC should have one backlink"
    );
    assert_eq!(expected[0].0, "MOCs/Category theory MOC.md");
    let lenses = s.code_lens(rel);
    let file_lens = lenses
        .iter()
        .find(|l| l["range"] == range(0, 0, 0, 1))
        .expect("file lens");
    // Singular title has no trailing space, unlike "N references to file ".
    assert_eq!(file_lens["command"]["title"], json!("1 reference to file"));
    assert_eq!(
        locations(&s, &file_lens["command"]["arguments"][0]["locations"]),
        expected
    );
}

// ---------------------------------------------------------------------------
// Semantic tokens
// ---------------------------------------------------------------------------

const TOKENS_NOTE: &str = "---\ntags: [ct/basics]\n---\n# Scratch\n\nSee [[Functor]] and [[Nowhere]] #ct/basics\n[[Functor#Definition]] [x](Monad)\n";

/// Expected relative token data for `(needle, occurrence, type)` in order.
fn token_data(text: &str, toks: &[(&str, usize, u32)]) -> Vec<u32> {
    let mut out = vec![];
    let (mut pl, mut pc) = (0u32, 0u32);
    for (needle, nth, ty) in toks {
        let (l, c) = pos_of_nth(text, needle, *nth);
        let dl = l - pl;
        let dc = if dl == 0 { c - pc } else { c };
        out.extend([dl, dc, needle.chars().count() as u32, *ty, 0]);
        (pl, pc) = (l, c);
    }
    out
}

#[test]
fn semantic_tokens_exact() {
    let mut s = Server::start("tokens");
    s.open_with("Scratch.md", TOKENS_NOTE);
    let expected = token_data(
        TOKENS_NOTE,
        &[
            ("ct/basics", 0, 0),
            ("[[Functor]]", 0, 0),
            ("[[Nowhere]]", 0, 1),
            ("#ct/basics", 0, 0),
            ("[[Functor#Definition]]", 0, 0),
            ("[x](Monad)", 0, 0),
        ],
    );
    assert_eq!(
        expected,
        vec![
            1, 7, 9, 0, 0, 4, 4, 11, 0, 0, 0, 16, 11, 1, 0, 0, 12, 10, 0, 0, 1, 0, 22, 0, 0, 0, 23,
            10, 0, 0
        ]
    );
    assert_eq!(s.semantic_tokens("Scratch.md"), json!({"data": expected}));
}

#[test]
fn semantic_tokens_refresh_after_edits() {
    let mut s = Server::start("tokens_refresh");
    s.open_with("Scratch.md", TOKENS_NOTE);
    s.wait_diagnostics("Scratch.md", "initial", |d| d.len() == 1);
    let before = s.semantic_refreshes();
    assert!(before >= 1, "a refresh follows didOpen");
    // Resolve the dangling link by editing it: one more refresh, new tokens.
    let edited = TOKENS_NOTE.replace("[[Nowhere]]", "[[Monad]]  ");
    let seq = s.diagnostics_seq();
    s.change("Scratch.md", &edited);
    s.wait_diagnostics_after(seq);
    assert!(s.semantic_refreshes() > before);
    let data = s.semantic_tokens("Scratch.md")["data"].clone();
    let types: Vec<u64> = data
        .as_array()
        .unwrap()
        .chunks(5)
        .map(|c| c[3].as_u64().unwrap())
        .collect();
    assert_eq!(types, vec![0, 0, 0, 0, 0, 0]);
    assert_eq!(
        data.as_array().unwrap()[12],
        json!(9),
        "[[Monad]] is 9 chars"
    );
}

// ---------------------------------------------------------------------------
// Inlay hints (block transclusion)
// ---------------------------------------------------------------------------

#[test]
fn inlay_hints_for_moc_embeds() {
    let mut s = Server::start("inlay");
    let moc = s.open(MOC);
    let f = text_of(&s, "Functor.md");
    let y = text_of(&s, "Yoneda lemma.md");
    let block_text = |text: &str, id: &str| {
        let line = text.lines().find(|l| l.ends_with(id)).unwrap();
        line.strip_suffix(id).unwrap().trim().to_string()
    };
    let end_of = |needle: &str| {
        let (l, c) = pos_of(&moc, needle);
        position(l, c + needle.chars().count() as u32)
    };
    let expected = json!([
        {"label": block_text(&f, "^fdef"), "position": end_of("![[Functor#^fdef]]")},
        {"label": block_text(&y, "^ystatement"), "position": end_of("![[Yoneda lemma#^ystatement]]")},
    ]);
    assert_eq!(s.inlay_hints(MOC, 50), expected);
    assert_eq!(expected[0]["position"], position(40, 18));
    assert!(expected[0]["label"]
        .as_str()
        .unwrap()
        .ends_with("composition intact."));
    // Only embeds (`![[...]]`) get hints; a plain block link does not.
    let d = s.open("2025-01-06.md");
    let _ = d;
    assert_eq!(s.inlay_hints("2025-01-06.md", 30), json!([]));
    // Range filtering: lines before the embeds give nothing.
    assert_eq!(s.inlay_hints(MOC, 30), json!([]));
}
