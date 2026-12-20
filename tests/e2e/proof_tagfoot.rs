//! Proof tests for section D of the feature claims: tag, footnote and callout
//! completion (claims D1-D11).
//!
//! Every interactive test types one character per didChange, requests
//! completion after each keystroke, checks that response, applies the chosen
//! item the way an editor does and checks the exact resulting buffer.
//! Extra notes are written into the per-test temp vault copy only.

use crate::harness::*;
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
const SCRATCH_TEXT: &str = "Study plan for the week.\n\n\n";

/// Notes with body tags, nested two and three levels deep. The tags sit on
/// lines 5-7 so they never cover the Scratch.md cursor (line 2): see
/// `bug_tag_completion_drops_other_files_tags_at_cursor_position`.
const GARDEN_A: &str = "# Garden A\n\nNotes.\n\n\nPlanted basil today #garden/herbs and more.\n\nGeneral note #garden\n";
const GARDEN_B: &str =
    "# Garden B\n\nNotes.\n\n\nTomatoes #garden/veg/tomato ripening.\nAlso #garden/herbs again.\n";

/// Two notes with footnotes; both define `[^1]` with different text.
const FOOT_A: &str = "# Footnotes A\n\nA claim needs support.\n\n[^1]: First source, page 12.\n[^2]: Second source, page 40.\n";
const FOOT_B: &str =
    "# Footnotes B\n\nOther claim.[^1]\n\n[^other]: In another file.\n[^1]: B's own first.\n";

/// Every tag in the study vault (+ empty Scratch.md), body and frontmatter.
const STUDY_TAGS: [&str; 16] = [
    "ct/basics",
    "ct/adjunctions",
    "ct/homological",
    "ct/monoidal",
    "ct/limits",
    "ct/higher",
    "ct/monads",
    "ct/topos",
    "exam-prep",
    "question",
    "daily",
    "review",
    "moc",
    "reading-list",
    "exercises",
    "code",
];

/// Every callout type the server defines (src/completion/callout_completer.rs),
/// in definition order, with its alias label detail.
const ALL_CALLOUTS: [(&str, Option<&str>); 27] = [
    ("note", None),
    ("abstract", None),
    ("summary", Some("alias of Abstract")),
    ("tldr", Some("alias of Abstract")),
    ("info", None),
    ("todo", None),
    ("tip", None),
    ("hint", Some("alias of Tip")),
    ("important", Some("alias of Tip")),
    ("success", None),
    ("check", Some("alias of Success")),
    ("done", Some("alias of Success")),
    ("question", None),
    ("help", Some("alias of Question")),
    ("faq", Some("alias of Question")),
    ("warning", None),
    ("caution", Some("alias of Warning")),
    ("attention", Some("alias of Warning")),
    ("failure", None),
    ("fail", Some("alias of Failure")),
    ("missing", Some("alias of Failure")),
    ("danger", None),
    ("error", Some("alias of Danger")),
    ("bug", None),
    ("example", None),
    ("quote", None),
    ("cite", Some("alias of Quote")),
];

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn start_with(name: &str, config: Option<&'static str>, extra: &[(&str, &str)]) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    for (rel, text) in extra {
        vault.write(rel, text);
    }
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    s
}

fn start(name: &str) -> Server {
    start_with(name, None, &[])
}

struct Step {
    text: String,
    cursor: (u32, u32),
    resp: Value,
}

fn raw_completion(s: &mut Server, rel: &str, pos: (u32, u32)) -> Value {
    let uri = s.uri(rel);
    s.call(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": position(pos.0, pos.1)}),
    )
}

/// Type `typed` at `at` (one didChange per keystroke), requesting completion
/// after every keystroke.
fn type_steps(s: &mut Server, rel: &str, at: (u32, u32), typed: &str) -> Vec<Step> {
    let mut steps = vec![];
    s.type_text(rel, at, typed, |srv, text, cursor| {
        let resp = raw_completion(srv, rel, cursor);
        steps.push(Step {
            text: text.to_string(),
            cursor,
            resp,
        });
    });
    steps
}

fn items_of(resp: &Value) -> Vec<Value> {
    match resp {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        o => o["items"].as_array().cloned().unwrap_or_default(),
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn sorted_labels(items: &[Value]) -> Vec<String> {
    sorted(labels(items))
}

fn strs(v: &[&str]) -> Vec<String> {
    sorted(v.iter().map(|s| s.to_string()).collect())
}

/// Single-atom smart-case fuzzy match (nucleo): `pat` is a subsequence of `hay`.
fn fuzzy(pat: &str, hay: &str) -> bool {
    let mut h = hay.chars().flat_map(|c| c.to_lowercase());
    pat.chars()
        .flat_map(|c| c.to_lowercase())
        .all(|p| h.any(|c| c == p))
}

/// Line text up to the cursor.
fn typed_on_line(step: &Step) -> String {
    step.text
        .lines()
        .nth(step.cursor.0 as usize)
        .unwrap_or("")
        .chars()
        .take(step.cursor.1 as usize)
        .collect()
}

/// The full tag item the server must send (everything except sortText and
/// documentation, which are checked separately).
fn expected_tag_item(label: &str, refs: usize, line: u32, start: u32, end: u32) -> Value {
    json!({
        "label": label,
        "kind": 14,
        "filterText": format!("#{label}"),
        "labelDetails": {"detail": if refs == 1 { "1 reference".to_string() } else { format!("{refs} references") }},
        "textEdit": {"range": range(line, start, line, end), "newText": format!("#{label}")},
    })
}

fn strip(item: &Value, keys: &[&str]) -> Value {
    let mut v = item.clone();
    for k in keys {
        v.as_object_mut().unwrap().remove(*k);
    }
    v
}

/// Tag documentation = "No Preview" + the backlinks section (one item per
/// use of the tag). The header is compared exactly; returns the section.
fn split_tag_doc(item: &Value) -> String {
    assert_eq!(item["documentation"]["kind"], json!("markdown"));
    let doc = item["documentation"]["value"].as_str().unwrap();
    let header = format!("No Preview{BACKLINKS_SEP}");
    assert!(doc.starts_with(&header), "{doc:?}");
    doc[header.len()..].to_string()
}

/// A use of a tag: (note rel path, its line number in `text`, the line).
fn backlink(rel: &str, text: &str, line: &str) -> (String, u32, String) {
    let ln = pos_of(text, &format!("{line}\n")).0;
    (rel.to_string(), ln, line.to_string())
}

/// Expected backlinks section for tag uses: rewrite/v2 groups them by note,
/// notes oldest first (file mtime; equal mtimes by path), lines in file
/// order (main: flat rows, newest note first).
fn tag_backlinks(s: &Server, uses: &[(String, u32, String)]) -> String {
    order_backlinks(s.root(), uses, "%Y-%m-%d")
}

fn callout_item(
    label: &str,
    detail: Option<&str>,
    prefix_text: &str,
    line: u32,
    ch: u32,
    depth: usize,
) -> Value {
    let p = "> ".repeat(depth);
    let mut v = json!({
        "label": label,
        "kind": 15,
        "insertTextFormat": 2,
        "filterText": format!("{prefix_text}{label}"),
        "textEdit": {
            "range": range(line, 0, line, ch),
            "newText": format!("{p}[!{label}] ${{1:Title}}\n{p}${{2:Description}}"),
        },
    });
    if let Some(d) = detail {
        v["labelDetails"] = json!({"detail": d});
    }
    v
}

// ---------------------------------------------------------------------------
// D1 tag completion from a `#` prefix
// ---------------------------------------------------------------------------

/// D1: typing `#rea` offers existing vault tags, narrowing by fuzzy match at
/// each keystroke; the final list is exactly `reading-list` (a frontmatter
/// tag) and accepting it yields `#reading-list`.
#[test]
fn tag_hash_prefix_completes_existing_tags() {
    let mut s = start("tf_tag_prefix");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#rea");
    for step in &steps {
        assert_eq!(step.resp["isIncomplete"], json!(true));
        let typed = typed_on_line(step);
        let filter = &typed[1..];
        let items = items_of(&step.resp);
        let expected: Vec<&str> = STUDY_TAGS
            .iter()
            .copied()
            .filter(|t| fuzzy(filter, t))
            .collect();
        assert_eq!(sorted_labels(&items), strs(&expected), "after {typed:?}");
        for it in &items {
            let label = it["label"].as_str().unwrap();
            assert_eq!(it["kind"], json!(14), "{label}");
            assert_eq!(it["filterText"], json!(format!("#{label}")));
            assert_eq!(
                it["textEdit"],
                json!({"range": range(2, 0, 2, step.cursor.1), "newText": format!("#{label}")})
            );
        }
    }
    // `#` alone: all 16 tags, each once.
    assert_eq!(items_of(&steps[0].resp).len(), 16);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["reading-list"]);
    assert_eq!(
        strip(&items[0], &["sortText", "documentation"]),
        expected_tag_item("reading-list", 1, 2, 0, 4)
    );
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#reading-list\n");
}

/// D1: completing a tag in the middle of prose replaces only the `#partial`
/// span, keeping the text before and after.
#[test]
fn tag_completion_mid_sentence() {
    let mut s = start_with(
        "tf_tag_mid",
        None,
        &[(SCRATCH, "Study plan for the week.\n\nRevise  today.\n")],
    );
    let steps = type_steps(&mut s, SCRATCH, (2, 7), "#revi");
    let last = steps.last().unwrap();
    assert_eq!(
        last.text,
        "Study plan for the week.\n\nRevise #revi today.\n"
    );
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["review"]);
    assert_eq!(
        strip(&items[0], &["sortText", "documentation"]),
        expected_tag_item("review", 100, 2, 7, 12)
    );
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\nRevise #review today.\n"
    );
}

// ---------------------------------------------------------------------------
// D2 nested tags
// ---------------------------------------------------------------------------

/// D2: `#garden/` offers the nested tags `garden/herbs` and
/// `garden/veg/tomato` (and the parent `garden`, which fuzzy-matches);
/// `#garden/veg/` narrows to the three-level tag and accepting it inserts the
/// full nested path. The parent's reference count includes its subtags.
#[test]
fn nested_tag_completion() {
    let mut s = start_with(
        "tf_tag_nested",
        None,
        &[("Garden A.md", GARDEN_A), ("Garden B.md", GARDEN_B)],
    );
    let garden_tags = ["garden", "garden/herbs", "garden/veg/tomato"];
    let all: Vec<&str> = STUDY_TAGS.iter().copied().chain(garden_tags).collect();
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#garden/veg/");
    for step in &steps {
        let typed = typed_on_line(step);
        let filter = &typed[1..];
        let expected: Vec<&str> = all.iter().copied().filter(|t| fuzzy(filter, t)).collect();
        let items = items_of(&step.resp);
        assert_eq!(sorted_labels(&items), strs(&expected), "after {typed:?}");
    }
    let at_slash = &steps[7];
    assert_eq!(typed_on_line(at_slash), "#garden/");
    let items = items_of(&at_slash.resp);
    assert_eq!(
        sorted_labels(&items),
        strs(&["garden/herbs", "garden/veg/tomato"])
    );
    for (label, refs) in [("garden/herbs", 2), ("garden/veg/tomato", 1)] {
        assert_eq!(
            strip(find_item(&items, label), &["sortText", "documentation"]),
            expected_tag_item(label, refs, 2, 0, 8)
        );
    }
    // `#garden` (before the slash): the parent counts its subtags' uses:
    // #garden/herbs x2, #garden/veg/tomato, #garden, plus the half-typed
    // `#garden` in the Scratch buffer itself = 5.
    let items = items_of(&steps[6].resp);
    assert_eq!(
        strip(find_item(&items, "garden"), &["sortText", "documentation"]),
        expected_tag_item("garden", 5, 2, 0, 7)
    );
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["garden/veg/tomato"]);
    assert_eq!(
        strip(&items[0], &["sortText", "documentation"]),
        expected_tag_item("garden/veg/tomato", 1, 2, 0, 12)
    );
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#garden/veg/tomato\n");
}

/// D2 on study-vault frontmatter tags: `#ct/mo` offers exactly the two `ct/`
/// subtags matching `mo`.
#[test]
fn nested_frontmatter_tag_completion() {
    let mut s = start("tf_tag_ct_mo");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#ct/mo");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(
        sorted_labels(&items),
        strs(&["ct/homological", "ct/monads", "ct/monoidal"])
    );
    let n = occurrences(&s, &["ct/monoidal"]).len();
    assert_eq!(n, 8);
    assert_eq!(
        strip(
            find_item(&items, "ct/monoidal"),
            &["sortText", "documentation"]
        ),
        expected_tag_item("ct/monoidal", n, 2, 0, 6)
    );
    let applied = apply_completion(&last.text, find_item(&items, "ct/monoidal"), last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#ct/monoidal\n");
}

// ---------------------------------------------------------------------------
// D3 tag documentation lists uses
// ---------------------------------------------------------------------------

/// D3: each tag item's `documentation` lists every use of the tag (file and
/// line), and the parent tag's list includes its subtags' uses.
#[test]
fn tag_completion_documentation_lists_uses() {
    let mut s = start_with(
        "tf_tag_doc",
        None,
        &[("Garden A.md", GARDEN_A), ("Garden B.md", GARDEN_B)],
    );
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#garden");
    let items = items_of(&steps.last().unwrap().resp);
    let herbs = [
        backlink(
            "Garden A.md",
            GARDEN_A,
            "Planted basil today #garden/herbs and more.",
        ),
        backlink("Garden B.md", GARDEN_B, "Also #garden/herbs again."),
    ];
    let tomato = backlink(
        "Garden B.md",
        GARDEN_B,
        "Tomatoes #garden/veg/tomato ripening.",
    );
    let general = backlink("Garden A.md", GARDEN_A, "General note #garden");

    let section = split_tag_doc(find_item(&items, "garden/herbs"));
    assert_eq!(section, tag_backlinks(&s, &herbs));
    assert_eq!(parse_backlinks(&section).len(), 2, "one group per note");
    let section = split_tag_doc(find_item(&items, "garden/veg/tomato"));
    assert_eq!(section, tag_backlinks(&s, std::slice::from_ref(&tomato)));
    let section = split_tag_doc(find_item(&items, "garden"));
    let mut all = herbs.to_vec();
    all.push(tomato);
    all.push(general);
    // The half-typed `#garden` in the Scratch buffer is itself a use.
    let scratch = steps.last().unwrap().text.clone();
    all.push(backlink(SCRATCH, &scratch, "#garden"));
    assert_eq!(section, tag_backlinks(&s, &all));
    // Garden A and Garden B each form one group with both of their lines.
    let groups = parse_backlinks(&section);
    assert_eq!(groups.len(), 3, "{section:?}");
    for (note, n) in [("Garden A", 2), ("Garden B", 2), ("Scratch", 1)] {
        let g = groups.iter().find(|(t, _)| t == note).unwrap();
        assert_eq!(g.1.len(), n, "{note}: {section:?}");
    }
    // Exact full string where the order is fixed (single use).
    assert_eq!(
        find_item(&items, "garden/veg/tomato")["documentation"],
        json!({"kind": "markdown", "value": "No Preview\n\n`...`\n\n---\n\n# Backlinks\n\n### Garden B\n\n- Tomatoes #garden/veg/tomato ripening."})
    );

    // Frontmatter tag of the study vault.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#rea");
    let items = items_of(&steps.last().unwrap().resp);
    assert_eq!(
        find_item(&items, "reading-list")["documentation"],
        json!({"kind": "markdown", "value": "No Preview\n\n`...`\n\n---\n\n# Backlinks\n\n### Reading list\n\n- tags: [reading-list]"})
    );
}

// ---------------------------------------------------------------------------
// D4-D6 footnotes
// ---------------------------------------------------------------------------

fn footnote_doc(def_line: &str, backlinks: &str) -> Value {
    json!({"kind": "markdown", "value": format!("`Footnote Preview:`\n\n{def_line}\n\n\n`...`\n\n---\n\n# Backlinks\n\n{backlinks}")})
}

/// D4: `[` offers the footnotes defined in the ACTIVE file only. Both notes
/// define `[^1]` (with different text) and are open; each file sees its own
/// footnotes and never the other's (`^other`, `^2`, the study vault's
/// `^cat`/`^proof`/`^src`). A note without footnotes gets an empty list.
#[test]
fn footnote_completion_active_file_only() {
    let mut s = start_with(
        "tf_foot_scope",
        None,
        &[("Footnotes A.md", FOOT_A), ("Footnotes B.md", FOOT_B)],
    );
    let a = s.open("Footnotes A.md");
    let b = s.open("Footnotes B.md");

    let (l, c) = pos_of(&a, "A claim needs support.");
    let steps = type_steps(&mut s, "Footnotes A.md", (l, c + 22), "[");
    assert_eq!(steps[0].resp["isIncomplete"], json!(true));
    let items = items_of(&steps[0].resp);
    assert_eq!(labels(&items).len(), 2);
    assert_eq!(sorted_labels(&items), strs(&["^1", "^2"]));
    assert_eq!(
        find_item(&items, "^1")["documentation"],
        footnote_doc("[^1]: First source, page 12.", "No Backlinks")
    );
    assert_eq!(
        find_item(&items, "^1")["filterText"],
        json!("^1[^1]: First source, page 12.\n")
    );
    s.change("Footnotes A.md", &a);

    let (l, c) = pos_of(&b, "Other claim.[^1]");
    let steps = type_steps(&mut s, "Footnotes B.md", (l, c + 16), " [");
    let items = items_of(&steps[1].resp);
    assert_eq!(sorted_labels(&items), strs(&["^1", "^other"]));
    // B's ^1 is B's own definition (with its in-file use as backlink).
    assert_eq!(
        find_item(&items, "^1")["documentation"],
        footnote_doc(
            "[^1]: B's own first.",
            &backlink_groups(&[("Footnotes B", vec!["Other claim.[^1] ["])])
        )
    );

    // The study vault's Functor note: only its own ^cat.
    let functor = s.open("Functor.md");
    let line = "- Every [[Monoid]] homomorphism is a functor between one-object categories.";
    let (l, c) = pos_of(&functor, line);
    let steps = type_steps(
        &mut s,
        "Functor.md",
        (l, c + line.chars().count() as u32),
        "[",
    );
    assert_eq!(labels(&items_of(&steps[0].resp)), vec!["^cat"]);

    // No footnotes in Scratch: an empty list, nothing from other files.
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "x[");
    assert_eq!(steps[1].resp, json!({"isIncomplete": true, "items": []}));
}

/// D5: accept `^1` after `[`, close the bracket: the buffer reads `[^1]` and
/// go-to-definition on it lands on the active file's `[^1]:` definition (not
/// the other note's `[^1]`).
#[test]
fn footnote_accept_resolves_to_definition() {
    let mut s = start_with(
        "tf_foot_def",
        None,
        &[("Footnotes A.md", FOOT_A), ("Footnotes B.md", FOOT_B)],
    );
    let a = s.open("Footnotes A.md");
    let (l, c) = pos_of(&a, "A claim needs support.");
    let at = (l, c + 22);
    let steps = type_steps(&mut s, "Footnotes A.md", at, "[");
    let items = items_of(&steps[0].resp);
    let item = find_item(&items, "^1");
    assert_eq!(item["kind"], json!(18));
    assert!(item.get("textEdit").is_none_or(|t| t.is_null()));
    assert!(item.get("insertText").is_none_or(|t| t.is_null()));
    let applied = apply_completion(&steps[0].text, item, steps[0].cursor);
    s.change("Footnotes A.md", &applied);
    let end = type_steps(&mut s, "Footnotes A.md", (l, at.1 + 3), "]");
    let expected = FOOT_A.replacen("A claim needs support.", "A claim needs support.[^1]", 1);
    assert_eq!(end[0].text, expected);
    assert_eq!(
        s.text("Footnotes A.md"),
        "# Footnotes A\n\nA claim needs support.[^1]\n\n[^1]: First source, page 12.\n[^2]: Second source, page 40.\n"
    );
    for ch in [at.1, at.1 + 1, at.1 + 2, at.1 + 3] {
        let d = s.definition("Footnotes A.md", (l, ch));
        assert_eq!(
            locations(&s, &d),
            vec![loc(
                "Footnotes A.md",
                range_of(&expected, "[^1]: First source, page 12.")
            )],
            "definition at char {ch}"
        );
    }
    assert_eq!(
        range_of(&expected, "[^1]: First source, page 12."),
        range(4, 0, 4, 28)
    );
}

/// D6: the footnote item's `documentation` shows the footnote text; after the
/// footnote is used, its use appears under Backlinks.
#[test]
fn footnote_completion_documentation_shows_text() {
    let mut s = start_with(
        "tf_foot_doc",
        None,
        &[("Footnotes A.md", FOOT_A), ("Footnotes B.md", FOOT_B)],
    );
    let a = s.open("Footnotes A.md");
    let (l, c) = pos_of(&a, "A claim needs support.");
    let steps = type_steps(&mut s, "Footnotes A.md", (l, c + 22), "[");
    let items = items_of(&steps[0].resp);
    assert_eq!(
        find_item(&items, "^1")["documentation"],
        footnote_doc("[^1]: First source, page 12.", "No Backlinks")
    );
    assert_eq!(
        find_item(&items, "^2")["documentation"],
        footnote_doc("[^2]: Second source, page 40.", "No Backlinks")
    );
    // Use ^2, then complete again on the next line.
    let used = FOOT_A.replacen("A claim needs support.", "A claim needs support.[^2]\n", 1);
    s.change("Footnotes A.md", &used);
    let steps = type_steps(&mut s, "Footnotes A.md", (l + 1, 0), "[");
    let items = items_of(&steps[0].resp);
    assert_eq!(
        find_item(&items, "^2")["documentation"],
        footnote_doc(
            "[^2]: Second source, page 40.",
            &backlink_groups(&[("Footnotes A", vec!["A claim needs support.[^2]"])])
        )
    );
    assert_eq!(
        find_item(&items, "^1")["documentation"],
        footnote_doc("[^1]: First source, page 12.", "No Backlinks")
    );
}

// ---------------------------------------------------------------------------
// D7-D9 callouts
// ---------------------------------------------------------------------------

/// D7 (bug): `> ` must offer every callout type and alias the server defines
/// (27), each with its alias label detail.
#[test]
fn bug_callout_completion_offers_every_type_and_alias() {
    let mut s = start("tf_callout_all");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let expected: Vec<Value> = ALL_CALLOUTS
        .iter()
        .map(|(l, d)| callout_item(l, *d, "> ", 2, 2, 1))
        .collect();
    let got: Vec<Value> = items.iter().map(|i| strip(i, &["sortText"])).collect();
    assert_eq!(
        labels(&items),
        ALL_CALLOUTS
            .iter()
            .map(|(l, _)| l.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(got, expected);
}

/// D7 (what main offers): the first 20 defined callouts, exactly, types and
/// aliases with their `alias of <Type>` detail.
#[test]
fn callout_completion_types_and_aliases_offered_on_main() {
    let mut s = start("tf_callout_20");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    // Main sends the first 20 (truncation bug, pinned by the ignored
    // bug_callout_completion_offers_every_type_and_alias); the fix sends all 27.
    // Either way the items are exactly a prefix of the defined list.
    assert!(
        items.len() == 20 || items.len() == ALL_CALLOUTS.len(),
        "{}",
        items.len()
    );
    let expected: Vec<Value> = ALL_CALLOUTS[..items.len()]
        .iter()
        .map(|(l, d)| callout_item(l, *d, "> ", 2, 2, 1))
        .collect();
    assert_eq!(items, expected);
    assert_eq!(last.resp["isIncomplete"], json!(true));
}

/// D8: on `>` and `> ` every item replaces the line start..cursor with the
/// snippet `> [!type] ${1:Title}\n> ${2:Description}`; accepting a type and
/// an alias yields the exact callout header plus description line.
#[test]
fn callout_accept_inserts_header_title_description() {
    let mut s = start_with(
        "tf_callout_accept",
        None,
        &[(SCRATCH, "Study plan for the week.\n\n\nNext paragraph.\n")],
    );
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
    for (i, step) in steps.iter().enumerate() {
        let prefix = if i == 0 { ">" } else { "> " };
        let items = items_of(&step.resp);
        // First 20 on main (truncation bug), all of them once fixed.
        assert!(items.len() == 20 || items.len() == ALL_CALLOUTS.len());
        let expected: Vec<Value> = ALL_CALLOUTS[..items.len()]
            .iter()
            .map(|(l, d)| callout_item(l, *d, prefix, 2, step.cursor.1, 1))
            .collect();
        assert_eq!(items, expected, "after {prefix:?}");
    }
    // Accept `note` right after `>`.
    let first = &steps[0];
    let note = find_item(&items_of(&first.resp), "note").clone();
    assert_eq!(
        note["textEdit"]["newText"],
        json!("> [!note] ${1:Title}\n> ${2:Description}")
    );
    assert_eq!(
        apply_completion(&first.text, &note, first.cursor),
        "Study plan for the week.\n\n> [!note] Title\n> Description\nNext paragraph.\n"
    );
    // Accept the alias `faq` after `> `.
    let last = &steps[1];
    let faq = find_item(&items_of(&last.resp), "faq").clone();
    assert_eq!(faq["labelDetails"], json!({"detail": "alias of Question"}));
    let applied = apply_completion(&last.text, &faq, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n> [!faq] Title\n> Description\nNext paragraph.\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(s.text(SCRATCH), applied);
}

/// D9: nested callouts. `> > `, `>>` and `> > > ` produce snippets prefixed
/// with one `> ` per nesting level; accepting gives the exact nested header.
#[test]
fn nested_callout_completion() {
    let mut s = start("tf_callout_nested");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> > > ");
    let depths = [1, 1, 2, 2, 3, 3];
    for (step, depth) in steps.iter().zip(depths) {
        let prefix = typed_on_line(step);
        let items = items_of(&step.resp);
        // First 20 on main (truncation bug), all of them once fixed.
        assert!(items.len() == 20 || items.len() == ALL_CALLOUTS.len());
        let expected: Vec<Value> = ALL_CALLOUTS[..items.len()]
            .iter()
            .map(|(l, d)| callout_item(l, *d, &prefix, 2, step.cursor.1, depth))
            .collect();
        assert_eq!(items, expected, "after {prefix:?}");
    }
    let two = &steps[3];
    let tip = find_item(&items_of(&two.resp), "tip").clone();
    assert_eq!(
        apply_completion(&two.text, &tip, two.cursor),
        "Study plan for the week.\n\n> > [!tip] Title\n> > Description\n"
    );
    let three = &steps[5];
    let warn = find_item(&items_of(&three.resp), "warning").clone();
    assert_eq!(
        apply_completion(&three.text, &warn, three.cursor),
        "Study plan for the week.\n\n> > > [!warning] Title\n> > > Description\n"
    );

    // `>>` without a space is nesting level 2 as well.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), ">>");
    let item = find_item(&items_of(&steps[1].resp), "info").clone();
    assert_eq!(item, callout_item("info", None, ">>", 2, 2, 2));
    assert_eq!(
        apply_completion(&steps[1].text, &item, steps[1].cursor),
        "Study plan for the week.\n\n> > [!info] Title\n> > Description\n"
    );

    // A nested callout inside an existing one.
    let outer = "Study plan for the week.\n\n> [!note] Outer\n> Body line.\n\n";
    s.change(SCRATCH, outer);
    let steps = type_steps(&mut s, SCRATCH, (4, 0), "> > ");
    let last = steps.last().unwrap();
    let item = find_item(&items_of(&last.resp), "question").clone();
    assert_eq!(item, callout_item("question", None, "> > ", 4, 4, 2));
    assert_eq!(
        apply_completion(&last.text, &item, last.cursor),
        "Study plan for the week.\n\n> [!note] Outer\n> Body line.\n> > [!question] Title\n> > Description\n"
    );
}

// ---------------------------------------------------------------------------
// D10 callout_completions config
// ---------------------------------------------------------------------------

/// D10: `callout_completions = false` disables callout completion entirely
/// (null response at every keystroke of `> ` and `> > `) while tag completion
/// keeps working; `= true` (explicit) and the default offer callouts.
#[test]
fn callout_completions_config_both_values() {
    for (name, cfg) in [
        ("tf_callout_cfg_true", Some("callout_completions = true\n")),
        ("tf_callout_cfg_default", None),
    ] {
        let mut s = start_with(name, cfg, &[]);
        let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
        // All 27 callout types at every keystroke (rewrite/v2; main cut
        // the list at 20).
        for step in &steps {
            assert_eq!(items_of(&step.resp).len(), 27, "{name}");
        }
        let last = steps.last().unwrap();
        let note = find_item(&items_of(&last.resp), "note").clone();
        assert_eq!(
            apply_completion(&last.text, &note, last.cursor),
            "Study plan for the week.\n\n> [!note] Title\n> Description\n"
        );
    }

    let mut s = start_with(
        "tf_callout_cfg_false",
        Some("callout_completions = false\n"),
        &[],
    );
    for typed in ["> ", "> > ", ">>"] {
        s.change(SCRATCH, SCRATCH_TEXT);
        for step in type_steps(&mut s, SCRATCH, (2, 0), typed) {
            assert_eq!(step.resp, Value::Null, "after {:?}", step.text);
        }
    }
    // Other completions are unaffected.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#rea");
    assert_eq!(labels(&items_of(&steps[3].resp)), vec!["reading-list"]);
}

// ---------------------------------------------------------------------------
// D11 tags_in_codeblocks config
// ---------------------------------------------------------------------------

const FENCE_LINE: &str = "fmap :: (a -> b) -> f a -> f b";

/// D11 (default and explicit false): inside a code fence no tag completion
/// is offered, and tag-like text inside code (`#functor-law`, `#not-a-tag`)
/// is not offered as a tag anywhere.
#[test]
fn tags_in_codeblocks_false_ignores_code() {
    for (name, cfg) in [
        ("tf_tic_default", None),
        ("tf_tic_false", Some("tags_in_codeblocks = false\n")),
    ] {
        let mut s = start_with(name, cfg, &[]);
        let cs = s.open("Code snippets.md");
        let (l, c) = pos_of(&cs, FENCE_LINE);
        let at = (l, c + FENCE_LINE.chars().count() as u32);
        for step in type_steps(&mut s, "Code snippets.md", at, " #fun") {
            assert!(
                items_of(&step.resp).is_empty(),
                "{name}: {:?}",
                labels(&items_of(&step.resp))
            );
        }
        // Outside code: the `#` list is the 16 real tags only.
        let steps = type_steps(&mut s, SCRATCH, (2, 0), "#");
        assert_eq!(
            sorted_labels(&items_of(&steps[0].resp)),
            strs(&STUDY_TAGS),
            "{name}"
        );
        s.change(SCRATCH, SCRATCH_TEXT);
        let steps = type_steps(&mut s, SCRATCH, (2, 0), "#functor-l");
        assert!(items_of(&steps.last().unwrap().resp).is_empty(), "{name}");
    }
}

/// D11 (true): tag completion works inside a code fence, and tags written in
/// code (`#functor-law`) are offered as completions outside it; accepting
/// gives `#functor-law`.
#[test]
fn tags_in_codeblocks_true_indexes_code() {
    let mut s = start_with("tf_tic_true", Some("tags_in_codeblocks = true\n"), &[]);
    let cs = s.open("Code snippets.md");
    let (l, c) = pos_of(&cs, FENCE_LINE);
    let at = (l, c + FENCE_LINE.chars().count() as u32);
    let steps = type_steps(&mut s, "Code snippets.md", at, " #fun");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["functor-law"]);
    let start = at.1 + 1;
    assert_eq!(
        items[0]["textEdit"],
        json!({"range": range(l, start, l, start + 4), "newText": "#functor-law"})
    );
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(
        applied,
        cs.replacen(FENCE_LINE, &format!("{FENCE_LINE} #functor-law"), 1)
    );

    // Outside code, the code-block tags are now vault tags.
    s.change("Code snippets.md", &cs);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#");
    let mut expected: Vec<&str> = STUDY_TAGS.to_vec();
    expected.extend(["functor-law", "notatag", "not-a-tag"]);
    assert_eq!(sorted_labels(&items_of(&steps[0].resp)), strs(&expected));
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#functor-l");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["functor-law"]);
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#functor-law\n");
}

// ---------------------------------------------------------------------------
// Bugs found while proving D1/D2
// ---------------------------------------------------------------------------

/// D1/D2 (bug): tag completion drops every tag, in ANY file, whose range
/// covers the cursor's (line, character). Garden B has
/// `#garden/veg/tomato` at line 2, chars 9..27; typing `#garden/v` on line 2
/// of Scratch.md puts the cursor at (2, 9) and the tag vanishes from the list.
#[test]
fn bug_tag_completion_drops_other_files_tags_at_cursor_position() {
    let garden_b = "# Garden B\n\nTomatoes #garden/veg/tomato ripening.\n";
    let mut s = start_with("tf_tag_pos_bug", None, &[("Garden B.md", garden_b)]);
    assert_eq!(range_of(garden_b, "#garden/veg/tomato"), range(2, 9, 2, 27));
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#garden/veg");
    for step in &steps {
        let typed = typed_on_line(step);
        let items = items_of(&step.resp);
        assert!(
            labels(&items).contains(&"garden/veg/tomato".to_string()),
            "after {typed:?} (cursor {:?}): {:?}",
            step.cursor,
            labels(&items)
        );
    }
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["garden/veg/tomato"]);
    assert_eq!(
        apply_completion(&last.text, &items[0], last.cursor),
        "Study plan for the week.\n\n#garden/veg/tomato\n"
    );
}

/// D11 (bug): with `tags_in_codeblocks = true` (docs: "Resolve tags in code
/// blocks") the code-block tag `#functor-law` is offered, but its one use in
/// Code snippets.md is not counted: the item says "0 references", its
/// documentation "No Backlinks", and find-references on it returns []. The
/// tag reference is still dropped by the separate references_in_codeblocks
/// filter.
#[test]
#[ignore = "BUG: tags_in_codeblocks=true indexes code-block tags but not their uses (0 references, No Backlinks, references []) unless references_in_codeblocks=true too"]
fn bug_tags_in_codeblocks_true_counts_no_uses() {
    let mut s = start_with("tf_tic_refs_bug", Some("tags_in_codeblocks = true\n"), &[]);
    let cs = s.vault.read("Code snippets.md");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#functor-l");
    let items = items_of(&steps.last().unwrap().resp);
    let item = find_item(&items, "functor-law");
    assert_eq!(item["labelDetails"], json!({"detail": "1 reference"}));
    assert_eq!(
        item["documentation"]["value"],
        json!("No Preview\n\n`...`\n\n---\n\n# Backlinks\n\n- `Code snippets`: `-- #functor-law is not a tag here\n`")
    );
    s.open("Code snippets.md");
    let (l, c) = pos_of(&cs, "#functor-law");
    let r = s.references("Code snippets.md", (l, c + 3));
    assert_eq!(
        locations(&s, &r),
        vec![loc("Code snippets.md", range_of(&cs, "#functor-law"))]
    );
}

/// D11 with both code-block switches on: the code-block tag is offered and
/// its use in code is counted and listed.
#[test]
fn tags_and_references_in_codeblocks_true_counts_uses() {
    let mut s = start_with(
        "tf_tic_refs_both",
        Some("tags_in_codeblocks = true\nreferences_in_codeblocks = true\n"),
        &[],
    );
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#functor-l");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(labels(&items), vec!["functor-law"]);
    assert_eq!(
        strip(&items[0], &["sortText"]),
        json!({
            "label": "functor-law",
            "kind": 14,
            "filterText": "#functor-law",
            "labelDetails": {"detail": "1 reference"},
            "documentation": {"kind": "markdown", "value": "No Preview\n\n`...`\n\n---\n\n# Backlinks\n\n### Code snippets\n\n- -- #functor-law is not a tag here"},
            "textEdit": {"range": range(2, 0, 2, 10), "newText": "#functor-law"},
        })
    );
    assert_eq!(
        apply_completion(&last.text, &items[0], last.cursor),
        "Study plan for the week.\n\n#functor-law\n"
    );
}
