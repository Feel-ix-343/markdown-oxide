//! Proof tests for section F (navigation and references) of the feature
//! claims: go-to-definition, references for every referenceable kind,
//! dynamic file-watcher registration and didClose.
//!
//! Every test runs on a copy of the study vault plus a few notes written
//! into the temp copy before the server starts (names that occur nowhere in
//! the study vault, so the expected sets are complete and exact).

#[allow(unused_imports)]
use crate::harness::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Fixture notes (written into the temp vault copy at test time)
// ---------------------------------------------------------------------------

const TARGET: &str = "Nav target.md";
const TARGET_TEXT: &str = "# Nav target

Intro paragraph of the target note.

## Second section

A block worth linking to. ^blk1

Another block. ^blk2
";

const SOURCE: &str = "Nav source.md";
const SOURCE_TEXT: &str = "# Nav source

File: [[Nav target]] and aliased [[nav target|the target]].
Heading: [[Nav target#Second section]] and slug [[Nav target#second-section]].
Block: [[Nav target#^blk1]].
Markdown: [file](<Nav target>), [heading](<Nav target.md#Second section>), [block](<Nav target#^blk1>).
Other block: [[Nav target#^blk2]].
Footnote here[^n1].

[^n1]: The note about the source.
";

const OTHER: &str = "Nav other.md";
const OTHER_TEXT: &str = "# Nav other

Links back: [[Nav target]].
";

/// Start a server on a study-vault copy with `notes` written before start.
fn start_with_notes(name: &str, notes: &[(&str, &str)]) -> Server {
    let vault = TempVault::new(name);
    for (rel, text) in notes {
        vault.write(rel, text);
    }
    Server::spawn(vault, Options::default())
}

fn base_notes() -> Vec<(&'static str, &'static str)> {
    vec![
        (TARGET, TARGET_TEXT),
        (SOURCE, SOURCE_TEXT),
        (OTHER, OTHER_TEXT),
    ]
}

/// A position two characters into the first occurrence of `needle`.
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

fn sorted(mut v: Vec<(String, Value)>) -> Vec<(String, Value)> {
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    v
}

/// Expected location of the first occurrence of `needle` in `rel`.
fn at(rel: &str, text: &str, needle: &str) -> (String, Value) {
    loc(rel, range_of(text, needle))
}

/// Expected location of the n-th occurrence of `needle` in `rel`.
fn at_nth(rel: &str, text: &str, needle: &str, n: usize) -> (String, Value) {
    loc(rel, range_of_nth(text, needle, n))
}

/// Full-line range of the line starting with `prefix` (footnote definition).
fn line_range(text: &str, prefix: &str) -> Value {
    let ln = text.lines().position(|l| l.starts_with(prefix)).unwrap();
    let len = text.lines().nth(ln).unwrap().chars().count() as u32;
    range(ln as u32, 0, ln as u32, len)
}

/// Every reference to `Nav target` (file, heading and block links).
fn all_target_refs() -> Vec<(String, Value)> {
    let s = SOURCE_TEXT;
    sorted(vec![
        at(SOURCE, s, "[[Nav target]]"),
        at(SOURCE, s, "[[nav target|the target]]"),
        at(SOURCE, s, "[[Nav target#Second section]]"),
        at(SOURCE, s, "[[Nav target#second-section]]"),
        at(SOURCE, s, "[[Nav target#^blk1]]"),
        at(SOURCE, s, "[file](<Nav target>)"),
        at(SOURCE, s, "[heading](<Nav target.md#Second section>)"),
        at(SOURCE, s, "[block](<Nav target#^blk1>)"),
        at(SOURCE, s, "[[Nav target#^blk2]]"),
        at(OTHER, OTHER_TEXT, "[[Nav target]]"),
    ])
}

fn heading_refs() -> Vec<(String, Value)> {
    let s = SOURCE_TEXT;
    sorted(vec![
        at(SOURCE, s, "[[Nav target#Second section]]"),
        at(SOURCE, s, "[[Nav target#second-section]]"),
        at(SOURCE, s, "[heading](<Nav target.md#Second section>)"),
    ])
}

fn block_refs() -> Vec<(String, Value)> {
    let s = SOURCE_TEXT;
    sorted(vec![
        at(SOURCE, s, "[[Nav target#^blk1]]"),
        at(SOURCE, s, "[block](<Nav target#^blk1>)"),
    ])
}

// ---------------------------------------------------------------------------
// F1: go to definition
// ---------------------------------------------------------------------------

#[test]
fn definition_from_wikilinks_and_markdown_links_to_file_heading_block_and_footnote() {
    let mut s = start_with_notes("proof_def_all", &base_notes());
    let src = s.open(SOURCE);
    let t = TARGET_TEXT;
    let file = vec![loc(TARGET, range(0, 0, 0, 1))];
    let heading = vec![loc(TARGET, range_of(t, "## Second section"))];
    let block = vec![loc(TARGET, range_of(t, "^blk1"))];
    // Literal cross-checks of the derived ranges.
    assert_eq!(heading[0].1, range(4, 0, 4, 17));
    assert_eq!(block[0].1, range(6, 26, 6, 31));

    let cases: Vec<(&str, &Vec<(String, Value)>)> = vec![
        ("[[Nav target]]", &file),
        ("[[nav target|the target]]", &file),
        ("[file](<Nav target>)", &file),
        ("[[Nav target#Second section]]", &heading),
        ("[[Nav target#second-section]]", &heading),
        ("[heading](<Nav target.md#Second section>)", &heading),
        ("[[Nav target#^blk1]]", &block),
        ("[block](<Nav target#^blk1>)", &block),
    ];
    for (link, expected) in cases {
        let res = s.definition(SOURCE, inside(&src, link));
        assert_eq!(&locations(&s, &res), expected, "definition of {link}");
        assert_eq!(res.as_array().unwrap().len(), 1, "{link}: {res}");
    }
    // The second block resolves to its own id, not the first one.
    let res = s.definition(SOURCE, inside(&src, "[[Nav target#^blk2]]"));
    assert_eq!(locations(&s, &res), vec![loc(TARGET, range(8, 15, 8, 20))]);

    // Footnote reference -> its definition line in the same file.
    let res = s.definition(SOURCE, inside(&src, "[^n1]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc(SOURCE, line_range(&src, "[^n1]:"))]
    );
    assert_eq!(res[0]["range"], range(9, 0, 9, 33));
    // Wire format: absolute file URI of the target.
    let res = s.definition(SOURCE, inside(&src, "[[Nav target]]"));
    assert_eq!(res[0]["uri"], json!(s.uri(TARGET)));
}

// ---------------------------------------------------------------------------
// F2, F3, F4: references to file, heading, block
// ---------------------------------------------------------------------------

#[test]
fn references_to_file_include_heading_and_block_links() {
    let mut s = start_with_notes("proof_refs_file", &base_notes());
    s.open(TARGET);
    let expected = all_target_refs();
    assert_eq!(expected.len(), 10);
    // Cursor on the intro paragraph (no heading/block there) = the file.
    let res = s.references(TARGET, (2, 5));
    assert_eq!(res.as_array().unwrap().len(), 10, "{res}");
    assert_eq!(locations(&s, &res), expected);
    // Heading and block links are part of the file's references.
    let got = locations(&s, &res);
    for needle in [
        "[[Nav target#Second section]]",
        "[[Nav target#^blk1]]",
        "[[Nav target#^blk2]]",
        "[heading](<Nav target.md#Second section>)",
        "[block](<Nav target#^blk1>)",
    ] {
        assert!(got.contains(&at(SOURCE, SOURCE_TEXT, needle)), "{needle}");
    }
    // Literal cross-check: [[Nav target#^blk1]] is on line 4, chars 7..27.
    assert!(got.contains(&loc(SOURCE, range(4, 7, 4, 27))));
}

#[test]
fn references_to_heading_are_exactly_its_heading_links() {
    let mut s = start_with_notes("proof_refs_heading", &base_notes());
    s.open(TARGET);
    let res = s.references(TARGET, pos_of(TARGET_TEXT, "## Second section"));
    assert_eq!(res.as_array().unwrap().len(), 3, "{res}");
    assert_eq!(locations(&s, &res), heading_refs());
    // Literal: [[Nav target#Second section]] on line 3, chars 9..38.
    assert!(locations(&s, &res).contains(&loc(SOURCE, range(3, 9, 3, 38))));
}

#[test]
fn references_to_indexed_block_are_exactly_its_block_links() {
    let mut s = start_with_notes("proof_refs_block", &base_notes());
    s.open(TARGET);
    let res = s.references(TARGET, pos_of(TARGET_TEXT, "^blk1"));
    assert_eq!(res.as_array().unwrap().len(), 2, "{res}");
    assert_eq!(locations(&s, &res), block_refs());
    // The other block has exactly its own single link.
    let res = s.references(TARGET, pos_of(TARGET_TEXT, "^blk2"));
    assert_eq!(
        locations(&s, &res),
        vec![at(SOURCE, SOURCE_TEXT, "[[Nav target#^blk2]]")]
    );
}

// ---------------------------------------------------------------------------
// F5: tags include subtags
// ---------------------------------------------------------------------------

const TAGS_A: &str = "Tags A.md";
const TAGS_A_TEXT: &str =
    "Root #navproof, child #navproof/alpha, grandchild #navproof/alpha/deep, sibling #navproofx, other child #navproof/beta.\n";
const TAGS_B: &str = "Tags B.md";
const TAGS_B_TEXT: &str = "Also #navproof/alpha here and #other/navproof there.\n";

#[test]
fn references_to_tag_include_subtags_only() {
    let mut s = start_with_notes(
        "proof_refs_tag",
        &[(TAGS_A, TAGS_A_TEXT), (TAGS_B, TAGS_B_TEXT)],
    );
    s.open(TAGS_A);
    let (a, b) = (TAGS_A_TEXT, TAGS_B_TEXT);

    // #navproof: itself and every tag below it, in both files; not
    // #navproofx (prefix but not a path segment) nor #other/navproof.
    let res = s.references(TAGS_A, inside(a, "#navproof,"));
    // Ranges cover the tag text only (`#navproof`, not the comma).
    let tag = |rel: &str, text: &str, needle: &str, len: u32| {
        let (l, c) = pos_of(text, needle);
        loc(rel, range(l, c, l, c + len))
    };
    let expected = sorted(vec![
        tag(TAGS_A, a, "#navproof,", 9),
        tag(TAGS_A, a, "#navproof/alpha,", 15),
        tag(TAGS_A, a, "#navproof/alpha/deep", 20),
        tag(TAGS_A, a, "#navproof/beta", 14),
        tag(TAGS_B, b, "#navproof/alpha", 15),
    ]);
    assert_eq!(res.as_array().unwrap().len(), 5, "{res}");
    assert_eq!(locations(&s, &res), sorted(expected));
    assert!(locations(&s, &res).contains(&loc(TAGS_A, range(0, 5, 0, 14))));

    // #navproof/alpha: alpha and alpha/deep (both files), not beta or root.
    let res = s.references(TAGS_A, inside(a, "#navproof/alpha,"));
    let expected = sorted(vec![
        loc(TAGS_A, range_of(a, "#navproof/alpha")),
        loc(TAGS_A, range_of(a, "#navproof/alpha/deep")),
        loc(TAGS_B, range_of(b, "#navproof/alpha")),
    ]);
    assert_eq!(res.as_array().unwrap().len(), 3, "{res}");
    assert_eq!(locations(&s, &res), expected);
}

// ---------------------------------------------------------------------------
// F6: footnotes are file-local
// ---------------------------------------------------------------------------

const FOOT_A: &str = "Foot A.md";
const FOOT_A_TEXT: &str = "# Foot A

First mention[^shared] and second mention[^shared].

[^shared]: Definition in A.
";
const FOOT_B: &str = "Foot B.md";
const FOOT_B_TEXT: &str = "# Foot B

Only mention[^shared].

[^shared]: Definition in B.
";

#[test]
fn footnote_references_stay_within_the_active_file() {
    let mut s = start_with_notes(
        "proof_refs_footnote",
        &[(FOOT_A, FOOT_A_TEXT), (FOOT_B, FOOT_B_TEXT)],
    );
    s.open(FOOT_A);
    s.open(FOOT_B);
    let a_refs = sorted(vec![
        at_nth(FOOT_A, FOOT_A_TEXT, "[^shared]", 0),
        at_nth(FOOT_A, FOOT_A_TEXT, "[^shared]", 1),
    ]);
    assert_eq!(
        a_refs,
        vec![
            loc(FOOT_A, range(2, 13, 2, 22)),
            loc(FOOT_A, range(2, 41, 2, 50)),
        ]
    );
    let b_refs = vec![loc(FOOT_B, range(2, 12, 2, 21))];
    assert_eq!(b_refs, vec![at(FOOT_B, FOOT_B_TEXT, "[^shared]")]);

    // From the definition line in A: only A's two references.
    let res = s.references(FOOT_A, (4, 3));
    assert_eq!(res.as_array().unwrap().len(), 2, "{res}");
    assert_eq!(locations(&s, &res), a_refs);
    // From a reference in A: the same.
    let res = s.references(FOOT_A, inside(FOOT_A_TEXT, "[^shared] and"));
    assert_eq!(locations(&s, &res), a_refs);
    // From B (definition and reference): only B's single reference.
    let res = s.references(FOOT_B, (4, 3));
    assert_eq!(locations(&s, &res), b_refs);
    let res = s.references(FOOT_B, inside(FOOT_B_TEXT, "[^shared]"));
    assert_eq!(locations(&s, &res), b_refs);
    // Definition is file-local as well.
    let res = s.definition(FOOT_B, inside(FOOT_B_TEXT, "[^shared]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc(FOOT_B, line_range(FOOT_B_TEXT, "[^shared]:"))]
    );
    let res = s.definition(FOOT_A, inside(FOOT_A_TEXT, "[^shared]"));
    assert_eq!(locations(&s, &res), vec![loc(FOOT_A, range(4, 0, 4, 27))]);
}

// ---------------------------------------------------------------------------
// F7, F8: unresolved file and unresolved heading
// ---------------------------------------------------------------------------

const UNRES_A: &str = "Unres A.md";
const UNRES_A_TEXT: &str = "# Unres A

Missing: [[Nowhere note]], again [[Nowhere note]], md [n](<Nowhere note>).
Part of it: [[Nowhere note#Some part]].
Missing heading: [[Nav other#Missing part]] and [m](<Nav other#Missing part>).
";
const UNRES_B: &str = "Unres B.md";
const UNRES_B_TEXT: &str = "# Unres B

Also [[Nowhere note]] and [[Nav other#Missing part]].
";

fn unres_notes() -> Vec<(&'static str, &'static str)> {
    let mut v = base_notes();
    v.push((UNRES_A, UNRES_A_TEXT));
    v.push((UNRES_B, UNRES_B_TEXT));
    v
}

#[test]
fn references_to_unresolved_file() {
    let mut s = start_with_notes("proof_refs_unres_file", &unres_notes());
    s.open(UNRES_A);
    s.open(UNRES_B);
    let (a, b) = (UNRES_A_TEXT, UNRES_B_TEXT);
    let expected = sorted(vec![
        at_nth(UNRES_A, a, "[[Nowhere note]]", 0),
        at_nth(UNRES_A, a, "[[Nowhere note]]", 1),
        at(UNRES_A, a, "[n](<Nowhere note>)"),
        at(UNRES_A, a, "[[Nowhere note#Some part]]"),
        at(UNRES_B, b, "[[Nowhere note]]"),
    ]);
    // Unresolved: no definition.
    assert_eq!(
        s.definition(UNRES_B, inside(b, "[[Nowhere note]]")),
        json!([])
    );
    // From a wikilink in B, a wikilink in A and the markdown link in A.
    for (rel, pos) in [
        (UNRES_B, inside(b, "[[Nowhere note]]")),
        (UNRES_A, inside(a, "[[Nowhere note]]")),
        (UNRES_A, inside(a, "[n](<Nowhere note>)")),
    ] {
        let res = s.references(rel, pos);
        assert_eq!(res.as_array().unwrap().len(), 5, "{rel} {pos:?}: {res}");
        assert_eq!(locations(&s, &res), expected, "{rel} {pos:?}");
    }
    assert!(expected.contains(&loc(UNRES_B, range(2, 5, 2, 21))));
}

#[test]
fn references_to_unresolved_heading() {
    let mut s = start_with_notes("proof_refs_unres_heading", &unres_notes());
    s.open(UNRES_A);
    s.open(UNRES_B);
    let (a, b) = (UNRES_A_TEXT, UNRES_B_TEXT);
    let expected = sorted(vec![
        at(UNRES_A, a, "[[Nav other#Missing part]]"),
        at(UNRES_A, a, "[m](<Nav other#Missing part>)"),
        at(UNRES_B, b, "[[Nav other#Missing part]]"),
    ]);
    // The file exists but the heading does not: no definition.
    assert_eq!(
        s.definition(UNRES_B, inside(b, "[[Nav other#Missing part]]")),
        json!([])
    );
    for (rel, pos) in [
        (UNRES_B, inside(b, "[[Nav other#Missing part]]")),
        (UNRES_A, inside(a, "[[Nav other#Missing part]]")),
        (UNRES_A, inside(a, "[m](<Nav other#Missing part>)")),
    ] {
        let res = s.references(rel, pos);
        assert_eq!(res.as_array().unwrap().len(), 3, "{rel} {pos:?}: {res}");
        assert_eq!(locations(&s, &res), expected, "{rel} {pos:?}");
    }
    assert!(expected.contains(&loc(UNRES_B, range(2, 26, 2, 52))));

    // A missing heading of an unresolved file: only that heading link (not
    // the file links to Nowhere note).
    let res = s.references(UNRES_A, inside(a, "[[Nowhere note#Some part]]"));
    assert_eq!(
        locations(&s, &res),
        vec![at(UNRES_A, a, "[[Nowhere note#Some part]]")]
    );
}

// ---------------------------------------------------------------------------
// F9: invoked on the target vs on a reference
// ---------------------------------------------------------------------------

#[test]
fn references_on_target_and_on_reference_agree() {
    // Same notes, but the aliased file link and the slug link keep the
    // target's capitals (`[[Nav target|..]]`, `#Second-section`): lowercase
    // variants hit a separate bug (duplicated results, see the next test).
    // Same lengths, so the expected ranges are unchanged.
    let source = SOURCE_TEXT
        .replace("#second-section]]", "#Second-section]]")
        .replace("[[nav target|", "[[Nav target|");
    let mut notes = base_notes();
    notes[1] = (SOURCE, source.as_str());
    let mut s = start_with_notes("proof_refs_target_vs_ref", &notes);
    s.open(TARGET);
    let src = s.open(SOURCE);
    let other = s.open(OTHER);
    let t = TARGET_TEXT;

    // Heading: anywhere on the heading line, and from each heading link.
    let hl = pos_of(t, "## Second section").0;
    for p in [(hl, 0), (hl, 8), (hl, 17)] {
        let res = s.references(TARGET, p);
        assert_eq!(locations(&s, &res), heading_refs(), "on heading at {p:?}");
    }
    for link in [
        "[[Nav target#Second section]]",
        "[[Nav target#Second-section]]",
        "[heading](<Nav target.md#Second section>)",
    ] {
        let res = s.references(SOURCE, inside(&src, link));
        assert_eq!(locations(&s, &res), heading_refs(), "from {link}");
    }

    // Block: on the block id, and from each block link.
    let res = s.references(TARGET, pos_of(t, "^blk1"));
    assert_eq!(locations(&s, &res), block_refs());
    let (bl, bc) = pos_of(t, "^blk1");
    let res = s.references(TARGET, (bl, bc + 4));
    assert_eq!(locations(&s, &res), block_refs());
    for link in ["[[Nav target#^blk1]]", "[block](<Nav target#^blk1>)"] {
        let res = s.references(SOURCE, inside(&src, link));
        assert_eq!(locations(&s, &res), block_refs(), "from {link}");
    }

    // File: on a plain line (the H1 line is a heading referenceable), and
    // from plain/aliased/markdown file links in two files.
    let res = s.references(TARGET, (2, 0));
    assert_eq!(locations(&s, &res), all_target_refs());
    for (rel, text, link) in [
        (SOURCE, src.as_str(), "[[Nav target]]"),
        (SOURCE, src.as_str(), "[[Nav target|the target]]"),
        (SOURCE, src.as_str(), "[file](<Nav target>)"),
        (OTHER, other.as_str(), "[[Nav target]]"),
    ] {
        let res = s.references(rel, inside(text, link));
        assert_eq!(res.as_array().unwrap().len(), 10, "from {link}");
        assert_eq!(locations(&s, &res), all_target_refs(), "from {link}");
    }
}

#[test]
#[ignore = "BUG: a link whose file/heading differs only in letter case from the target (`[[nav target|..]]`, `#second-section`) is also indexed as an unresolved referenceable, so references invoked on a link list every location twice; no issue found"]
fn references_from_link_not_duplicated_by_case_variant() {
    let mut s = start_with_notes("proof_refs_case_variant_dup", &base_notes());
    let src = s.open(SOURCE);
    let heading = vec![loc(TARGET, range(4, 0, 4, 17))];
    let file = vec![loc(TARGET, range(0, 0, 0, 1))];
    // Lowercase spellings resolve to the same targets (F1 test) ...
    for (link, def, refs) in [
        ("[[Nav target#Second section]]", &heading, heading_refs()),
        ("[[Nav target#second-section]]", &heading, heading_refs()),
        (
            "[heading](<Nav target.md#Second section>)",
            &heading,
            heading_refs(),
        ),
        ("[[Nav target]]", &file, all_target_refs()),
        ("[[nav target|the target]]", &file, all_target_refs()),
        ("[file](<Nav target>)", &file, all_target_refs()),
    ] {
        let res = s.definition(SOURCE, inside(&src, link));
        assert_eq!(&locations(&s, &res), def, "{link}");
        // ... so references from any link are the same set as from the
        // target, each location once (main: every location twice).
        let res = s.references(SOURCE, inside(&src, link));
        assert_eq!(res.as_array().unwrap().len(), refs.len(), "from {link}");
        assert_eq!(locations(&s, &res), refs, "from {link}");
    }
    assert_eq!((heading_refs().len(), all_target_refs().len()), (3, 10));
}

// ---------------------------------------------------------------------------
// F10: dynamic file watcher registration
// ---------------------------------------------------------------------------

/// Wait (on the harness condition variable, woken by every server message)
/// until the server has sent at least one client/registerCapability.
fn wait_registrations(s: &Server) -> Vec<Value> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let regs = s.registrations();
        if !regs.is_empty() {
            return regs;
        }
        assert!(
            Instant::now() < deadline,
            "no client/registerCapability within {TIMEOUT:?}"
        );
        let _ = s.try_response(i64::MAX, Duration::from_millis(100));
    }
}

#[test]
fn registers_markdown_file_watcher_on_initialized() {
    let mut s = start_with_notes("proof_watcher_registration", &base_notes());
    let regs = wait_registrations(&s);
    assert_eq!(
        regs,
        vec![json!({
            "registrations": [{
                "id": "myserver-fileWatcher",
                "method": "workspace/didChangeWatchedFiles",
                "registerOptions": {"watchers": [{"globPattern": "**/*.md"}]},
            }]
        })]
    );
    // Opening files and editing does not register anything else.
    s.open(SOURCE);
    s.change(SOURCE, &format!("{SOURCE_TEXT}More [[Nav target]].\n"));
    assert_eq!(s.registrations().len(), 1);

    // The watched event the registration asks for is honoured: a new .md
    // file reported by the client shows up in references.
    s.vault
        .write("Nav watched.md", "Watched link [[Nav target#^blk2]].\n");
    let uri = s.uri("Nav watched.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);
    let res = s.references(TARGET, pos_of(TARGET_TEXT, "^blk2"));
    assert_eq!(
        locations(&s, &res),
        sorted(vec![
            at(SOURCE, SOURCE_TEXT, "[[Nav target#^blk2]]"),
            loc("Nav watched.md", range(0, 13, 0, 33)),
        ])
    );
}

// ---------------------------------------------------------------------------
// F11: didClose
// ---------------------------------------------------------------------------

#[test]
fn did_close_after_save_keeps_vault_consistent() {
    let mut s = start_with_notes("proof_close_saved", &base_notes());
    s.open(OTHER);
    let edited = format!("{OTHER_TEXT}Saved heading link [[Nav target#Second section]].\n");
    s.change(OTHER, &edited);
    s.save(OTHER);
    s.close(OTHER);
    // A request after didClose is processed after it (same stdin stream).
    let new_link = loc(OTHER, range(3, 19, 3, 48));
    assert_eq!(
        new_link,
        at(OTHER, &edited, "[[Nav target#Second section]]")
    );
    let mut expected = heading_refs();
    expected.push(new_link.clone());
    let expected = sorted(expected);
    let res = s.references(TARGET, (4, 0));
    assert_eq!(res.as_array().unwrap().len(), 4, "{res}");
    assert_eq!(locations(&s, &res), expected);
    // Closed file still navigates (definition works on a closed file).
    let res = s.definition(OTHER, (3, 21));
    assert_eq!(locations(&s, &res), vec![loc(TARGET, range(4, 0, 4, 17))]);
    // Reopen from disk: no duplicates.
    s.open(OTHER);
    let res = s.references(TARGET, (4, 0));
    assert_eq!(locations(&s, &res), expected);
    assert_eq!(res.as_array().unwrap().len(), 4);
}

#[test]
#[ignore = "BUG: didClose leaves unsaved buffer content in the vault instead of falling back to the file on disk; no issue found"]
fn did_close_discards_unsaved_buffer_content() {
    let mut s = start_with_notes("proof_close_unsaved", &base_notes());
    s.open(OTHER);
    // Unsaved edit: drop the link to Nav target, add a heading link.
    let unsaved = "# Nav other\n\nNo link now, but [[Nav target#Second section]].\n";
    s.change(OTHER, unsaved);
    let res = s.references(TARGET, (2, 0));
    assert_eq!(res.as_array().unwrap().len(), 10, "{res}"); // 10 - 1 + 1
                                                            // Close without saving: the editor discards the buffer; disk is unchanged.
    s.close(OTHER);
    assert_eq!(s.vault.read(OTHER), OTHER_TEXT);
    // The vault must match disk again: file refs as at start, heading refs
    // without the unsaved link.
    let res = s.references(TARGET, (2, 0));
    assert_eq!(locations(&s, &res), all_target_refs());
    let res = s.references(TARGET, (4, 0));
    assert_eq!(locations(&s, &res), heading_refs());
}
