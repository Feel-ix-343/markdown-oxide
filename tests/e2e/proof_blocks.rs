//! Proof tests for block completion (claims C1-C7 in CLAIMS.md).
//!
//! Block completion is triggered by a space right after `[[` (wikilink) or
//! `](` (markdown link): the typed text is fuzzy-matched against every
//! non-empty line of the vault. Lines that already carry a `^id` complete to
//! `File#^id`; other lines get a fresh 5-char id, and the item's
//! `apply_edits` command asks the editor (via `workspace/applyEdit`) to append
//! `   ^id` to the source line.
//!
//! The tests add two small notes to the temp vault copy (never to the
//! committed fixture). The made-up word "zyzzyva" occurs nowhere in the study
//! vault; the only study-vault line it fuzzy-matches is the `^pbdef` line of
//! `Limits/Pullback.md`, so every list below is known exactly.

use crate::harness::*;
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
const SCRATCH_TEXT: &str = "Study plan for the week.\n\n\n";

const BESTIARY: &str = "Bestiary.md";
const BESTIARY_TEXT: &str = "# Bestiary\n\nAnimals that appear in the worked examples.\n\nThe zyzzyva beetle crawls along the pullback.\nA zyzzyvalike weevil naps under the pushout.\n";
const INSECTS: &str = "Fauna/Insects.md";
const INSECTS_TEXT: &str = "# Insects\n\nSix legs each.\n\nZyzzyvas sleep through the colimit.\n";

const BEETLE: &str = "The zyzzyva beetle crawls along the pullback.";
const WEEVIL: &str = "A zyzzyvalike weevil naps under the pushout.";
const SLEEP: &str = "Zyzzyvas sleep through the colimit.";
/// `Limits/Pullback.md` line 6 (indexed block `^pbdef`).
const PBDEF: &str = "A pullback of f from X to Z and g from Y to Z is a [[Limit]] of the cospan X -> Z <- Y: an object P with projections to X and Y that agree in Z, universal among such. ^pbdef";
/// `Functor.md` line 6 (indexed block `^fdef`, embedded by the Category theory MOC).
const FDEF: &str = "A functor is the right notion of a map between [[Category|categories]]. It sends objects to objects and arrows to arrows while keeping identities and composition intact. ^fdef";
/// `Natural transformation.md` line 10 (indexed block `^ntsquare`, no backlinks).
const NTSQUARE: &str = "A natural transformation from F to G is a family of components, one arrow from F(X) to G(X) per object X, such that the naturality square commutes for every arrow f from X to Y. ^ntsquare";

/// Study vault + Bestiary/Insects on disk, `Scratch.md` open.
fn start(name: &str, config: Option<&'static str>) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    vault.write(BESTIARY, BESTIARY_TEXT);
    vault.write(INSECTS, INSECTS_TEXT);
    if let Some(cfg) = config {
        // `Server::spawn` does not write `Options.config`; do it here.
        vault.write(".moxide.toml", cfg);
    }
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    s
}

struct Step {
    text: String,
    cursor: (u32, u32),
    items: Vec<Value>,
}

/// Type `typed` at `at` one keystroke at a time, requesting completion after each.
fn type_steps(s: &mut Server, rel: &str, at: (u32, u32), typed: &str) -> Vec<Step> {
    let mut steps = vec![];
    s.type_text(rel, at, typed, |srv, text, cursor| {
        let items = srv.completion(rel, cursor);
        steps.push(Step {
            text: text.to_string(),
            cursor,
            items,
        });
    });
    steps
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn set(v: &[&str]) -> Vec<String> {
    sorted(v.iter().map(|s| s.to_string()).collect())
}

/// The 5-char id after `#^` in an item's textEdit newText.
fn new_id(item: &Value) -> String {
    let nt = item["textEdit"]["newText"].as_str().unwrap();
    let after = nt.split("#^").nth(1).unwrap_or_else(|| panic!("{nt}"));
    after.chars().take(5).collect()
}

/// The `apply_edits` argument an unindexed item must carry: append `   ^id`
/// at the end of line `line` of `rel` (whose content has `len` chars).
fn append_id_edit(s: &Server, rel: &str, line: u32, len: u32, id: &str) -> Value {
    let mut changes = serde_json::Map::new();
    changes.insert(
        s.uri(rel),
        json!([{"range": range(line, len, line, len), "newText": format!("   ^{id}")}]),
    );
    json!({ "changes": changes })
}

fn chars(s: &str) -> u32 {
    s.chars().count() as u32
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

/// Unindexed-block preview: previous line, the block line in bold, next line
/// (each with its newline; `None` when the next line is the empty last line).
fn unindexed_doc(prev: &str, line: &str, next: Option<&str>) -> Value {
    let next = next.map(|n| format!("{n}\n")).unwrap_or_default();
    json!({"kind": "markdown", "value": format!("{prev}\n**{line}**\n{next}")})
}

/// Indexed-block preview (`preview_referenceable`); `backlinks` is the
/// backlinks section (rewrite/v2 grouped format, see `backlink_groups`).
fn indexed_doc(line: &str, backlinks: &str) -> Value {
    json!({
        "kind": "markdown",
        "value": format!("`Block Preview:`\n\n{line}\n\n\n`...`\n\n---\n\n# Backlinks\n\n{backlinks}")
    })
}

// ---------------------------------------------------------------------------
// C1 + C6: `[[ ` fuzzy-searches block text across the vault
// ---------------------------------------------------------------------------

/// `[[ zyzzyvalik` typed one key at a time: from ` zyzzyv` on, the list is
/// exactly the matching lines of three files in two folders (plus the one
/// study-vault line that fuzzy-matches), and it narrows to one line as more is
/// typed. Every item carries its exact textEdit, kind, command and preview.
#[test]
fn c1_space_after_brackets_fuzzy_searches_blocks_across_vault() {
    let mut s = start("c1_search", None);

    // Without the space it is ordinary file completion: no block lines.
    s.change(SCRATCH, "Study plan for the week.\n\n[[zyzzyv\n");
    let items = s.completion(SCRATCH, (2, 9));
    for it in &items {
        let l = it["label"].as_str().unwrap();
        assert!(![BEETLE, WEEVIL, SLEEP, PBDEF].contains(&l), "{it}");
        assert!(it.get("command").is_none(), "{it}");
    }
    s.change(SCRATCH, SCRATCH_TEXT);

    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ zyzzyvalik");
    assert_eq!(steps.len(), 13);
    let four = set(&[BEETLE, WEEVIL, SLEEP, PBDEF]);
    // typed after "[[ ": z zy zyz zyzz zyzzy zyzzyv zyzzyva zyzzyval zyzzyvali zyzzyvalik
    let expected: Vec<(usize, Vec<String>)> = vec![
        (8, four.clone()),           // " zyzzyv"
        (9, four.clone()),           // " zyzzyva"
        (10, four.clone()),          // " zyzzyval"
        (11, set(&[WEEVIL, SLEEP])), // " zyzzyvali": beetle/pbdef have no i after l
        (12, set(&[WEEVIL])),        // " zyzzyvalik": only "zyzzyvalike"
    ];
    for (idx, want) in &expected {
        let st = &steps[*idx];
        assert_eq!(sorted(labels(&st.items)), *want, "after {:?}", st.text);
    }
    // Every step from " z" on offers all lines that still match (subset check
    // for the noisy early steps, where unrelated lines also fuzzy-match).
    for st in &steps[3..8] {
        let l = labels(&st.items);
        for want in [BEETLE, WEEVIL, SLEEP] {
            assert!(
                l.contains(&want.to_string()),
                "{want} after {:?}: {l:?}",
                st.text
            );
        }
    }

    for st in &steps[3..] {
        let typed: String = st.text.lines().nth(2).unwrap()[2..].to_string(); // " zyz..."
        let display = typed.trim().to_string();
        assert!(!st.items.is_empty());
        // One fresh id per response, shared by all unindexed items.
        let ids: Vec<String> = st
            .items
            .iter()
            .filter(|i| i["kind"] == json!(1))
            .map(new_id)
            .collect();
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "{ids:?}");
        for it in &st.items {
            assert_eq!(it["textEdit"]["range"], range(2, 2, 2, st.cursor.1));
            assert_eq!(it["filterText"], json!(typed));
            assert_eq!(it["insertTextFormat"], json!(2));
            let label = it["label"].as_str().unwrap();
            let (file, line, prev, next) = match label {
                BEETLE => (BESTIARY, 4, "", Some(WEEVIL)),
                WEEVIL => (BESTIARY, 5, BEETLE, None),
                SLEEP => (INSECTS, 4, "", None),
                _ => {
                    if label == PBDEF {
                        assert_eq!(it["kind"], json!(18));
                        assert_eq!(it["labelDetails"], json!({"detail": "Indexed Block"}));
                        assert!(it.get("command").is_none());
                        assert_eq!(
                            it["textEdit"]["newText"],
                            json!(format!("Limits/Pullback#^pbdef|${{1:{display}}}]]${{2:}}"))
                        );
                        assert_eq!(it["documentation"], indexed_doc(PBDEF, "No Backlinks"));
                    }
                    continue; // noisy early-step lines
                }
            };
            let id = new_id(it);
            assert_eq!(id.len(), 5);
            assert!(id.chars().all(|c| "abcdefg123456789".contains(c)), "{id}");
            assert_eq!(it["kind"], json!(1), "{it}");
            assert!(it.get("labelDetails").is_none());
            let stem = file.strip_suffix(".md").unwrap();
            assert_eq!(
                it["textEdit"]["newText"],
                json!(format!("{stem}#^{id}|${{1:{display}}}]]${{2:}}"))
            );
            assert_eq!(
                it["command"]["title"],
                json!("Insert Block Reference Into File")
            );
            assert_eq!(it["command"]["command"], json!("apply_edits"));
            assert_eq!(
                it["command"]["arguments"],
                json!([append_id_edit(&s, file, line, chars(label), &id)])
            );
            // C6: preview = neighbouring lines with the block line in bold.
            assert_eq!(
                it["documentation"],
                unindexed_doc(prev, label, next),
                "{label}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// C2: unindexed block -> link + `^id` appended to the source line on disk
// ---------------------------------------------------------------------------

/// Choose the unindexed `BEETLE` line: the buffer gets `[[Bestiary#^id|...]]`,
/// running the item's command makes the server send exactly that edit as
/// `workspace/applyEdit`, `Bestiary.md` on disk gains `   ^id`, the link
/// resolves to the new block and its diagnostic clears; the line is then
/// offered as an indexed block with the same id.
#[test]
fn c2_unindexed_block_inserts_link_and_appends_id_to_source_on_disk() {
    let mut s = start("c2_unindexed", None);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ zyzzyva beetle");
    let last = steps.last().unwrap();
    assert_eq!(last.cursor, (2, 17));
    // "zyzzyva beetle": the beetle line, plus the pbdef line (z-y-z-z-y-v-a and b-e-e-t-l-e).
    assert_eq!(sorted(labels(&last.items)), set(&[BEETLE, PBDEF]));
    let item = find_item(&last.items, BEETLE);
    let id = new_id(item);
    let arg = append_id_edit(&s, BESTIARY, 4, 45, &id);
    assert_eq!(chars(BEETLE), 45);
    assert_eq!(
        *item,
        json!({
            "label": BEETLE,
            "kind": 1,
            "documentation": unindexed_doc("", BEETLE, Some(WEEVIL)),
            "command": {"title": "Insert Block Reference Into File", "command": "apply_edits", "arguments": [arg]},
            "textEdit": {"range": range(2, 2, 2, 17), "newText": format!("Bestiary#^{id}|${{1:zyzzyva beetle}}]]${{2:}}")},
            "filterText": " zyzzyva beetle",
            "insertTextFormat": 2,
            "sortText": item["sortText"],
        })
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    let link = format!("[[Bestiary#^{id}|zyzzyva beetle]]");
    assert_eq!(applied, format!("Study plan for the week.\n\n{link}\n"));
    s.change(SCRATCH, &applied);
    s.save(SCRATCH);
    // Before the command runs, the id does not exist yet: unresolved.
    let diags = s.wait_diagnostics(SCRATCH, "unresolved block link", |d| d.len() == 1);
    assert_eq!(diags[0]["message"], json!("Unresolved Reference"));
    assert_eq!(diags[0]["range"], range(2, 0, 2, chars(&link)));
    assert_eq!(def(&mut s, SCRATCH, (2, 5)), vec![]);
    assert_eq!(s.vault.read(BESTIARY), BESTIARY_TEXT);
    assert!(s.applied_edits().is_empty());

    // The editor runs the item's command.
    let resp = s.execute_command("apply_edits", vec![arg.clone()]);
    assert_eq!(resp["result"], Value::Null, "{resp}");
    assert!(resp.get("error").is_none(), "{resp}");
    assert_eq!(s.applied_edits(), vec![arg]);
    let bestiary = BESTIARY_TEXT.replace(BEETLE, &format!("{BEETLE}   ^{id}"));
    assert_eq!(
        s.vault.read(BESTIARY),
        format!("# Bestiary\n\nAnimals that appear in the worked examples.\n\nThe zyzzyva beetle crawls along the pullback.   ^{id}\nA zyzzyvalike weevil naps under the pushout.\n")
    );
    assert_eq!(s.vault.read(BESTIARY), bestiary);
    assert_eq!(s.text(SCRATCH), applied); // the command does not touch the buffer

    s.wait_diagnostics(SCRATCH, "block link resolved", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(BESTIARY, range(4, 48, 4, 54))]
    );
    assert_eq!(range_of(&bestiary, &format!("^{id}")), range(4, 48, 4, 54));

    // The same query (typed on the next line) now offers the line as an
    // indexed block with that id, whose preview lists the new backlink.
    s.change(SCRATCH, &format!("{applied}[[ zyzzyva beetle\n"));
    let items = s.completion(SCRATCH, (3, 17));
    let indexed_label = format!("{BEETLE}   ^{id}");
    let again = find_item(&items, &indexed_label);
    assert_eq!(again["kind"], json!(18));
    assert_eq!(again["labelDetails"], json!({"detail": "Indexed Block"}));
    assert!(again.get("command").is_none());
    assert_eq!(
        again["textEdit"]["newText"],
        json!(format!("Bestiary#^{id}|${{1:zyzzyva beetle}}]]${{2:}}"))
    );
    assert_eq!(
        again["documentation"],
        indexed_doc(
            &indexed_label,
            &backlink_groups(&[("Scratch", vec![link.as_str()])])
        )
    );
}

// ---------------------------------------------------------------------------
// C3 + C6: indexed block -> `File#^id`, source untouched
// ---------------------------------------------------------------------------

/// `[[ right notion of a map between` offers Functor's `^fdef` line as an
/// indexed block: `Functor#^fdef|query`, no command, the block preview with
/// its backlink from the Category theory MOC. Accepting it leaves Functor.md
/// byte-identical, sends no workspace/applyEdit, and the link resolves.
#[test]
fn c3_indexed_block_completes_to_existing_id_without_modifying_source() {
    let mut s = start("c3_indexed", None);
    let functor_before = s.vault.read("Functor.md");
    let query = "[[ right notion of a map between";
    let steps = type_steps(&mut s, SCRATCH, (2, 0), query);
    // From " right notion" on, the fdef line is offered at every keystroke.
    for st in &steps[13..] {
        let typed = &st.text.lines().nth(2).unwrap()[2..];
        let it = find_item(&st.items, FDEF);
        assert_eq!(it["kind"], json!(18), "after {typed:?}");
        assert_eq!(
            it["textEdit"]["newText"],
            json!(format!("Functor#^fdef|${{1:{}}}]]${{2:}}", typed.trim()))
        );
        // No indexed item ever carries a command.
        for i in st.items.iter().filter(|i| i["kind"] == json!(18)) {
            assert!(i.get("command").is_none(), "{i}");
        }
    }
    let last = steps.last().unwrap();
    assert_eq!(last.cursor, (2, 32));
    let item = find_item(&last.items, FDEF);
    assert_eq!(
        *item,
        json!({
            "label": FDEF,
            "kind": 18,
            "labelDetails": {"detail": "Indexed Block"},
            "documentation": indexed_doc(FDEF, &backlink_groups(&[("MOCs/Category theory MOC", vec!["![[Functor#^fdef]]"])])),
            "textEdit": {"range": range(2, 2, 2, 32), "newText": "Functor#^fdef|${1:right notion of a map between}]]${2:}"},
            "filterText": " right notion of a map between",
            "insertTextFormat": 2,
            "sortText": item["sortText"],
        })
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[[Functor#^fdef|right notion of a map between]]\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc("Functor.md", range(6, 170, 6, 175))]
    );
    assert_eq!(range_of(&functor_before, "^fdef"), range(6, 170, 6, 175));
    s.wait_diagnostics(SCRATCH, "indexed block link resolves", |d| d.is_empty());
    assert_eq!(s.vault.read("Functor.md"), functor_before);
    assert!(s.applied_edits().is_empty());
}

// ---------------------------------------------------------------------------
// C4: markdown-link form `[](` + space
// ---------------------------------------------------------------------------

/// Typing ` zyzzyvalik` inside an auto-paired `[]()` narrows the same way;
/// items replace the whole `[](...)` (swallowing the `)`) with
/// `[${1:query}](Bestiary#^id)`; the command appends the id on disk and the
/// markdown block link resolves.
#[test]
fn c4_markdown_link_block_completion_unindexed() {
    let mut s = start("c4_md_unindexed", None);
    s.change(SCRATCH, "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), " zyzzyvalik");
    let four = set(&[BEETLE, WEEVIL, SLEEP, PBDEF]);
    for (idx, want) in [
        (6, four.clone()),          // " zyzzyv"
        (8, four.clone()),          // " zyzzyval"
        (9, set(&[WEEVIL, SLEEP])), // " zyzzyvali"
        (10, set(&[WEEVIL])),       // " zyzzyvalik"
    ] {
        assert_eq!(
            sorted(labels(&steps[idx].items)),
            want,
            "after {:?}",
            steps[idx].text
        );
    }
    for st in &steps[6..] {
        let typed = &st.text.lines().nth(2).unwrap()[3..st.cursor.1 as usize];
        for it in &st.items {
            assert_eq!(it["textEdit"]["range"], range(2, 0, 2, st.cursor.1 + 1));
            assert_eq!(it["filterText"], json!(format!("[]({typed}")));
            let label = it["label"].as_str().unwrap();
            let target = match label {
                l if l == PBDEF => "Limits/Pullback#^pbdef".to_string(),
                l if l == SLEEP => format!("Fauna/Insects#^{}", new_id(it)),
                _ => format!("Bestiary#^{}", new_id(it)),
            };
            assert_eq!(
                it["textEdit"]["newText"],
                json!(format!("[${{1:{}}}]({target})", typed.trim()))
            );
        }
    }
    let last = steps.last().unwrap();
    assert_eq!(last.text, "Study plan for the week.\n\n[]( zyzzyvalik)\n");
    let item = find_item(&last.items, WEEVIL);
    let id = new_id(item);
    let arg = append_id_edit(&s, BESTIARY, 5, 44, &id);
    assert_eq!(item["kind"], json!(1));
    assert_eq!(item["command"]["command"], json!("apply_edits"));
    assert_eq!(item["command"]["arguments"], json!([arg]));
    assert_eq!(item["documentation"], unindexed_doc(BEETLE, WEEVIL, None));
    assert_eq!(
        item["textEdit"],
        json!({"range": range(2, 0, 2, 15), "newText": format!("[${{1:zyzzyvalik}}](Bestiary#^{id})")})
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    let link = format!("[zyzzyvalik](Bestiary#^{id})");
    assert_eq!(applied, format!("Study plan for the week.\n\n{link}\n"));
    s.change(SCRATCH, &applied);
    s.save(SCRATCH);
    assert_eq!(def(&mut s, SCRATCH, (2, 3)), vec![]);

    s.execute_command("apply_edits", vec![arg.clone()]);
    assert_eq!(s.applied_edits(), vec![arg]);
    assert_eq!(
        s.vault.read(BESTIARY),
        format!("# Bestiary\n\nAnimals that appear in the worked examples.\n\nThe zyzzyva beetle crawls along the pullback.\nA zyzzyvalike weevil naps under the pushout.   ^{id}\n")
    );
    s.wait_diagnostics(SCRATCH, "md block link resolved", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 3)),
        vec![loc(BESTIARY, range(5, 47, 5, 53))]
    );
}

/// Markdown form of an indexed block in a file whose name has a space: the
/// target is wrapped in `<...>`, no command, source untouched, link resolves.
#[test]
fn c4_markdown_link_block_completion_indexed_angle_brackets() {
    let mut s = start("c4_md_indexed", None);
    let nt_before = s.vault.read("Natural transformation.md");
    s.change(SCRATCH, "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), " naturality square commutes");
    let last = steps.last().unwrap();
    assert_eq!(last.cursor, (2, 30));
    let item = find_item(&last.items, NTSQUARE);
    assert_eq!(
        *item,
        json!({
            "label": NTSQUARE,
            "kind": 18,
            "labelDetails": {"detail": "Indexed Block"},
            "documentation": indexed_doc(NTSQUARE, "No Backlinks"),
            "textEdit": {"range": range(2, 0, 2, 31), "newText": "[${1:naturality square commutes}](<Natural transformation#^ntsquare>)"},
            "filterText": "[]( naturality square commutes",
            "insertTextFormat": 2,
            "sortText": item["sortText"],
        })
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[naturality square commutes](<Natural transformation#^ntsquare>)\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 3)),
        vec![loc("Natural transformation.md", range(10, 178, 10, 187))]
    );
    assert_eq!(range_of(&nt_before, "^ntsquare"), range(10, 178, 10, 187));
    assert_eq!(s.vault.read("Natural transformation.md"), nt_before);
    assert!(s.applied_edits().is_empty());
}

// ---------------------------------------------------------------------------
// C5: source note open with unsaved edits
// ---------------------------------------------------------------------------

const BESTIARY_BUFFER: &str = "# Bestiary\n\nDraft intro, not saved yet.\n\nAnimals that appear in the worked examples.\n\nThe zyzzyva beetle crawls slowly along the pullback.\nA zyzzyvalike weevil naps under the pushout.\n";
const SLOW_BEETLE: &str = "The zyzzyva beetle crawls slowly along the pullback.";

/// Open Bestiary.md, edit it without saving (two new lines above, the beetle
/// line reworded), then block-complete from Scratch.md. Returns the server,
/// the chosen item's id and its `apply_edits` argument, after checking that
/// everything is computed from the BUFFER, not the disk.
fn c5_setup(name: &str) -> (Server, String, Value) {
    let mut s = start(name, None);
    s.open(BESTIARY);
    s.change(BESTIARY, BESTIARY_BUFFER);
    assert_eq!(s.vault.read(BESTIARY), BESTIARY_TEXT); // unsaved

    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ zyzzyva beetle slowly");
    let last = steps.last().unwrap();
    // Only the buffer text contains "slowly"; the disk text is not offered.
    assert_eq!(labels(&last.items), vec![SLOW_BEETLE.to_string()]);
    let item = &last.items[0];
    let id = new_id(item);
    // Line 6 / char 52 are buffer coordinates (on disk the line is 4, 45 chars).
    assert_eq!(chars(SLOW_BEETLE), 52);
    let arg = append_id_edit(&s, BESTIARY, 6, 52, &id);
    assert_eq!(item["command"]["arguments"], json!([arg]));
    assert_eq!(
        item["documentation"],
        unindexed_doc("", SLOW_BEETLE, Some(WEEVIL))
    );
    // Applied to the disk text instead, the edit would land past the end of
    // the file (the editor clamps to EOF): a stray "   ^id" with no newline.
    assert_eq!(
        apply_text_edits(
            BESTIARY_TEXT,
            arg["changes"][s.uri(BESTIARY)].as_array().unwrap()
        )
        .unwrap(),
        format!("{BESTIARY_TEXT}   ^{id}")
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        format!("Study plan for the week.\n\n[[Bestiary#^{id}|zyzzyva beetle slowly]]\n")
    );
    s.change(SCRATCH, &applied);

    let resp = s.execute_command("apply_edits", vec![arg.clone()]);
    assert!(resp.get("error").is_none(), "{resp}");
    // The server forwards the WorkspaceEdit unchanged (`changes`, no version):
    // the editor applies it to the open buffer.
    assert_eq!(s.applied_edits(), vec![arg.clone()]);
    let buffer_with_id = BESTIARY_BUFFER.replace(SLOW_BEETLE, &format!("{SLOW_BEETLE}   ^{id}"));
    assert_eq!(s.text(BESTIARY), buffer_with_id);
    // The harness editor writes edited open buffers through to disk; put the
    // old disk text back to model an editor that leaves the buffer unsaved.
    // (No file event is sent: the server only got didChange for the buffer.)
    assert_eq!(s.vault.read(BESTIARY), buffer_with_id);
    s.vault.write(BESTIARY, BESTIARY_TEXT);
    // Scratch is unsaved too.
    assert_eq!(s.vault.read(SCRATCH), SCRATCH_TEXT);
    (s, id, arg)
}

/// C5: with the source note open and unsaved, the server's block-id edit is
/// computed against and applied to the open buffer; the link resolves while
/// both buffers are unsaved, and still resolves after both are saved and the
/// editor's file watcher reports the saves.
#[test]
fn c5_source_open_with_unsaved_edits_edit_targets_buffer_and_resolves_after_save() {
    let (mut s, id, _arg) = c5_setup("c5_open_unsaved");
    let buffer_with_id = BESTIARY_BUFFER.replace(SLOW_BEETLE, &format!("{SLOW_BEETLE}   ^{id}"));
    let target = loc(BESTIARY, range(6, 55, 6, 61));
    assert_eq!(
        range_of(&buffer_with_id, &format!("^{id}")),
        range(6, 55, 6, 61)
    );

    // Both buffers unsaved: resolves from the server's in-memory buffers.
    assert_eq!(def(&mut s, SCRATCH, (2, 5)), vec![target.clone()]);
    s.wait_diagnostics(SCRATCH, "resolved while unsaved", |d| d.is_empty());

    // Save both buffers (":wa"); the file watcher reports both.
    s.save(BESTIARY);
    s.save(SCRATCH);
    s.watched_files_changed(vec![
        json!({"uri": s.uri(BESTIARY), "type": 2}),
        json!({"uri": s.uri(SCRATCH), "type": 2}),
    ]);
    assert_eq!(s.vault.read(BESTIARY), buffer_with_id);
    assert_eq!(
        s.vault.read(SCRATCH),
        format!("Study plan for the week.\n\n[[Bestiary#^{id}|zyzzyva beetle slowly]]\n")
    );
    assert_eq!(def(&mut s, SCRATCH, (2, 5)), vec![target]);
    // A further didChange of Scratch keeps it resolved.
    let text = s.text(SCRATCH);
    s.change(SCRATCH, &format!("{text}More.\n"));
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(BESTIARY, range(6, 55, 6, 61))]
    );
}

/// Saving only the referencing note while the source buffer (holding the new
/// `^id`) is still unsaved: the file-watcher event makes the server rebuild
/// the whole vault from disk, dropping the open buffer's content, so the link
/// goes unresolved. Open documents should stay authoritative.
#[test]
fn bug_c5_rebuild_drops_unsaved_source_buffer_block_id() {
    let (mut s, id, _arg) = c5_setup("c5_bug_rebuild");
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(BESTIARY, range(6, 55, 6, 61))]
    );
    s.save(SCRATCH);
    s.watched_files_changed(vec![json!({"uri": s.uri(SCRATCH), "type": 2})]);
    // Bestiary.md is still open with `^id` in its buffer.
    assert!(s.text(BESTIARY).contains(&format!("^{id}")));
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(BESTIARY, range(6, 55, 6, 61))]
    );
}

// ---------------------------------------------------------------------------
// C7: link_filenames_only
// ---------------------------------------------------------------------------

/// `link_filenames_only = true`: markdown block links drop `#^id` and link
/// the file (the `apply_edits` command still appends the id to the source);
/// indexed blocks likewise link `<Natural transformation>`. Wikilink block
/// completion is not affected (keeps `#^id`). Default (false) markdown output
/// is in the c4 tests.
#[test]
fn c7_link_filenames_only_drops_block_id_from_markdown_links_only() {
    let mut s = start("c7_filenames_only", Some("link_filenames_only = true\n"));

    // Wikilink: unchanged.
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ zyzzyvalik");
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec![WEEVIL.to_string()]);
    let wid = new_id(&last.items[0]);
    assert_eq!(
        last.items[0]["textEdit"]["newText"],
        json!(format!("Bestiary#^{wid}|${{1:zyzzyvalik}}]]${{2:}}"))
    );
    assert_eq!(
        last.items[0]["command"]["arguments"],
        json!([append_id_edit(&s, BESTIARY, 5, 44, &wid)])
    );

    // Markdown, unindexed: target is the file only.
    s.change(SCRATCH, "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), " zyzzyvalik");
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec![WEEVIL.to_string()]);
    let item = &last.items[0];
    let id = new_id_md(item, &s);
    assert_eq!(
        item["textEdit"],
        json!({"range": range(2, 0, 2, 15), "newText": "[${1:zyzzyvalik}](Bestiary)"})
    );
    let arg = append_id_edit(&s, BESTIARY, 5, 44, &id);
    assert_eq!(item["command"]["arguments"], json!([arg]));
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[zyzzyvalik](Bestiary)\n"
    );
    s.change(SCRATCH, &applied);
    s.save(SCRATCH);
    s.execute_command("apply_edits", vec![arg.clone()]);
    assert_eq!(s.applied_edits(), vec![arg]);
    assert_eq!(
        s.vault.read(BESTIARY),
        BESTIARY_TEXT.replace(WEEVIL, &format!("{WEEVIL}   ^{id}"))
    );
    // The link points at the file, not the block.
    assert_eq!(
        def(&mut s, SCRATCH, (2, 3)),
        vec![loc(BESTIARY, range(0, 0, 0, 1))]
    );

    // Markdown, indexed block in a spaced file name.
    s.change(SCRATCH, "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), " naturality square commutes");
    let last = steps.last().unwrap();
    let item = find_item(&last.items, NTSQUARE);
    assert_eq!(
        item["textEdit"],
        json!({"range": range(2, 0, 2, 31), "newText": "[${1:naturality square commutes}](<Natural transformation>)"})
    );
    assert!(item.get("command").is_none());
}

/// The id an unindexed markdown item will append (from its command, since
/// with link_filenames_only the textEdit carries no `#^id`).
fn new_id_md(item: &Value, s: &Server) -> String {
    let edits = &item["command"]["arguments"][0]["changes"][s.uri(BESTIARY)];
    let nt = edits[0]["newText"].as_str().unwrap();
    nt.strip_prefix("   ^").unwrap().to_string()
}

/// #485: with `link_filenames_only = true` the markdown link carries no block
/// id, so appending `^id` to the source note is a pointless edit; the request
/// is for block completion without the index in this mode.
#[test]
#[ignore = "MISSING: link_filenames_only markdown block completion still appends ^id to the source note (no index-free mode); #485"]
fn missing_c7_filenames_only_markdown_block_completion_without_index() {
    let mut s = start("c7_missing_485", Some("link_filenames_only = true\n"));
    s.change(SCRATCH, "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), " zyzzyvalik");
    let last = steps.last().unwrap();
    let item = find_item(&last.items, WEEVIL);
    assert_eq!(
        item["textEdit"]["newText"],
        json!("[${1:zyzzyvalik}](Bestiary)")
    );
    assert!(item.get("command").is_none(), "{}", item["command"]);
}
