//! Proof tests for section G (hover and code lens) of the claim list.
//!
//! Every test runs on a copy of the study vault plus a few notes written at
//! test time with unique names ("Hover target", "Linker one", ...), so the
//! only backlinks to them are the ones written here. File modification times
//! of those notes are set explicitly before the server starts.
//!
//! Hover backlinks (rewrite/v2, intentional change from main): grouped by
//! note, notes oldest first by mtime, lines in file order, and the hovered
//! link itself is not listed. main listed flat rows newest note first (links
//! within one note in reverse file order) including the hovered link. Code
//! lens locations keep main's order: newest first, reverse file order within
//! a note.

#[allow(unused_imports)]
use crate::harness::*;

use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

const TARGET_REL: &str = "Hover target.md";
const TARGET: &str = "# Hover target\n\nIntro line one.[^fn]\n\n## Section A\n\nAlpha paragraph. ^blk1\n\n## Section B\n\nBeta paragraph.\n\n[^fn]: Footnote body text.\n";

const ONE_REL: &str = "Linker one.md";
const ONE: &str = "See [[Hover target]] for context.\n";
const TWO_REL: &str = "Linker two.md";
const TWO: &str = "Read [[Hover target#Section A]] first.\nThen [[Hover target]] again.\n";
const THREE_REL: &str = "Linker three.md";
const THREE: &str = "Quote: [[Hover target#^blk1]]\nAlso [[Hover target#Section A]].\n";

const HOVER_SEP: &str = "\n\n`...`\n\n---\n\n# Backlinks\n\n";

/// Fixed point in time; mtimes are offsets (seconds) from it.
fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs)
}

fn set_mtime(vault: &TempVault, rel: &str, secs: u64) {
    let f = std::fs::File::options()
        .write(true)
        .open(vault.path(rel))
        .unwrap();
    f.set_modified(t(secs)).unwrap();
    drop(f);
    assert_eq!(
        std::fs::metadata(vault.path(rel))
            .unwrap()
            .modified()
            .unwrap(),
        t(secs)
    );
}

/// Study vault copy + the hover notes, mtimes: target 50, one 100, two 200,
/// three 300 (so hover backlinks list one, two, three).
fn hover_vault(name: &str, config: Option<&str>) -> Server {
    let vault = TempVault::new(name);
    vault.write(TARGET_REL, TARGET);
    vault.write(ONE_REL, ONE);
    vault.write(TWO_REL, TWO);
    vault.write(THREE_REL, THREE);
    set_mtime(&vault, TARGET_REL, 50);
    set_mtime(&vault, ONE_REL, 100);
    set_mtime(&vault, TWO_REL, 200);
    set_mtime(&vault, THREE_REL, 300);
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    Server::spawn(vault, Options::default())
}

/// Position one char inside `needle` (first occurrence).
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

/// Every backlink of the file, in hover display order: notes oldest first,
/// lines in file order. Each entry is (note, source line).
const FILE_BACKLINKS: [(&str, &str); 5] = [
    ("Linker one", "See [[Hover target]] for context."),
    ("Linker two", "Read [[Hover target#Section A]] first."),
    ("Linker two", "Then [[Hover target]] again."),
    ("Linker three", "Quote: [[Hover target#^blk1]]"),
    ("Linker three", "Also [[Hover target#Section A]]."),
];
const HEADING_BACKLINKS: [(&str, &str); 2] = [
    ("Linker two", "Read [[Hover target#Section A]] first."),
    ("Linker three", "Also [[Hover target#Section A]]."),
];
const BLOCK_BACKLINKS: [(&str, &str); 1] = [("Linker three", "Quote: [[Hover target#^blk1]]")];
const FOOTNOTE_BACKLINKS: [(&str, &str); 1] = [("Hover target", "Intro line one.[^fn]")];

/// Backlinks section for `entries` (already in display order) without the
/// `hovered` one (rewrite/v2 leaves the hovered link out), grouped by note.
fn backlinks(entries: &[(&str, &str)], hovered: Option<(&str, &str)>) -> String {
    let kept: Vec<&(&str, &str)> = entries.iter().filter(|e| Some(**e) != hovered).collect();
    if let Some(h) = hovered {
        assert_eq!(kept.len() + 1, entries.len(), "{h:?} is a backlink");
    }
    let mut groups: Vec<(&str, Vec<&str>)> = vec![];
    for &(note, line) in kept {
        match groups.last_mut() {
            Some((n, lines)) if *n == note => lines.push(line),
            _ => groups.push((note, vec![line])),
        }
    }
    backlink_groups(&groups)
}

fn hover_value(h: &Value) -> String {
    assert_eq!(h["contents"]["kind"], "markdown", "{h}");
    h["contents"]["value"].as_str().unwrap().to_string()
}

/// File preview with every backlink (no hovered link to leave out).
fn expected_file_hover() -> String {
    file_hover(None)
}

fn file_hover(hovered: Option<(&str, &str)>) -> String {
    format!(
        "`File Preview:`\n\n{TARGET}{HOVER_SEP}{}",
        backlinks(&FILE_BACKLINKS, hovered)
    )
}

fn section_a_preview() -> String {
    // Heading line + the next 10 lines (to EOF here).
    TARGET.split_inclusive('\n').skip(4).collect::<String>()
}

/// Heading preview with every heading backlink.
fn expected_heading_hover() -> String {
    heading_hover(None)
}

fn heading_hover(hovered: Option<(&str, &str)>) -> String {
    format!(
        "`Heading Preview:`\n\n{}{HOVER_SEP}{}",
        section_a_preview(),
        backlinks(&HEADING_BACKLINKS, hovered)
    )
}

/// Block preview with every block backlink.
fn expected_block_hover() -> String {
    block_hover(None)
}

fn block_hover(hovered: Option<(&str, &str)>) -> String {
    format!(
        "`Block Preview:`\n\nAlpha paragraph. ^blk1\n{HOVER_SEP}{}",
        backlinks(&BLOCK_BACKLINKS, hovered)
    )
}

fn footnote_hover(hovered: Option<(&str, &str)>) -> String {
    format!(
        "`Footnote Preview:`\n\n[^fn]: Footnote body text.\n{HOVER_SEP}{}",
        backlinks(&FOOTNOTE_BACKLINKS, hovered)
    )
}

// ---------------------------------------------------------------------------
// G1: hover on a reference
// ---------------------------------------------------------------------------

#[test]
fn proof_hover_on_references_file_heading_block_footnote_exact() {
    let mut s = hover_vault("ph_refs", None);
    s.open(ONE_REL);
    s.open(TWO_REL);
    s.open(THREE_REL);
    s.open(TARGET_REL);

    // File link: preview = first 14 lines (the whole 13-line note), backlinks
    // = every link into the file (incl. heading and block links) except the
    // hovered one, grouped by note, oldest note first, file order within a
    // note.
    let one_file = ("Linker one", "See [[Hover target]] for context.");
    let h = s.hover(ONE_REL, inside(ONE, "[[Hover target]]"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": file_hover(Some(one_file))}})
    );
    // Literal cross-checks of the value.
    assert!(
        hover_value(&h).starts_with("`File Preview:`\n\n# Hover target\n\nIntro line one.[^fn]\n")
    );
    assert!(hover_value(&h).ends_with(
        "\n\n# Backlinks\n\n### Linker two\n\n- Read [[Hover target#Section A]] first.\n- Then [[Hover target]] again.\n\n### Linker three\n\n- Quote: [[Hover target#^blk1]]\n- Also [[Hover target#Section A]]."
    ));

    // Same file link from another note: the same preview, and the backlinks
    // leave out that note's hovered link instead (main listed the hovered
    // link among its own backlinks, so both hovers were identical).
    let h2 = s.hover(TWO_REL, inside(TWO, "[[Hover target]]"));
    assert_eq!(
        hover_value(&h2),
        file_hover(Some(("Linker two", "Then [[Hover target]] again.")))
    );
    assert_ne!(hover_value(&h2), hover_value(&h));

    // Heading link: heading line + 10 following lines, only heading
    // backlinks, minus the hovered one.
    let h = s.hover(TWO_REL, inside(TWO, "[[Hover target#Section A]]"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": heading_hover(Some(HEADING_BACKLINKS[0]))}})
    );
    assert_eq!(
        hover_value(&h),
        "`Heading Preview:`\n\n## Section A\n\nAlpha paragraph. ^blk1\n\n## Section B\n\nBeta paragraph.\n\n[^fn]: Footnote body text.\n\n\n`...`\n\n---\n\n# Backlinks\n\n### Linker three\n\n- Also [[Hover target#Section A]]."
    );

    // Block link: the block's line only. Its one backlink is the hovered
    // link, so none are listed.
    let h = s.hover(THREE_REL, inside(THREE, "[[Hover target#^blk1]]"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": block_hover(Some(BLOCK_BACKLINKS[0]))}})
    );
    assert_eq!(
        hover_value(&h),
        "`Block Preview:`\n\nAlpha paragraph. ^blk1\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks"
    );

    // Footnote reference: the definition line; its one backlink (the usage
    // line) is the hovered reference, so none are listed.
    let h = s.hover(TARGET_REL, inside(TARGET, "[^fn]"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": footnote_hover(Some(FOOTNOTE_BACKLINKS[0]))}})
    );
    assert!(hover_value(&h).ends_with("# Backlinks\n\nNo Backlinks"));

    // Plain text next to a link is not a reference: null.
    assert_eq!(s.hover(ONE_REL, (0, 1)), Value::Null);
}

// ---------------------------------------------------------------------------
// G2: hover on the target itself
// ---------------------------------------------------------------------------

#[test]
#[ignore = "BUG: hover on a heading line returns null (referenceable hover disabled in bdd03882) though Features Index docs say headings/files can be hovered; no issue"]
fn proof_hover_on_heading_line_previews_heading_with_backlinks() {
    let mut s = hover_vault("ph_on_heading", None);
    s.open(TARGET_REL);
    let h = s.hover(TARGET_REL, inside(TARGET, "## Section A"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": expected_heading_hover()}})
    );
}

#[test]
#[ignore = "BUG: hover on a block line (on its ^id) returns null (referenceable hover disabled in bdd03882) though docs say referenceables can be hovered; no issue"]
fn proof_hover_on_block_id_previews_block_with_backlinks() {
    let mut s = hover_vault("ph_on_block", None);
    s.open(TARGET_REL);
    let h = s.hover(TARGET_REL, inside(TARGET, "^blk1"));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": expected_block_hover()}})
    );
}

#[test]
#[ignore = "BUG: hover on a file's body text returns null (referenceable hover disabled in bdd03882) though docs say files can be hovered; no issue"]
fn proof_hover_on_file_body_previews_file_with_backlinks() {
    let mut s = hover_vault("ph_on_file", None);
    s.open(TARGET_REL);
    // "Beta paragraph." is plain text: no heading/block/footnote under the
    // cursor, so the referenceable is the file itself.
    let h = s.hover(TARGET_REL, inside(TARGET, "Beta paragraph."));
    assert_eq!(
        h,
        json!({"contents": {"kind": "markdown", "value": expected_file_hover()}})
    );
}

/// What main actually returns on targets today (documents the BUG tests).
#[test]
fn proof_hover_on_targets_returns_null_on_main() {
    let mut s = hover_vault("ph_targets_null", None);
    s.open(TARGET_REL);
    for needle in ["## Section A", "^blk1", "Beta paragraph.", "# Hover target"] {
        assert_eq!(
            s.hover(TARGET_REL, inside(TARGET, needle)),
            Value::Null,
            "{needle}"
        );
    }
    // The footnote definition line is a target too.
    assert_eq!(
        s.hover(TARGET_REL, inside(TARGET, "[^fn]: Footnote")),
        Value::Null
    );
}

// ---------------------------------------------------------------------------
// G3: backlink order by modification time
// ---------------------------------------------------------------------------

/// rewrite/v2 orders hover backlinks oldest note first (main: newest first)
/// and leaves out the hovered link (here Order a's).
#[test]
fn proof_hover_backlinks_ordered_by_mtime_oldest_first() {
    let vault = TempVault::new("ph_mtime");
    vault.write("Order target.md", "# Order target\n\nBody.\n");
    // Names deliberately not in mtime order.
    let notes = ["Order a.md", "Order b.md", "Order c.md", "Order d.md"];
    for n in notes {
        let stem = n.trim_end_matches(".md");
        vault.write(n, &format!("{stem} links [[Order target]]\n"));
    }
    // c oldest, a, d, b newest.
    set_mtime(&vault, "Order c.md", 100);
    set_mtime(&vault, "Order a.md", 200);
    set_mtime(&vault, "Order d.md", 300);
    set_mtime(&vault, "Order b.md", 400);
    let mut s = Server::spawn(vault, Options::default());
    let a = s.open("Order a.md");
    let pos = inside(&a, "[[Order target]]");

    let expect = |order: &[&str]| {
        let groups: Vec<(&str, Vec<String>)> = order
            .iter()
            .map(|n| (*n, vec![format!("{n} links [[Order target]]")]))
            .collect();
        format!(
            "`File Preview:`\n\n# Order target\n\nBody.\n{HOVER_SEP}{}",
            backlink_groups(&groups)
        )
    };
    let h = s.hover("Order a.md", pos);
    assert_eq!(hover_value(&h), expect(&["Order c", "Order d", "Order b"]));
    // Literal cross-check of the grouped layout.
    assert!(hover_value(&h).ends_with(
        "# Backlinks\n\n### Order c\n\n- Order c links [[Order target]]\n\n### Order d\n\n- Order d links [[Order target]]\n\n### Order b\n\n- Order b links [[Order target]]"
    ));

    // Re-stamp the files (reversed) and report the change the way an editor's
    // file watcher does. v2 caches each file's mtime in the index and refreshes
    // it on file events (main stat'ed every backlink on every request).
    set_mtime(&s.vault, "Order b.md", 100);
    set_mtime(&s.vault, "Order d.md", 200);
    set_mtime(&s.vault, "Order a.md", 300);
    set_mtime(&s.vault, "Order c.md", 400);
    let changes = ["Order b.md", "Order d.md", "Order a.md", "Order c.md"]
        .iter()
        .map(|f| json!({"uri": s.uri(f), "type": 2}))
        .collect();
    s.watched_files_changed(changes);
    let h = s.hover("Order a.md", pos);
    assert_eq!(hover_value(&h), expect(&["Order b", "Order d", "Order c"]));

    // Code lens locations keep main's order: newest first (the reverse of
    // the hover order, with the hovered note included).
    s.open("Order target.md");
    let lenses = s.code_lens("Order target.md");
    assert_eq!(lenses.len(), 1, "{lenses:#?}");
    let locs: Vec<Value> = ["Order c.md", "Order a.md", "Order d.md", "Order b.md"]
        .iter()
        .map(|n| json!({"uri": s.uri(n), "range": range(0, 14, 0, 30)}))
        .collect();
    assert_eq!(
        lenses[0]["command"]["arguments"][0]["locations"],
        json!(locs)
    );
}

// ---------------------------------------------------------------------------
// G4: hover = false
// ---------------------------------------------------------------------------

#[test]
fn proof_hover_false_disables_hover_true_enables() {
    // Control: hover = true gives the exact preview (without the hovered
    // link among the backlinks).
    let mut on = hover_vault("ph_cfg_on", Some("hover = true\n"));
    on.open(ONE_REL);
    assert_eq!(
        hover_value(&on.hover(ONE_REL, inside(ONE, "[[Hover target]]"))),
        file_hover(Some(FILE_BACKLINKS[0]))
    );
    drop(on);

    let mut s = hover_vault("ph_cfg_off", Some("hover = false\n"));
    s.open(ONE_REL);
    s.open(TWO_REL);
    s.open(THREE_REL);
    s.open(TARGET_REL);
    let cases = [
        (ONE_REL, inside(ONE, "[[Hover target]]")),
        (TWO_REL, inside(TWO, "[[Hover target#Section A]]")),
        (THREE_REL, inside(THREE, "[[Hover target#^blk1]]")),
        (TARGET_REL, inside(TARGET, "[^fn]")),
    ];
    for (rel, pos) in cases {
        let resp = s.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": s.uri(rel)}, "position": position(pos.0, pos.1)}),
        );
        assert!(resp.get("error").is_none(), "{resp}");
        assert_eq!(resp["result"], Value::Null, "{rel} {pos:?}");
    }
    // Other features still work on the same link.
    let def = s.definition(ONE_REL, inside(ONE, "[[Hover target]]"));
    assert_eq!(
        def,
        json!([{"uri": s.uri(TARGET_REL), "range": range(0, 0, 0, 1)}])
    );
}

// ---------------------------------------------------------------------------
// G5 / G6: code lens counts for files and headings
// ---------------------------------------------------------------------------

fn lens(s: &Server, title: &str, r: Value, locs: &[(&str, Value)]) -> Value {
    json!({
        "range": r,
        "command": {
            "title": title,
            "command": "moxide.findReferences",
            "arguments": [{
                "uri": s.uri(TARGET_REL),
                "position": r["start"],
                "locations": locs.iter().map(|(rel, r)| json!({"uri": s.uri(rel), "range": r})).collect::<Vec<_>>(),
            }],
        },
    })
}

/// Strip `data: null` so lenses compare as plain objects, and keep only the
/// command-argument fields under test (`uri`, `position`, `locations`): extra
/// fields a build may add (perf/large-file-indexing adds `kind`) are not part
/// of the claim.
fn normalize(lenses: Vec<Value>) -> Vec<Value> {
    lenses
        .into_iter()
        .map(|mut l| {
            if l.get("data").is_some_and(|d| d.is_null()) {
                l.as_object_mut().unwrap().remove("data");
            }
            if let Some(args) = l
                .pointer_mut("/command/arguments")
                .and_then(|a| a.as_array_mut())
            {
                for a in args.iter_mut().filter_map(|a| a.as_object_mut()) {
                    a.retain(|k, _| matches!(k.as_str(), "uri" | "position" | "locations"));
                }
            }
            l
        })
        .collect()
}

#[test]
fn proof_code_lens_file_heading_block_footnote_counts_exact() {
    let mut s = hover_vault("ph_lens", None);
    s.open(TARGET_REL);
    let got = normalize(s.code_lens(TARGET_REL));

    let one_file = range_of(ONE, "[[Hover target]]");
    let two_head = range_of(TWO, "[[Hover target#Section A]]");
    let two_file = range_of(TWO, "[[Hover target]]");
    let three_blk = range_of(THREE, "[[Hover target#^blk1]]");
    let three_head = range_of(THREE, "[[Hover target#Section A]]");
    // Literal cross-checks of the derived ranges.
    assert_eq!(one_file, range(0, 4, 0, 20));
    assert_eq!(two_head, range(0, 5, 0, 31));
    assert_eq!(three_blk, range(0, 7, 0, 29));

    let expected = vec![
        // File: every link into it, newest note first and, within a note,
        // last link first (the mtime sort is reversed as a whole).
        lens(
            &s,
            "5 references to file ",
            range(0, 0, 0, 1),
            &[
                (THREE_REL, three_head.clone()),
                (THREE_REL, three_blk.clone()),
                (TWO_REL, two_file),
                (TWO_REL, two_head.clone()),
                (ONE_REL, one_file),
            ],
        ),
        // Heading with 2 links; "## Section B" and "# Hover target" have none
        // and get no lens.
        lens(
            &s,
            "2 references",
            range(4, 0, 4, 12),
            &[(THREE_REL, three_head), (TWO_REL, two_head)],
        ),
        lens(
            &s,
            "1 reference",
            range(6, 17, 6, 22),
            &[(THREE_REL, three_blk)],
        ),
        lens(
            &s,
            "1 reference",
            range(12, 0, 12, 26),
            &[(TARGET_REL, range(2, 15, 2, 20))],
        ),
    ];
    assert_eq!(got, expected, "{got:#?}");
    assert_eq!(range_of(TARGET, "## Section A"), range(4, 0, 4, 12));
    assert_eq!(range_of(TARGET, "^blk1"), range(6, 17, 6, 22));

    // A note nobody links to has no lenses at all.
    s.open(ONE_REL);
    assert_eq!(s.code_lens(ONE_REL), Vec::<Value>::new());
}

#[test]
fn proof_code_lens_single_file_reference_title() {
    let vault = TempVault::new("ph_lens_single");
    vault.write("Solo target.md", "# Solo target\n\n## Part\n\nText.\n");
    vault.write("Solo linker.md", "Only [[Solo target]] here.\n");
    let mut s = Server::spawn(vault, Options::default());
    s.open("Solo target.md");
    let got = normalize(s.code_lens("Solo target.md"));
    assert_eq!(
        got,
        vec![json!({
            "range": range(0, 0, 0, 1),
            "command": {
                "title": "1 reference to file",
                "command": "moxide.findReferences",
                "arguments": [{
                    "uri": s.uri("Solo target.md"),
                    "position": position(0, 0),
                    "locations": [{"uri": s.uri("Solo linker.md"), "range": range(0, 5, 0, 20)}],
                }],
            },
        })]
    );
}

// ---------------------------------------------------------------------------
// G7: code lens counts update after edits
// ---------------------------------------------------------------------------

#[test]
fn proof_code_lens_counts_follow_buffer_and_disk_edits() {
    let mut s = hover_vault("ph_lens_edit", None);
    s.open(TARGET_REL);
    s.open(ONE_REL);
    s.open(THREE_REL);
    let titles = |s: &mut Server| -> Vec<(String, Value)> {
        s.code_lens(TARGET_REL)
            .into_iter()
            .map(|l| {
                (
                    l["command"]["title"].as_str().unwrap().to_string(),
                    l["range"].clone(),
                )
            })
            .collect()
    };
    let t = |x: &str, r: Value| (x.to_string(), r);
    assert_eq!(
        titles(&mut s),
        vec![
            t("5 references to file ", range(0, 0, 0, 1)),
            t("2 references", range(4, 0, 4, 12)),
            t("1 reference", range(6, 17, 6, 22)),
            t("1 reference", range(12, 0, 12, 26)),
        ]
    );

    // 1. Buffer edit (didChange, not saved): add a Section B link.
    let one2 = format!("{ONE}And [[Hover target#Section B]].\n");
    s.change(ONE_REL, &one2);
    assert_eq!(
        titles(&mut s),
        vec![
            t("6 references to file ", range(0, 0, 0, 1)),
            t("2 references", range(4, 0, 4, 12)),
            t("1 reference", range(8, 0, 8, 12)),
            t("1 reference", range(6, 17, 6, 22)),
            t("1 reference", range(12, 0, 12, 26)),
        ]
    );
    let sec_b = s
        .code_lens(TARGET_REL)
        .into_iter()
        .find(|l| l["range"] == range(8, 0, 8, 12))
        .unwrap();
    assert_eq!(
        sec_b["command"]["arguments"][0]["locations"],
        json!([{"uri": s.uri(ONE_REL), "range": range(1, 4, 1, 30)}])
    );

    // 2. Buffer edit removing both links from Linker three.
    s.change(THREE_REL, "Quote: nothing\n");
    assert_eq!(
        titles(&mut s),
        vec![
            t("4 references to file ", range(0, 0, 0, 1)),
            t("1 reference", range(4, 0, 4, 12)),
            t("1 reference", range(8, 0, 8, 12)),
            t("1 reference", range(12, 0, 12, 26)),
        ]
    );

    // 3. A new note written on disk, reported by the file watcher. The
    // editor has saved the two edited buffers first (the rebuild re-reads
    // every file from disk; see the BUG test below for unsaved buffers).
    s.save(ONE_REL);
    s.save(THREE_REL);
    s.vault
        .write("Linker four.md", "Four: [[Hover target#^blk1]]\n");
    let uri = s.uri("Linker four.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);
    assert_eq!(
        titles(&mut s),
        vec![
            t("5 references to file ", range(0, 0, 0, 1)),
            t("1 reference", range(4, 0, 4, 12)),
            t("1 reference", range(8, 0, 8, 12)),
            t("1 reference", range(6, 17, 6, 22)),
            t("1 reference", range(12, 0, 12, 26)),
        ]
    );
    let blk = s
        .code_lens(TARGET_REL)
        .into_iter()
        .find(|l| l["range"] == range(6, 17, 6, 22))
        .unwrap();
    assert_eq!(
        blk["command"]["arguments"][0]["locations"],
        json!([{"uri": uri, "range": range(0, 6, 0, 28)}])
    );
}

#[test]
fn proof_code_lens_counts_survive_rebuild_with_unsaved_buffers() {
    let mut s = hover_vault("ph_lens_unsaved", None);
    s.open(TARGET_REL);
    s.open(ONE_REL);
    s.open(THREE_REL);
    // Unsaved buffer edits: +1 Section B link, -2 links in Linker three.
    s.change(ONE_REL, &format!("{ONE}And [[Hover target#Section B]].\n"));
    s.change(THREE_REL, "Quote: nothing\n");
    // An unrelated note is created on disk and reported by the watcher.
    s.vault.write("Unrelated note.md", "Nothing here.\n");
    let uri = s.uri("Unrelated note.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);
    let titles: Vec<(String, Value)> = s
        .code_lens(TARGET_REL)
        .into_iter()
        .map(|l| {
            (
                l["command"]["title"].as_str().unwrap().to_string(),
                l["range"].clone(),
            )
        })
        .collect();
    // Expected: the buffers still count. Main: `5 references to file `,
    // `2 references` (Section A), block `1 reference`, no Section B lens.
    assert_eq!(
        titles,
        vec![
            ("4 references to file ".to_string(), range(0, 0, 0, 1)),
            ("1 reference".to_string(), range(4, 0, 4, 12)),
            ("1 reference".to_string(), range(8, 0, 8, 12)),
            ("1 reference".to_string(), range(12, 0, 12, 26)),
        ]
    );
}
