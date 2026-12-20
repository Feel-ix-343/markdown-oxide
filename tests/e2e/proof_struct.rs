//! Proof tests for section I of the feature claims (structure and display):
//! document symbols (I1), workspace symbols for files, headings and tags
//! (I2-I4) and block-transclusion inlay hints with their config keys (I5-I8).
//!
//! Every test runs on a fresh copy of the study vault plus a few notes written
//! into that temp copy before the server starts, with names that no study note
//! fuzzy-matches ("Zorblax", "Quuxite", "#zorbtag"), so result lists are exact.

#[allow(unused_imports)]
use crate::harness::*;
use serde_json::{json, Value};
use tower_lsp::lsp_types::Url;

// ---------------------------------------------------------------------------
// Extra notes (written into the temp vault only)
// ---------------------------------------------------------------------------

/// Line numbers (0-based):
///  1 `tags: [zorbtag]`            3 `## Zorblax Preface`   5 `Intro text #zorbtag here.`
///  7 `# Zorblax Outline`          9 `## Quuxite Section`  11 `### Quuxite Detail`
/// 13 `#### Deepest Quuxite`      15 `## Second Part #zorbtag/inner`
/// 17 `### Étale Quuxite`         19 `# Appendix`
/// 21 `Body with #zorbtag/inner and #zorbtagx.`   23 `### Skipped Level`
const OUTLINE: &str = "---\ntags: [zorbtag]\n---\n## Zorblax Preface\n\nIntro text #zorbtag here.\n\n# Zorblax Outline\n\n## Quuxite Section\n\n### Quuxite Detail\n\n#### Deepest Quuxite\n\n## Second Part #zorbtag/inner\n\n### Étale Quuxite\n\n# Appendix\n\nBody with #zorbtag/inner and #zorbtagx.\n\n### Skipped Level\n";

const DEEP: &str = "---\naliases: [zorblax alias]\n---\n# Deep\n";

/// Blocks: `^blk1` (81 chars of text), `^short` (exactly 10 chars),
/// `^naive` (non-ASCII text).
const SOURCE: &str = "# Source\n\nAlpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron. ^blk1\n\nShort ten. ^short\n\nNaïve ëxample with accents. ^naive\n";

/// Embeds on lines 2, 6, 8 (wikilink) and 10 (markdown link); a plain
/// (non-embed) block link on line 4.
const EMBEDDER: &str = "# Embedder\n\nFirst ![[Source#^blk1]] after\n\nPlain [[Source#^blk1]] link\n\n![[Source#^short]]\n\n![[Source#^naive]]\n\nmd ![x](Source#^blk1) embed\n";

const BLK1: &str =
    "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron.";

fn start_notes(name: &str, config: Option<&'static str>) -> Server {
    let vault = TempVault::from_fixture("study", name);
    vault.write("Zorblax Outline.md", OUTLINE);
    vault.write("Sub/Zorblax Deep.md", DEEP);
    vault.write("Source.md", SOURCE);
    vault.write("Embedder.md", EMBEDDER);
    // Same as Server::start_with: Options.config becomes the vault's .moxide.toml.
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    Server::spawn(
        vault,
        Options {
            config,
            ..Options::default()
        },
    )
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A heading DocumentSymbol as the server sends it (kind 23 STRUCT,
/// selectionRange == range == the whole heading line).
fn sym(name: &str, r: Value, children: Option<Vec<Value>>) -> Value {
    let mut v = json!({"name": name, "kind": 23, "range": r, "selectionRange": r});
    if let Some(c) = children {
        v["children"] = json!(c);
    }
    v
}

/// Range of a whole heading line, derived from the fixture text.
fn line_range(text: &str, line: &str) -> Value {
    let (l, c) = pos_of(text, &format!("{line}\n"));
    assert_eq!(c, 0, "{line:?} must start a line");
    range(l, 0, l, line.chars().count() as u32)
}

fn rel_of(server: &Server, uri: &str) -> String {
    let path = Url::parse(uri).unwrap().to_file_path().unwrap();
    path.strip_prefix(server.root())
        .unwrap()
        .to_string_lossy()
        .to_string()
}

/// Workspace symbols as a sorted list of (name, kind, rel path, range).
/// The server orders by fuzzy score and ties come from a parallel HashMap
/// walk, so compare as sorted sets.
fn ws(server: &mut Server, query: &str) -> Vec<(String, u64, String, Value)> {
    let res = server.workspace_symbols(query);
    let mut out: Vec<_> = res
        .iter()
        .map(|v| {
            (
                v["name"].as_str().unwrap().to_string(),
                v["kind"].as_u64().unwrap(),
                rel_of(server, v["location"]["uri"].as_str().unwrap()),
                v["location"]["range"].clone(),
            )
        })
        .collect();
    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.2.cmp(&b.2))
            .then(a.3.to_string().cmp(&b.3.to_string()))
    });
    out
}

fn e(name: &str, kind: u64, rel: &str, r: Value) -> (String, u64, String, Value) {
    (name.to_string(), kind, rel.to_string(), r)
}

fn sorted(mut v: Vec<(String, u64, String, Value)>) -> Vec<(String, u64, String, Value)> {
    v.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.2.cmp(&b.2))
            .then(a.3.to_string().cmp(&b.3.to_string()))
    });
    v
}

const FILE_RANGE: fn() -> Value = || range(0, 0, 0, 1);

/// Position right after the first occurrence of `needle` in `text`.
fn end_of(text: &str, needle: &str) -> Value {
    let (l, c) = pos_of(text, needle);
    position(l, c + needle.chars().count() as u32)
}

fn hint(label: &str, pos: Value) -> Value {
    json!({"label": label, "position": pos})
}

/// The four Embedder hints with the given labels (blk1, short, naive, md blk1).
fn embedder_hints(blk1: &str, short: &str, naive: &str) -> Value {
    json!([
        hint(blk1, end_of(EMBEDDER, "![[Source#^blk1]]")),
        hint(short, end_of(EMBEDDER, "![[Source#^short]]")),
        hint(naive, end_of(EMBEDDER, "![[Source#^naive]]")),
        hint(blk1, end_of(EMBEDDER, "![x](Source#^blk1)")),
    ])
}

fn full_hints() -> Value {
    embedder_hints(BLK1, "Short ten.", "Naïve ëxample with accents.")
}

// ---------------------------------------------------------------------------
// I1 Document symbols
// ---------------------------------------------------------------------------

#[test]
fn document_symbols_exact_nested_outline() {
    let mut s = start_notes("struct_docsym", None);
    let t = s.open("Zorblax Outline.md");
    assert_eq!(t, OUTLINE);
    let r = |h: &str| line_range(OUTLINE, h);
    let expected = json!([
        // An H2 before the first H1 is a top-level sibling.
        sym("Zorblax Preface", r("## Zorblax Preface"), None),
        sym(
            "Zorblax Outline",
            r("# Zorblax Outline"),
            Some(vec![
                sym(
                    "Quuxite Section",
                    r("## Quuxite Section"),
                    Some(vec![sym(
                        "Quuxite Detail",
                        r("### Quuxite Detail"),
                        Some(vec![sym(
                            "Deepest Quuxite",
                            r("#### Deepest Quuxite"),
                            None
                        )]),
                    )]),
                ),
                sym(
                    "Second Part #zorbtag/inner",
                    r("## Second Part #zorbtag/inner"),
                    Some(vec![sym("Étale Quuxite", r("### Étale Quuxite"), None)]),
                ),
            ]),
        ),
        // A skipped level (H1 -> H3) still nests under the H1.
        sym(
            "Appendix",
            r("# Appendix"),
            Some(vec![sym("Skipped Level", r("### Skipped Level"), None)])
        ),
    ]);
    assert_eq!(s.document_symbols("Zorblax Outline.md"), expected);
    // Literal cross-checks (chars, not bytes: "Étale" line is 17 chars).
    assert_eq!(expected[0]["range"], range(3, 0, 3, 18));
    assert_eq!(expected[1]["range"], range(7, 0, 7, 17));
    assert_eq!(
        expected[1]["children"][0]["children"][0]["children"][0]["range"],
        range(13, 0, 13, 20)
    );
    assert_eq!(
        expected[1]["children"][1]["children"][0]["range"],
        range(17, 0, 17, 17)
    );
    assert_eq!(expected[2]["children"][0]["range"], range(23, 0, 23, 17));

    // The outline follows the unsaved buffer: demote "Appendix" to H2 and
    // add an H3 under the preface.
    let edited = OUTLINE.replace("# Appendix\n", "## Appendix\n").replace(
        "## Zorblax Preface\n\n",
        "## Zorblax Preface\n### Preface Note\n",
    );
    s.change("Zorblax Outline.md", &edited);
    let r2 = |h: &str| line_range(&edited, h);
    let expected2 = json!([
        sym(
            "Zorblax Preface",
            r2("## Zorblax Preface"),
            Some(vec![sym("Preface Note", r2("### Preface Note"), None)])
        ),
        sym(
            "Zorblax Outline",
            r2("# Zorblax Outline"),
            Some(vec![
                sym(
                    "Quuxite Section",
                    r2("## Quuxite Section"),
                    Some(vec![sym(
                        "Quuxite Detail",
                        r2("### Quuxite Detail"),
                        Some(vec![sym(
                            "Deepest Quuxite",
                            r2("#### Deepest Quuxite"),
                            None
                        )]),
                    )]),
                ),
                sym(
                    "Second Part #zorbtag/inner",
                    r2("## Second Part #zorbtag/inner"),
                    Some(vec![sym("Étale Quuxite", r2("### Étale Quuxite"), None)]),
                ),
                sym(
                    "Appendix",
                    r2("## Appendix"),
                    Some(vec![sym("Skipped Level", r2("### Skipped Level"), None)])
                ),
            ]),
        ),
    ]);
    assert_eq!(s.document_symbols("Zorblax Outline.md"), expected2);
    assert_eq!(expected2[0]["children"][0]["range"], range(4, 0, 4, 16));
    assert_eq!(expected2[1]["children"][2]["range"], range(19, 0, 19, 11));
}

// ---------------------------------------------------------------------------
// I2 Workspace symbols: files
// ---------------------------------------------------------------------------

#[test]
fn workspace_symbols_search_files() {
    let mut s = start_notes("struct_ws_files", None);
    let h = |line: &str| line_range(OUTLINE, line);
    // Uppercase query = case-sensitive (Smart case): every file and heading
    // symbol of the two Zorblax notes, nothing else from the 212-note vault.
    let outline_headings = vec![
        e(
            "Zorblax Outline#Zorblax Preface",
            20,
            "Zorblax Outline.md",
            h("## Zorblax Preface"),
        ),
        e(
            "Zorblax Outline#Zorblax Outline",
            20,
            "Zorblax Outline.md",
            h("# Zorblax Outline"),
        ),
        e(
            "Zorblax Outline#Quuxite Section",
            20,
            "Zorblax Outline.md",
            h("## Quuxite Section"),
        ),
        e(
            "Zorblax Outline#Quuxite Detail",
            20,
            "Zorblax Outline.md",
            h("### Quuxite Detail"),
        ),
        e(
            "Zorblax Outline#Deepest Quuxite",
            20,
            "Zorblax Outline.md",
            h("#### Deepest Quuxite"),
        ),
        e(
            "Zorblax Outline#Second Part #zorbtag/inner",
            20,
            "Zorblax Outline.md",
            h("## Second Part #zorbtag/inner"),
        ),
        e(
            "Zorblax Outline#Étale Quuxite",
            20,
            "Zorblax Outline.md",
            h("### Étale Quuxite"),
        ),
        e(
            "Zorblax Outline#Appendix",
            20,
            "Zorblax Outline.md",
            h("# Appendix"),
        ),
        e(
            "Zorblax Outline#Skipped Level",
            20,
            "Zorblax Outline.md",
            h("### Skipped Level"),
        ),
    ];
    let mut expected = outline_headings.clone();
    expected.push(e("Zorblax Outline", 1, "Zorblax Outline.md", FILE_RANGE()));
    // A file in a folder is named by its vault path.
    expected.push(e(
        "Sub/Zorblax Deep",
        1,
        "Sub/Zorblax Deep.md",
        FILE_RANGE(),
    ));
    expected.push(e(
        "Sub/Zorblax Deep#Deep",
        20,
        "Sub/Zorblax Deep.md",
        range(3, 0, 3, 6),
    ));
    let expected = sorted(expected);
    assert_eq!(ws(&mut s, "Zorblax"), expected);
    assert_eq!(expected.len(), 12);

    // Lowercase query is case-insensitive and also finds the alias symbol,
    // a FILE symbol pointing at the aliased note.
    let mut expected_lc = expected.clone();
    expected_lc.push(e("zorblax alias", 1, "Sub/Zorblax Deep.md", FILE_RANGE()));
    assert_eq!(ws(&mut s, "zorblax"), sorted(expected_lc));

    // A folder-qualified file query narrows to that file and its heading.
    let deep = vec![
        e("Sub/Zorblax Deep", 1, "Sub/Zorblax Deep.md", FILE_RANGE()),
        e(
            "Sub/Zorblax Deep#Deep",
            20,
            "Sub/Zorblax Deep.md",
            range(3, 0, 3, 6),
        ),
    ];
    assert_eq!(ws(&mut s, "Sub/Zorblax"), deep);
    // Space-separated words are matched independently (fuzzy, any order):
    // "Zorblax Deep" also hits the heading "Zorblax Outline#Deepest Quuxite".
    let mut with_space = deep.clone();
    with_space.push(e(
        "Zorblax Outline#Deepest Quuxite",
        20,
        "Zorblax Outline.md",
        range(13, 0, 13, 20),
    ));
    assert_eq!(ws(&mut s, "Zorblax Deep"), sorted(with_space));

    // A study note found by its name: exact FILE entry present.
    let yoneda = ws(&mut s, "Yoneda lemma");
    assert!(
        yoneda.contains(&e("Yoneda lemma", 1, "Yoneda lemma.md", FILE_RANGE())),
        "{yoneda:?}"
    );
    // No match: empty array.
    assert_eq!(ws(&mut s, "zzqqxxjj"), vec![]);
}

// ---------------------------------------------------------------------------
// I3 Workspace symbols: headings
// ---------------------------------------------------------------------------

#[test]
fn workspace_symbols_search_headings() {
    let mut s = start_notes("struct_ws_headings", None);
    let h = |line: &str| line_range(OUTLINE, line);
    // A heading-text query finds exactly the four headings containing it,
    // as KEY (20) symbols named `file#heading` at the heading line.
    assert_eq!(
        ws(&mut s, "Quuxite"),
        sorted(vec![
            e(
                "Zorblax Outline#Quuxite Section",
                20,
                "Zorblax Outline.md",
                h("## Quuxite Section")
            ),
            e(
                "Zorblax Outline#Quuxite Detail",
                20,
                "Zorblax Outline.md",
                h("### Quuxite Detail")
            ),
            e(
                "Zorblax Outline#Deepest Quuxite",
                20,
                "Zorblax Outline.md",
                h("#### Deepest Quuxite")
            ),
            e(
                "Zorblax Outline#Étale Quuxite",
                20,
                "Zorblax Outline.md",
                h("### Étale Quuxite")
            ),
        ])
    );
    // File-qualified heading query (words matched independently: "D" also
    // matches "Deepest Quuxite").
    assert_eq!(
        ws(&mut s, "Zorblax Outline#Quuxite D"),
        sorted(vec![
            e(
                "Zorblax Outline#Quuxite Detail",
                20,
                "Zorblax Outline.md",
                range(11, 0, 11, 18),
            ),
            e(
                "Zorblax Outline#Deepest Quuxite",
                20,
                "Zorblax Outline.md",
                range(13, 0, 13, 20),
            ),
        ])
    );
    // A single-word file#heading query: exactly that heading.
    assert_eq!(
        ws(&mut s, "Outline#QuuxiteDet"),
        vec![e(
            "Zorblax Outline#Quuxite Detail",
            20,
            "Zorblax Outline.md",
            range(11, 0, 11, 18)
        )]
    );
    // A heading of a study note.
    let f = s.vault.read("Functor.md");
    let res = ws(&mut s, "Functor#Covariant vs");
    assert_eq!(
        res,
        vec![e(
            "Functor#Covariant vs. contravariant",
            20,
            "Functor.md",
            line_range(&f, "## Covariant vs. contravariant")
        )]
    );
    assert_eq!(res[0].3, range(19, 0, 19, 30));
    // Headings added in an unsaved buffer are searchable right away.
    s.open("Zorblax Outline.md");
    s.change(
        "Zorblax Outline.md",
        &format!("{OUTLINE}\n## Quuxite Addendum\n"),
    );
    let got = ws(&mut s, "Quuxite Add");
    assert_eq!(
        got,
        vec![e(
            "Zorblax Outline#Quuxite Addendum",
            20,
            "Zorblax Outline.md",
            range(25, 0, 25, 19)
        )]
    );
}

// ---------------------------------------------------------------------------
// I4 Workspace symbols: tags, and their references
// ---------------------------------------------------------------------------

#[test]
fn workspace_symbols_search_tags_finds_references() {
    let mut s = start_notes("struct_ws_tags", None);
    // Tag occurrences in body text and YAML frontmatter.
    let fm = range(1, 7, 1, 14); // `zorbtag` inside `tags: [zorbtag]` (no '#')
    let body = range_of(OUTLINE, "#zorbtag here");
    let body = range(
        body["start"]["line"].as_u64().unwrap() as u32,
        body["start"]["character"].as_u64().unwrap() as u32,
        body["start"]["line"].as_u64().unwrap() as u32,
        body["start"]["character"].as_u64().unwrap() as u32 + 8,
    );
    let inner_heading = range_of(OUTLINE, "#zorbtag/inner");
    let inner_body = range_of_nth(OUTLINE, "#zorbtag/inner", 1);
    let x = range_of(OUTLINE, "#zorbtagx");
    // Literal cross-checks.
    assert_eq!(body, range(5, 11, 5, 19));
    assert_eq!(inner_heading, range(15, 15, 15, 29));
    assert_eq!(inner_body, range(21, 10, 21, 24));
    assert_eq!(x, range(21, 29, 21, 38));

    let n = "Zorblax Outline.md";
    // Every tag occurrence is a CONSTANT (14) symbol named `#tag`; the
    // heading containing the tag text matches too (KEY 20).
    let expected = sorted(vec![
        e("#zorbtag", 14, n, fm.clone()),
        e("#zorbtag", 14, n, body.clone()),
        e("#zorbtag/inner", 14, n, inner_heading.clone()),
        e("#zorbtag/inner", 14, n, inner_body.clone()),
        e("#zorbtagx", 14, n, x.clone()),
        e(
            "Zorblax Outline#Second Part #zorbtag/inner",
            20,
            n,
            line_range(OUTLINE, "## Second Part #zorbtag/inner"),
        ),
    ]);
    assert_eq!(ws(&mut s, "#zorbtag"), expected);
    // Nested tag query: only the subtag occurrences (+ that heading).
    assert_eq!(
        ws(&mut s, "#zorbtag/inner"),
        sorted(vec![
            e("#zorbtag/inner", 14, n, inner_heading.clone()),
            e("#zorbtag/inner", 14, n, inner_body.clone()),
            e(
                "Zorblax Outline#Second Part #zorbtag/inner",
                20,
                n,
                line_range(OUTLINE, "## Second Part #zorbtag/inner"),
            ),
        ])
    );

    // The tag symbols found for `#zorbtag` and its subtags are exactly the
    // tag's references (textDocument/references on `#zorbtag`), which do not
    // include the different tag `#zorbtagx`.
    s.open(n);
    let refs = s.references(n, (5, 13));
    let expected_refs = vec![
        loc(n, fm.clone()),
        loc(n, body.clone()),
        loc(n, inner_body.clone()),
        loc(n, inner_heading.clone()),
    ];
    assert_eq!(locations(&s, &refs), expected_refs);
    let mut from_symbols: Vec<(String, Value)> = ws(&mut s, "#zorbtag")
        .into_iter()
        .filter(|e| e.1 == 14 && (e.0 == "#zorbtag" || e.0.starts_with("#zorbtag/")))
        .map(|e| (e.2, e.3))
        .collect();
    from_symbols.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    assert_eq!(from_symbols, expected_refs);

    // Study vault tag: `#ct/basics` symbols are the exact occurrence set of
    // the tag's references.
    let syms: Vec<(String, Value)> = ws(&mut s, "#ct/basics")
        .into_iter()
        .filter(|e| e.0 == "#ct/basics")
        .map(|e| {
            assert_eq!(e.1, 14);
            (e.2, e.3)
        })
        .collect();
    assert!(!syms.is_empty());
    let (rel, r) = syms[0].clone();
    s.open(&rel);
    let refs = s.references(
        &rel,
        (
            r["start"]["line"].as_u64().unwrap() as u32,
            r["start"]["character"].as_u64().unwrap() as u32 + 1,
        ),
    );
    let mut sym_sorted = syms.clone();
    sym_sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    assert_eq!(locations(&s, &refs), sym_sorted);
}

// ---------------------------------------------------------------------------
// I5 Inlay hints: block transclusion, Full length
// ---------------------------------------------------------------------------

#[test]
fn inlay_hints_full_block_transclusion_default() {
    let mut s = start_notes("struct_inlay_full", None);
    let t = s.open("Embedder.md");
    assert_eq!(t, EMBEDDER);
    let expected = full_hints();
    // One hint per embed (wikilink and markdown-link form), at the end of the
    // embed, labelled with the whole block text minus its ` ^id`; the plain
    // block link on line 4 gets none.
    assert_eq!(s.inlay_hints("Embedder.md", 20), expected);
    // Literal cross-checks.
    assert_eq!(expected[0]["position"], position(2, 23));
    assert_eq!(expected[3]["position"], position(10, 21));
    assert_eq!(BLK1.chars().count(), 81);
    // Range filtering: only embeds inside the requested lines.
    assert_eq!(
        s.inlay_hints("Embedder.md", 5),
        json!([hint(BLK1, position(2, 23))])
    );
    // Hints follow the source buffer: edit the block text in an open buffer.
    s.open("Source.md");
    s.change(
        "Source.md",
        &SOURCE.replace("Short ten.", "Changed block text."),
    );
    assert_eq!(
        s.inlay_hints("Embedder.md", 20),
        embedder_hints(BLK1, "Changed block text.", "Naïve ëxample with accents.")
    );
}

#[test]
fn inlay_hints_full_explicit_config() {
    let mut s = start_notes(
        "struct_inlay_full_cfg",
        Some(
            "inlay_hints = true\nblock_transclusion = true\nblock_transclusion_length = \"Full\"\n",
        ),
    );
    s.open("Embedder.md");
    assert_eq!(s.inlay_hints("Embedder.md", 20), full_hints());
}

// ---------------------------------------------------------------------------
// I6 block_transclusion_length = { partial = N }
// ---------------------------------------------------------------------------

/// Both TOML spellings parse (`{ partial = N }` as in the docs, and the enum
/// variant spelling `{ Partial = N }`): the server initializes, blocks of at
/// most N characters are shown whole, longer ones are cut and end in "...".
/// The exact cut length is checked by the ignored bug tests below.
#[test]
fn inlay_hints_partial_config_forms_truncate() {
    for (name, cfg) in [
        (
            "struct_partial_lc",
            "block_transclusion_length = { partial = 10 }\n",
        ),
        (
            "struct_partial_uc",
            "block_transclusion_length = { Partial = 10 }\n",
        ),
    ] {
        let mut s = start_notes(name, Some(cfg));
        s.open("Embedder.md");
        let hints = s.inlay_hints("Embedder.md", 20);
        let arr = hints.as_array().unwrap();
        assert_eq!(arr.len(), 4, "{cfg}: {hints}");
        // Positions are unchanged by truncation.
        let positions: Vec<Value> = arr.iter().map(|h| h["position"].clone()).collect();
        let full = full_hints();
        let full_positions: Vec<Value> = full
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["position"].clone())
            .collect();
        assert_eq!(positions, full_positions);
        // Exactly N = 10 chars: shown whole, no "...".
        assert_eq!(arr[1]["label"], "Short ten.", "{cfg}");
        // The 81-char block is truncated, both embeds alike.
        let l = arr[0]["label"].as_str().unwrap();
        assert!(
            l.starts_with("Alpha beta") && l.ends_with("..."),
            "{cfg}: {l:?}"
        );
        assert!(l.chars().count() < BLK1.chars().count(), "{cfg}: {l:?}");
        assert_eq!(arr[3]["label"], arr[0]["label"]);
    }
}

#[test]
#[ignore = "BUG: partial = N keeps N+1 characters (preview.get(0..=x) in src/main.rs inlay_hint): 'Alpha beta ...' instead of 'Alpha beta...'; no issue found"]
fn bug_partial_truncates_to_exactly_n_chars() {
    for (name, cfg) in [
        (
            "struct_partial_n_lc",
            "block_transclusion_length = { partial = 10 }\n",
        ),
        (
            "struct_partial_n_uc",
            "block_transclusion_length = { Partial = 10 }\n",
        ),
    ] {
        let mut s = start_notes(name, Some(cfg));
        s.open("Embedder.md");
        assert_eq!(
            s.inlay_hints("Embedder.md", 20),
            embedder_hints("Alpha beta...", "Short ten.", "Naïve ëxam..."),
            "{cfg}"
        );
    }
}

#[test]
#[ignore = "BUG: partial = N slices bytes, not chars (preview.get(0..=x)); a cut inside a multi-byte char returns None and the block is shown untruncated; no issue found"]
fn bug_partial_counts_chars_not_bytes() {
    let mut s = start_notes(
        "struct_partial_bytes",
        Some("block_transclusion_length = { partial = 2 }\n"),
    );
    s.open("Embedder.md");
    // "Naïve...": byte range 0..=2 ends inside 'ï' (bytes 2-3).
    assert_eq!(
        s.inlay_hints("Embedder.md", 20),
        embedder_hints("Al...", "Sh...", "Na...")
    );
}

// ---------------------------------------------------------------------------
// I7 block_transclusion = false (inlay hints still on)
// ---------------------------------------------------------------------------

#[test]
fn block_transclusion_false_disables_hints_with_inlay_hints_on() {
    let mut s = start_notes(
        "struct_no_transclusion",
        Some("inlay_hints = true\nblock_transclusion = false\n"),
    );
    s.open("Embedder.md");
    assert_eq!(s.inlay_hints("Embedder.md", 20), Value::Null);
    // block_transclusion only gates the hints: other features still work.
    let res = s.definition("Embedder.md", (2, 10));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Source.md", range_of(SOURCE, "^blk1"))]
    );

    // The other value on the same vault: hints come back.
    let mut s = start_notes(
        "struct_transclusion_true",
        Some("inlay_hints = true\nblock_transclusion = true\n"),
    );
    s.open("Embedder.md");
    assert_eq!(s.inlay_hints("Embedder.md", 20), full_hints());
}

// ---------------------------------------------------------------------------
// I8 inlay_hints = false
// ---------------------------------------------------------------------------

#[test]
fn inlay_hints_false_disables_all_hints() {
    let mut s = start_notes(
        "struct_no_inlay",
        Some("inlay_hints = false\nblock_transclusion = true\nblock_transclusion_length = \"Full\"\n"),
    );
    s.open("Embedder.md");
    assert_eq!(s.inlay_hints("Embedder.md", 20), Value::Null);
    let moc = "MOCs/Category theory MOC.md";
    s.open(moc);
    assert_eq!(s.inlay_hints(moc, 60), Value::Null);

    let mut s = start_notes("struct_inlay_true", Some("inlay_hints = true\n"));
    s.open("Embedder.md");
    assert_eq!(s.inlay_hints("Embedder.md", 20), full_hints());
    s.open(moc);
    assert_eq!(s.inlay_hints(moc, 60).as_array().unwrap().len(), 2);
}
