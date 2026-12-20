//! Interactive completion tests against the study vault.
//!
//! Every test types into a buffer one character at a time (one didChange per
//! keystroke), requests completion after each keystroke, checks the response at
//! every step and finally applies the chosen item's textEdit the way an editor
//! does and checks the exact resulting buffer.

use crate::harness::*;
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
/// The scratch note; tests type on line 2 (the empty line before the last newline).
const SCRATCH_TEXT: &str = "Study plan for the week.\n\n\n";

/// Server on a fresh study vault with `Scratch.md` on disk and open.
fn start(name: &str) -> Server {
    start_with_scratch(name, SCRATCH_TEXT)
}

fn start_with_scratch(name: &str, scratch: &str) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, scratch);
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    s
}

struct Step {
    text: String,
    cursor: (u32, u32),
    resp: Value,
}

impl Step {
    /// Characters of the cursor line from `from` up to the cursor.
    fn typed_from(&self, from: u32) -> String {
        let line = self.text.lines().nth(self.cursor.0 as usize).unwrap_or("");
        line.chars()
            .skip(from as usize)
            .take((self.cursor.1 - from) as usize)
            .collect()
    }
}

fn completion_raw(s: &mut Server, rel: &str, pos: (u32, u32)) -> Value {
    let uri = s.uri(rel);
    s.call(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": position(pos.0, pos.1)}),
    )
}

/// Type `typed` at `at`, requesting completion after every keystroke.
fn type_steps(s: &mut Server, rel: &str, at: (u32, u32), typed: &str) -> Vec<Step> {
    let mut steps = vec![];
    s.type_text(rel, at, typed, |srv, text, cursor| {
        let resp = completion_raw(srv, rel, cursor);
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

/// Response-level invariants: a `CompletionList` with `isIncomplete: true`
/// and at most 20 items (or no response at all).
fn check_list(step: &Step) -> Vec<Value> {
    check_list_max(step, 20)
}

/// `check_list` with another item cap (callouts are a fixed list of 27).
fn check_list_max(step: &Step, max: usize) -> Vec<Value> {
    if !step.resp.is_null() {
        assert_eq!(
            step.resp["isIncomplete"],
            json!(true),
            "after typing {:?}",
            step.text
        );
    }
    let items = items_of(&step.resp);
    assert!(
        items.len() <= max,
        "{} items after {:?}",
        items.len(),
        step.text
    );
    items
}

fn scores(items: &[Value]) -> Vec<u64> {
    items
        .iter()
        .map(|i| {
            i["sortText"]
                .as_str()
                .expect("sortText")
                .parse::<u64>()
                .expect("numeric sortText")
        })
        .collect()
}

/// Server order is fuzzy score, best first, and `sortText` encodes that order.
/// The check accepts either encoding: the raw score on main (larger is
/// better, which is the sortText bug covered by `bug_sort_text_orders_best_first`)
/// or an ascending key such as `u32::MAX - score` (fix/completion-sort-text),
/// so the regular tests keep passing when that fix lands.
fn check_scores_non_increasing(items: &[Value], ctx: &str) {
    let sc = scores(items);
    let raw_score = sc.windows(2).all(|w| w[0] >= w[1]);
    let ascending_key = sc.windows(2).all(|w| w[0] <= w[1]);
    assert!(
        raw_score || ascending_key,
        "server order does not follow sortText after {ctx:?}: {sc:?}"
    );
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

/// nucleo-style fuzzy match (single atom, smart case): `pattern` is a
/// subsequence of `hay`.
fn fuzzy(pattern: &str, hay: &str) -> bool {
    let case_sensitive = pattern.chars().any(|c| c.is_uppercase());
    let norm = |c: char| {
        if case_sensitive {
            c
        } else {
            c.to_lowercase().next().unwrap()
        }
    };
    let mut h = hay.chars().map(norm);
    pattern.chars().map(norm).all(|p| h.any(|c| c == p))
}

fn top_item(items: &[Value]) -> &Value {
    items.first().expect("no items")
}

/// Per-keystroke checks for a wikilink completion: `start` is the column of
/// the first `[`, `end` the expected textEdit end column.
fn check_wiki_step(step: &Step, start: u32, end: u32) -> Vec<Value> {
    let ctx = step
        .text
        .lines()
        .nth(step.cursor.0 as usize)
        .unwrap()
        .to_string();
    let typed = step.typed_from(start + 2);
    let items = check_list(step);
    if typed.is_empty() {
        return items; // open-file candidates, ordered by mtime
    }
    check_scores_non_increasing(&items, &ctx);
    let line = step.cursor.0;
    for it in &items {
        let label = it["label"].as_str().unwrap();
        assert_eq!(it["insertTextFormat"], json!(2), "{it}");
        assert_eq!(
            it["textEdit"]["range"],
            range(line, start + 2, line, end),
            "range of {label:?} after {ctx:?}"
        );
        let nt = it["textEdit"]["newText"].as_str().unwrap();
        assert!(nt.ends_with("]]$0"), "{nt}");
        let kind = it["kind"].as_u64().unwrap();
        let body = nt.strip_suffix("]]$0").unwrap();
        let refname = if kind == 13 {
            body.split_once('|').unwrap().0
        } else {
            body
        };
        match kind {
            17 | 18 | 14 => assert_eq!(refname, label, "{it}"),
            13 => {
                assert_eq!(nt, format!("{refname}|${{1:{label}}}]]$0"));
                assert_eq!(
                    it["labelDetails"]["description"],
                    json!(format!("Alias: {refname}"))
                );
            }
            23 => assert!(
                label.ends_with(&format!(": {refname}")),
                "{label} vs {refname}"
            ),
            k => panic!("unexpected kind {k} for {label:?}"),
        }
        if kind == 14 {
            assert_eq!(it["labelDetails"]["description"], json!("Unresolved"));
        }
        let expect_preselect = if kind == 23 {
            label.split(": ").next() == Some(typed.as_str())
        } else {
            refname == typed
        };
        assert_eq!(
            it["preselect"],
            json!(expect_preselect),
            "preselect of {label:?} after {ctx:?}"
        );
        if !typed.contains(char::is_whitespace) {
            assert!(
                fuzzy(&typed, label),
                "{label:?} does not fuzzy-match {typed:?}"
            );
        }
    }
    items
}

/// Per-keystroke checks for a markdown link `[display](path`, starting at `start`.
fn check_md_step(step: &Step, start: u32, end: u32) -> Vec<Value> {
    let ctx = step
        .text
        .lines()
        .nth(step.cursor.0 as usize)
        .unwrap()
        .to_string();
    let items = check_list(step);
    check_scores_non_increasing(&items, &ctx);
    let line = step.cursor.0;
    let typed = step.typed_from(start);
    let display = &typed[1..typed.find("](").unwrap()];
    for it in &items {
        assert_eq!(it["insertTextFormat"], json!(2), "{it}");
        assert_eq!(
            it["textEdit"]["range"],
            range(line, start, line, end),
            "{it} after {ctx:?}"
        );
        let nt = it["textEdit"]["newText"].as_str().unwrap();
        assert!(
            nt.starts_with("[${1:") && nt.contains("](") && nt.ends_with(')'),
            "{nt}"
        );
        assert!(
            it["filterText"]
                .as_str()
                .unwrap()
                .starts_with(&format!("[{display}](")),
            "{it}"
        );
    }
    items
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

fn file_loc(rel: &str) -> Vec<(String, Value)> {
    vec![loc(rel, range(0, 0, 0, 1))]
}

/// Range of the whole line containing `needle` (heading/block ranges).
fn line_range_of(text: &str, needle: &str) -> Value {
    let (l, _) = pos_of(text, needle);
    let len = text.lines().nth(l as usize).unwrap().chars().count() as u32;
    range(l, 0, l, len)
}

// ---------------------------------------------------------------------------
// Wikilinks
// ---------------------------------------------------------------------------

/// `[[` offers only the open files' referenceables; then `[[F` .. `[[Functor#Cov`
/// narrows to the heading, which is inserted verbatim (not slugged).
#[test]
fn wikilink_typing_narrows_to_heading() {
    let mut s = start("wl_heading");
    let functor = s.open("Functor.md");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Functor#Cov");
    assert_eq!(steps.len(), 13);

    // `[`: footnote completer, no footnotes in the scratch note.
    assert!(check_list(&steps[0]).is_empty());

    // `[[`: only open files (Scratch.md, Functor.md), oldest mtime first.
    let items = check_wiki_step(&steps[1], 0, 2);
    let functor_items = [
        "Functor",
        "functors",
        "covariant functor",
        "Functor#Functor",
        "Functor#Definition",
        "Functor#Examples",
        "Functor#Covariant vs. contravariant",
        "Functor#Composition",
        "Functor#Related",
        "Functor#^fdef",
        "Functor#^flaws",
    ];
    let mut expected: Vec<&str> = functor_items.to_vec();
    expected.push("Scratch");
    assert_eq!(sorted_labels(&items), strs(&expected));
    assert_eq!(items.len(), 12);
    // Functor.md (copied first) is older than Scratch.md, so Scratch comes last.
    assert_eq!(items.last().unwrap()["label"], json!("Scratch"));
    for it in &items {
        assert_eq!(it["textEdit"]["range"], range(2, 2, 2, 2));
    }
    assert_eq!(find_item(&items, "functors")["kind"], json!(13));
    assert_eq!(find_item(&items, "Functor#^fdef")["kind"], json!(18));

    // `[[F`: a full page of candidates, all fuzzy matches of "F" (smart case).
    let items = check_wiki_step(&steps[2], 0, 3);
    assert_eq!(items.len(), 20);

    for step in &steps[3..] {
        check_wiki_step(step, 0, step.cursor.1);
    }

    // `[[Functor`: exact match is preselected (and only it).
    let items = check_wiki_step(&steps[8], 0, 9);
    let functor_item = find_item(&items, "Functor");
    assert_eq!(functor_item["kind"], json!(17));
    assert_eq!(functor_item["preselect"], json!(true));
    assert_eq!(
        items
            .iter()
            .filter(|i| i["preselect"] == json!(true))
            .count(),
        1
    );
    assert!(items
        .iter()
        .any(|i| i["label"] == json!("Functor category")));

    // `[[Functor#`: every Functor heading and block is offered.
    let items = check_wiki_step(&steps[9], 0, 10);
    let labels_now = labels(&items);
    for l in &functor_items[3..] {
        assert!(
            labels_now.contains(&l.to_string()),
            "{l} missing from {labels_now:?}"
        );
    }

    // `[[Functor#Cov`: exactly the heading.
    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 13);
    assert_eq!(labels(&items), vec!["Functor#Covariant vs. contravariant"]);
    let item = &items[0];
    assert_eq!(item["kind"], json!(18));
    assert_eq!(item["preselect"], json!(false));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Functor#Covariant vs. contravariant]]$0")
    );
    // Heading slugs are off by default: no `Covariant-vs.-contravariant`.
    assert!(!item["textEdit"]["newText"].as_str().unwrap().contains('-'));

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[[Functor#Covariant vs. contravariant]]\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(
            "Functor.md",
            line_range_of(&functor, "## Covariant vs. contravariant")
        )]
    );
}

/// `[[Functor#^` lists block ids, best (the file's own) first.
#[test]
fn wikilink_block_reference() {
    let mut s = start("wl_block");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Functor#^");
    for step in &steps[1..] {
        check_wiki_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 11);
    let expected = [
        ("Functor#^fdef", "Functor.md"),
        ("Functor#^flaws", "Functor.md"),
        ("Functor category#^7e6004", "Functor category.md"),
        ("Free functor#^2f0c59", "Free functor.md"),
        ("Forgetful functor#^742c98", "Forgetful functor.md"),
        (
            "Full and faithful functors#^699304",
            "Full and faithful functors.md",
        ),
    ];
    assert_eq!(sorted_labels(&items), strs(&expected.map(|e| e.0)));
    for (label, file) in expected {
        let id = label.split('^').nth(1).unwrap();
        assert!(
            s.vault.read(file).contains(&format!(" ^{id}\n")),
            "{file} has no ^{id}"
        );
        assert_eq!(find_item(&items, label)["kind"], json!(18));
    }
    // The two Functor blocks tie for the best score.
    assert_eq!(
        sorted(labels(&items[..2])),
        strs(&["Functor#^fdef", "Functor#^flaws"])
    );

    let item = find_item(&items, "Functor#^flaws");
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Functor#^flaws]]\n");
    s.change(SCRATCH, &applied);
    let functor = s.vault.read("Functor.md");
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("Functor.md", range_of(&functor, "^flaws"))]
    );
}

/// `[[2025-` .. `[[2025-03-14`: daily notes narrow to one file and its headings.
#[test]
fn wikilink_daily_note_by_date() {
    let mut s = start("wl_daily_date");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[2025-03-14");
    for step in &steps[2..] {
        check_wiki_step(step, 0, step.cursor.1);
    }
    let items = check_wiki_step(&steps[6], 0, 7); // `[[2025-`
    assert_eq!(items.len(), 20);
    assert!(
        labels(&items).iter().all(|l| l.starts_with("2025-")),
        "{:?}",
        labels(&items)
    );

    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 12);
    assert_eq!(
        sorted_labels(&items),
        strs(&[
            "2025-03-14",
            "2025-03-14#Friday, 14 March 2025",
            "2025-03-14#Agenda",
            "2025-03-14#Tasks",
            "2025-03-14#Log"
        ])
    );
    let item = find_item(&items, "2025-03-14");
    assert_eq!(item["kind"], json!(17));
    assert_eq!(item["preselect"], json!(true));
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[2025-03-14]]\n");
    s.change(SCRATCH, &applied);
    assert_eq!(def(&mut s, SCRATCH, (2, 4)), file_loc("2025-03-14.md"));
}

/// Issue #270/#278: with auto-paired `]]` after the cursor the edit swallows
/// them, so accepting does not duplicate the brackets.
#[test]
fn wikilink_autopaired_brackets_not_duplicated() {
    let mut s = start_with_scratch("wl_autopair", "Study plan for the week.\n\n[[]]\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 2), "Fun");
    for step in &steps {
        let items = check_wiki_step(step, 0, step.cursor.1 + 2);
        assert!(!items.is_empty());
    }
    let last = steps.last().unwrap();
    assert_eq!(last.text, "Study plan for the week.\n\n[[Fun]]\n");
    let items = items_of(&last.resp);
    let applied = apply_completion(&last.text, find_item(&items, "Functor"), last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Functor]]\n");
}

/// The partial link being typed inside `[[...]]` is itself an unresolved
/// reference; it is not offered back as a candidate.
#[test]
fn wikilink_partial_link_not_offered_as_unresolved() {
    let mut s = start_with_scratch("wl_partial", "Study plan for the week.\n\n[[]]\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 2), "Grot");
    for step in &steps {
        let typed = step.typed_from(2);
        let items = check_wiki_step(step, 0, step.cursor.1 + 2);
        assert!(
            !labels(&items).contains(&typed),
            "{typed:?} offered as its own candidate"
        );
    }
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let construction = find_item(&items, "Grothendieck construction");
    assert_eq!(construction["kind"], json!(14));
    assert_eq!(
        find_item(&items, "Grothendieck topology")["kind"],
        json!(17)
    );
    assert_eq!(
        find_item(&items, "Grothendieck fibration")["kind"],
        json!(17)
    );
    let applied = apply_completion(&last.text, construction, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[[Grothendieck construction]]\n"
    );
}

/// `[[nat` offers the `natural map` alias, inserted as `File|alias`.
#[test]
fn wikilink_alias() {
    let mut s = start("wl_alias");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[nat");
    for step in &steps[2..] {
        check_wiki_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 5);
    assert_eq!(items.len(), 20);
    for alias in ["natural map", "nat trans"] {
        let it = find_item(&items, alias);
        assert_eq!(it["kind"], json!(13));
        assert_eq!(
            it["labelDetails"]["description"],
            json!("Alias: Natural transformation")
        );
        assert_eq!(
            it["textEdit"]["newText"],
            json!(format!("Natural transformation|${{1:{alias}}}]]$0"))
        );
    }
    let applied = apply_completion(&last.text, find_item(&items, "natural map"), last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[[Natural transformation|natural map]]\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 30)),
        file_loc("Natural transformation.md")
    );
}

/// `[[Homot` offers the unresolved `Homotopy type theory` (used across the vault).
#[test]
fn wikilink_unresolved_candidate() {
    let mut s = start("wl_unresolved");
    let uses = occurrences(&s, &["[[Homotopy type theory]]"]).len();
    assert_eq!(uses, 11); // cross-check: 10 daily notes + Higher/Higher category theory (the markdown link in Curry–Howard–Lambek correspondence is not a wikilink use)
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Homot");
    for step in &steps[2..] {
        check_wiki_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 7);
    let item = top_item(&items);
    assert_eq!(item["label"], json!("Homotopy type theory"));
    assert_eq!(item["kind"], json!(14));
    assert_eq!(item["labelDetails"], json!({"description": "Unresolved"}));
    assert_eq!(items.iter().filter(|i| i["kind"] == json!(14)).count(), 1);
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[[Homotopy type theory]]\n"
    );
    s.change(SCRATCH, &applied);
    let diags = s.wait_diagnostics(SCRATCH, "unresolved link", |d| !d.is_empty());
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0]["range"], range(2, 0, 2, 24));
    assert_eq!(
        diags[0]["message"],
        // This link, the wikilink uses, and the markdown link in
        // Curry–Howard–Lambek correspondence all name the missing note.
        json!(format!("Unresolved Reference used {} times", uses + 2))
    );
    assert_eq!(def(&mut s, SCRATCH, (2, 4)), vec![]);
}

/// `[[today`, `[[tomorrow`, `[[yesterday` offer the relative daily notes
/// computed from the current date and insert the formatted date.
#[test]
fn wikilink_daily_relative_names() {
    let mut s = start("wl_daily_rel");
    let today = today();
    for (word, date, count) in [
        ("today", today, None),
        ("tomorrow", today.succ_opt().unwrap(), Some(1)),
        ("yesterday", today.pred_opt().unwrap(), Some(1)),
    ] {
        s.change(SCRATCH, SCRATCH_TEXT);
        let date = date.format("%Y-%m-%d").to_string();
        let steps = type_steps(&mut s, SCRATCH, (2, 0), &format!("[[{word}"));
        for step in &steps[2..] {
            check_wiki_step(step, 0, step.cursor.1);
        }
        let last = steps.last().unwrap();
        let items = check_wiki_step(last, 0, 2 + word.len() as u32);
        if let Some(n) = count {
            assert_eq!(items.len(), n, "{word}: {:?}", labels(&items));
        }
        let item = top_item(&items);
        assert_eq!(item["label"], json!(format!("{word}: {date}")));
        assert_eq!(item["kind"], json!(23));
        assert_eq!(item["preselect"], json!(true));
        assert_eq!(item["textEdit"]["newText"], json!(format!("{date}]]$0")));
        let applied = apply_completion(&last.text, item, last.cursor);
        assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
    }
}

/// A note in a folder completes by its file stem and the link resolves.
#[test]
fn wikilink_note_in_folder() {
    let mut s = start("wl_folder");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Pullb");
    for step in &steps[2..] {
        check_wiki_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_wiki_step(last, 0, 7);
    assert_eq!(
        sorted_labels(&items),
        strs(&[
            "Pullback",
            "Pullback#Pullback",
            "Pullback#Definition",
            "Pullback#Examples",
            "Pullback#Related",
            "Pullback#^pbdef",
            "Pullback#^pbuniv"
        ])
    );
    let item = find_item(&items, "Pullback");
    assert_eq!(item["kind"], json!(17));
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Pullback]]\n");
    s.change(SCRATCH, &applied);
    assert_eq!(def(&mut s, SCRATCH, (2, 4)), file_loc("Limits/Pullback.md"));
}

// ---------------------------------------------------------------------------
// Markdown links
// ---------------------------------------------------------------------------

/// `[](Adj` replaces the whole partial link with `[title](<path>)`.
#[test]
fn markdown_link_file() {
    let mut s = start("md_file");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[](Adj");
    assert!(check_list(&steps[0]).is_empty()); // `[`
    assert!(check_list(&steps[1]).is_empty()); // `[]`
    for step in &steps[2..] {
        check_md_step(step, 0, step.cursor.1);
    }
    // `[](`: no path yet, the current note is the candidate.
    assert!(labels(&items_of(&steps[2].resp)).contains(&"Scratch".to_string()));

    let last = steps.last().unwrap();
    let items = check_md_step(last, 0, 6);
    assert_eq!(
        sorted_labels(&items),
        strs(&[
            "Adjoint functors",
            "Adjoint functors#Adjoint functors",
            "Adjoint functors#Definition",
            "Adjoint functors#Examples",
            "Adjoint functors#Properties",
            "Adjoint functors#Related",
            "Adjoint functors#^adjdef",
            "Adjoint functors#^adjunit",
            "Adjoint functor theorem",
            "Adjoint functor theorem#Adjoint functor theorem",
            "Adjoint functor theorem#Definition",
            "Adjoint functor theorem#Examples",
            "Adjoint functor theorem#Related",
            "Adjoint functor theorem#^61659c",
            "Category theory MOC#Adjunctions and monads",
            "Monads and adjunctions MOC#Adjunctions",
        ])
    );
    let item = find_item(&items, "Adjoint functors");
    assert_eq!(item["kind"], json!(17));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("[${1:Adjoint functors}](<Adjoint functors>)")
    );
    assert_eq!(
        find_item(&items, "Adjoint functors#Properties")["textEdit"]["newText"],
        json!("[${1:Properties}](<Adjoint functors#Properties>)")
    );
    assert_eq!(
        find_item(&items, "Adjoint functors#^adjdef")["textEdit"]["newText"],
        json!("[${1:}](<Adjoint functors#^adjdef>)")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[Adjoint functors](<Adjoint functors>)\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 25)),
        file_loc("Adjoint functors.md")
    );
}

/// `[](Functor#Def`: heading candidates; the heading text becomes the display.
#[test]
fn markdown_link_heading() {
    let mut s = start("md_heading");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[](Functor#Def");
    for step in &steps[2..] {
        check_md_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_md_step(last, 0, 14);
    assert_eq!(
        sorted_labels(&items),
        strs(&[
            "Functor#Definition",
            "Functor category#Definition",
            "Free functor#Definition",
            "Forgetful functor#Definition",
            "Full and faithful functors#Definition"
        ])
    );
    let item = top_item(&items);
    assert_eq!(item["label"], json!("Functor#Definition"));
    assert_eq!(item["kind"], json!(18));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("[${1:Definition}](Functor#Definition)")
    );
    assert_eq!(
        find_item(&items, "Free functor#Definition")["textEdit"]["newText"],
        json!("[${1:Definition}](<Free functor#Definition>)")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[Definition](Functor#Definition)\n"
    );
    s.change(SCRATCH, &applied);
    let functor = s.vault.read("Functor.md");
    assert_eq!(
        def(&mut s, SCRATCH, (2, 20)),
        vec![loc("Functor.md", line_range_of(&functor, "## Definition"))]
    );
}

/// Typing the `.md` extension still matches; the inserted path drops it
/// (`include_md_extension_md_link` is off by default).
#[test]
fn markdown_link_with_typed_md_extension() {
    let mut s = start("md_ext");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[](Adjoint functors.md");
    for step in &steps[2..] {
        check_md_step(step, 0, step.cursor.1);
    }
    let last = steps.last().unwrap();
    let items = check_md_step(last, 0, 22);
    assert_eq!(
        sorted_labels(&items),
        strs(&[
            "Adjoint functors",
            "Adjoint functors#Adjoint functors",
            "Adjoint functors#Definition",
            "Adjoint functors#Examples",
            "Adjoint functors#Properties",
            "Adjoint functors#Related",
            "Adjoint functors#^adjdef",
            "Adjoint functors#^adjunit",
            "Adjoint functor theorem#Examples",
        ])
    );
    let item = find_item(&items, "Adjoint functors");
    assert_eq!(item["filterText"], json!("[](Adjoint functors.md"));
    assert_eq!(
        find_item(&items, "Adjoint functors#Definition")["filterText"],
        json!("[](Adjoint functors.md#Definition")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[Adjoint functors](<Adjoint functors>)\n"
    );
}

/// With an auto-paired `)` after the cursor the edit covers it.
#[test]
fn markdown_link_autopaired_paren() {
    let mut s = start_with_scratch("md_autopair", "Study plan for the week.\n\n[]()\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 3), "Adj");
    for step in &steps {
        let items = check_md_step(step, 0, step.cursor.1 + 1);
        assert!(!items.is_empty());
    }
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let applied = apply_completion(
        &last.text,
        find_item(&items, "Adjoint functors"),
        last.cursor,
    );
    assert_eq!(
        applied,
        "Study plan for the week.\n\n[Adjoint functors](<Adjoint functors>)\n"
    );
}

// ---------------------------------------------------------------------------
// Block completion (`[[ ` + text)
// ---------------------------------------------------------------------------

/// `[[ prototypical repr` finds an unindexed line of Functor.md; accepting
/// inserts `File#^id|query` and the item's `apply_edits` command appends
/// `^id` to that line, after which the link resolves.
#[test]
fn unindexed_block_reference_end_to_end() {
    let mut s = start("block_unindexed");
    let functor = s.vault.read("Functor.md");
    let target_line = "- [[Hom functor|Hom functors]] Hom(A, -) are the prototypical [[Representable functor|representables]].";
    let (tl, _) = pos_of(&functor, target_line);
    assert_eq!(tl, 17);
    let tlen = target_line.chars().count() as u32;

    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ prototypical repr");
    for step in &steps[2..] {
        let typed = step.typed_from(2);
        let items = check_list(step);
        assert!(!items.is_empty(), "after {:?}", step.text);
        check_scores_non_increasing(&items, &step.text);
        for it in &items {
            assert_eq!(it["textEdit"]["range"], range(2, 2, 2, step.cursor.1));
            assert_eq!(it["insertTextFormat"], json!(2));
            assert_eq!(it["filterText"], json!(typed));
            let nt = it["textEdit"]["newText"].as_str().unwrap();
            let suffix = format!("|${{1:{}}}]]$0", typed.trim());
            assert!(nt.ends_with(&suffix), "{nt} vs {suffix}");
            let refname = nt.strip_suffix(&suffix).unwrap();
            let (_, id) = refname.split_once("#^").expect("block refname");
            match it["kind"].as_u64().unwrap() {
                1 => {
                    let cmd = &it["command"];
                    assert_eq!(cmd["command"], json!("apply_edits"));
                    assert_eq!(cmd["title"], json!("Insert Block Reference Into File"));
                    let changes = cmd["arguments"][0]["changes"].as_object().unwrap();
                    assert_eq!(changes.len(), 1);
                    let edits = changes.values().next().unwrap().as_array().unwrap();
                    assert_eq!(edits.len(), 1);
                    assert_eq!(edits[0]["newText"], json!(format!("   ^{id}")));
                    assert_eq!(id.len(), 5);
                }
                18 => {
                    assert_eq!(it["labelDetails"]["detail"], json!("Indexed Block"));
                    assert!(it.get("command").is_none_or(|c| c.is_null()));
                    assert!(
                        it["label"].as_str().unwrap().ends_with(&format!(" ^{id}")),
                        "{it}"
                    );
                }
                k => panic!("unexpected kind {k}: {it}"),
            }
        }
    }

    let last = steps.last().unwrap();
    let items = check_list(last);
    let item = top_item(&items);
    assert_eq!(item["label"], json!(target_line));
    assert_eq!(item["kind"], json!(1));
    let args = item["command"]["arguments"].clone();
    let changes = args[0]["changes"].as_object().unwrap();
    let (uri, edits) = changes.iter().next().unwrap();
    assert_eq!(uri, &s.uri("Functor.md"));
    assert_eq!(edits[0]["range"], range(tl, tlen, tl, tlen));
    let id = edits[0]["newText"]
        .as_str()
        .unwrap()
        .trim()
        .strip_prefix('^')
        .unwrap()
        .to_string();
    assert_eq!(
        item["textEdit"]["newText"],
        json!(format!("Functor#^{id}|${{1:prototypical repr}}]]$0"))
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        format!("Study plan for the week.\n\n[[Functor#^{id}|prototypical repr]]\n")
    );
    s.change(SCRATCH, &applied);
    s.save(SCRATCH); // the command's edit triggers a rebuild from disk
    let diags = s.wait_diagnostics(SCRATCH, "the not-yet-indexed block link", |d| d.len() == 1);
    assert_eq!(
        diags[0]["range"],
        range(
            2,
            0,
            2,
            applied.lines().nth(2).unwrap().chars().count() as u32
        )
    );

    // The editor runs the item's command; the server asks it to apply the edit.
    let resp = s.execute_command("apply_edits", args.as_array().unwrap().clone());
    assert!(resp.get("error").is_none(), "{resp}");
    assert_eq!(s.applied_edits(), vec![args[0].clone()]);
    let expected_functor = functor.replacen(target_line, &format!("{target_line}   ^{id}"), 1);
    assert_eq!(s.vault.read("Functor.md"), expected_functor);

    // The server sees the new block: the link resolves and its diagnostic clears.
    s.wait_diagnostics(SCRATCH, "block link resolved", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc(
            "Functor.md",
            range_of(&expected_functor, &format!("^{id}"))
        )]
    );
}

/// An already-indexed block is offered as a plain reference (no command).
#[test]
fn indexed_block_reference() {
    let mut s = start("block_indexed");
    let nt = s.vault.read("Natural transformation.md");
    let target = nt
        .lines()
        .find(|l| l.ends_with("^ntsquare"))
        .unwrap()
        .to_string();
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ naturality square commutes");
    for step in &steps[2..] {
        check_list(step);
    }
    let last = steps.last().unwrap();
    let items = check_list(last);
    check_scores_non_increasing(&items, &last.text);
    let item = top_item(&items);
    assert_eq!(item["label"], json!(target));
    assert_eq!(item["kind"], json!(18));
    assert_eq!(item["labelDetails"], json!({"detail": "Indexed Block"}));
    assert!(item.get("command").is_none_or(|c| c.is_null()));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Natural transformation#^ntsquare|${1:naturality square commutes}]]$0")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Natural transformation#^ntsquare|naturality square commutes]]\n");
    s.change(SCRATCH, &applied);
    assert_eq!(
        def(&mut s, SCRATCH, (2, 5)),
        vec![loc("Natural transformation.md", range_of(&nt, "^ntsquare"))]
    );
}

// ---------------------------------------------------------------------------
// Tags, footnotes, callouts
// ---------------------------------------------------------------------------

fn check_tag_step(step: &Step, start: u32) -> Vec<Value> {
    let items = check_list(step);
    check_scores_non_increasing(&items, &step.text);
    let typed = step.typed_from(start + 1);
    for it in &items {
        let label = it["label"].as_str().unwrap();
        assert_eq!(it["kind"], json!(14));
        assert_eq!(it["filterText"], json!(format!("#{label}")));
        assert_eq!(it["textEdit"]["newText"], json!(format!("#{label}")));
        assert_eq!(
            it["textEdit"]["range"],
            range(step.cursor.0, start, step.cursor.0, step.cursor.1)
        );
        assert!(fuzzy(&typed, label), "{label} vs {typed}");
        let detail = it["labelDetails"]["detail"].as_str().unwrap();
        assert!(
            detail.ends_with(" references") || detail == "1 reference",
            "{detail}"
        );
    }
    items
}

#[test]
fn tag_completion_hierarchical() {
    let mut s = start("tag_ct");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#ct/");
    for step in &steps {
        check_tag_step(step, 0);
    }
    // `#`: every tag in the vault, once; tags inside code are not tags.
    assert_eq!(
        sorted_labels(&items_of(&steps[0].resp)),
        strs(&[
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
            "code"
        ])
    );
    let last = steps.last().unwrap();
    let items = check_tag_step(last, 0);
    let subtags = [
        "basics",
        "adjunctions",
        "homological",
        "monoidal",
        "limits",
        "higher",
        "monads",
        "topos",
    ];
    let expected: Vec<String> = sorted(subtags.iter().map(|t| format!("ct/{t}")).collect());
    assert_eq!(sorted_labels(&items), expected);
    for t in subtags {
        let tag = format!("ct/{t}");
        let n = occurrences(&s, &[&tag]).len();
        assert_eq!(
            find_item(&items, &tag)["labelDetails"]["detail"],
            json!(format!("{n} references"))
        );
    }
    assert_eq!(
        find_item(&items, "ct/basics")["labelDetails"]["detail"],
        json!("41 references")
    );
    assert_eq!(
        find_item(&items, "ct/topos")["labelDetails"]["detail"],
        json!("13 references")
    );
    let applied = apply_completion(&last.text, find_item(&items, "ct/limits"), last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#ct/limits\n");
}

#[test]
fn tag_completion_prefix() {
    let mut s = start("tag_rev");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#rev");
    for step in &steps {
        check_tag_step(step, 0);
    }
    let last = steps.last().unwrap();
    let items = check_tag_step(last, 0);
    assert_eq!(labels(&items), vec!["review"]);
    assert_eq!(occurrences(&s, &["#review"]).len(), 100);
    assert_eq!(items[0]["labelDetails"]["detail"], json!("100 references"));
    let applied = apply_completion(&last.text, &items[0], last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#review\n");
}

/// Issue #31: a tag after another tag on the same line still completes.
#[test]
fn tag_completion_after_another_tag() {
    let mut s = start("tag_second");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "#review #ct/li");
    // After the space nothing is being completed.
    assert!(
        check_list(&steps[7]).is_empty(),
        "{:?}",
        labels(&items_of(&steps[7].resp))
    );
    for step in &steps[8..] {
        check_tag_step(step, 8);
    }
    let last = steps.last().unwrap();
    let items = check_tag_step(last, 8);
    assert_eq!(
        sorted_labels(&items),
        strs(&["ct/limits", "ct/homological"])
    );
    assert_eq!(top_item(&items)["label"], json!("ct/limits"));
    let applied = apply_completion(&last.text, top_item(&items), last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n#review #ct/limits\n");
}

/// Typing `[` in a note with a footnote definition offers `^cat`; the client
/// inserts the label (no textEdit) and the reference resolves.
#[test]
fn footnote_completion() {
    let mut s = start("footnote");
    let functor = s.open("Functor.md");
    let line = "- Every [[Monoid]] homomorphism is a functor between one-object categories.";
    let (l, c) = pos_of(&functor, line);
    let at = (l, c + line.chars().count() as u32);
    let steps = type_steps(&mut s, "Functor.md", at, "[");
    let items = check_list(&steps[0]);
    assert_eq!(labels(&items), vec!["^cat"]);
    let item = &items[0];
    assert_eq!(item["kind"], json!(18));
    assert!(item.get("textEdit").is_none_or(|t| t.is_null()));
    assert!(item["filterText"]
        .as_str()
        .unwrap()
        .starts_with("^cat[^cat]: Cat itself is large"));
    let applied = apply_completion(&steps[0].text, item, steps[0].cursor);
    s.change("Functor.md", &applied);
    let end = type_steps(&mut s, "Functor.md", (l, at.1 + 5), "]");
    let expected = functor.replacen(line, &format!("{line}[^cat]"), 1);
    assert_eq!(end[0].text, expected);
    assert_eq!(
        def(&mut s, "Functor.md", (l, at.1 + 2)),
        vec![loc("Functor.md", line_range_of(&expected, "[^cat]: Cat"))]
    );
}

fn check_callout_step(step: &Step, depth: usize) -> Vec<Value> {
    // 20 on main (truncation bug), all 27 once fixed; see assert_callout_labels.
    let items = check_list_max(step, 27);
    let prefix = "> ".repeat(depth);
    for it in &items {
        let label = it["label"].as_str().unwrap();
        assert_eq!(it["kind"], json!(15));
        assert_eq!(it["insertTextFormat"], json!(2));
        assert_eq!(
            it["textEdit"]["range"],
            range(step.cursor.0, 0, step.cursor.0, step.cursor.1)
        );
        assert_eq!(
            it["textEdit"]["newText"],
            json!(format!(
                "{prefix}[!{label}] ${{1:Title}}\n{prefix}${{2:Description}}"
            ))
        );
    }
    items
}

const FIRST_20_CALLOUTS: [&str; 20] = [
    "note",
    "abstract",
    "summary",
    "tldr",
    "info",
    "todo",
    "tip",
    "hint",
    "important",
    "success",
    "check",
    "done",
    "question",
    "help",
    "faq",
    "warning",
    "caution",
    "attention",
    "failure",
    "fail",
];

/// Main sends only the first 20 of the 27 callouts (truncation bug, pinned by
/// the ignored bug_callout_completion_offers_all_27_types); accept 20 or 27 so
/// these tests stay valid when that is fixed. The order is always the defined one.
fn assert_callout_labels(items: &[Value]) {
    let l = labels(items);
    assert!(l.len() == 20 || l.len() == 27, "{l:?}");
    assert_eq!(l[..20].to_vec(), FIRST_20_CALLOUTS.to_vec());
}

#[test]
fn callout_completion() {
    let mut s = start("callout");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
    for step in &steps {
        let items = check_callout_step(step, 1);
        assert_callout_labels(&items);
    }
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(
        find_item(&items, "caution")["labelDetails"]["detail"],
        json!("alias of Warning")
    );
    assert!(find_item(&items, "warning")
        .get("labelDetails")
        .is_none_or(|d| d.is_null()));
    let applied = apply_completion(&last.text, find_item(&items, "warning"), last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n> [!warning] Title\n> Description\n"
    );
}

#[test]
fn callout_completion_nested() {
    let mut s = start("callout_nested");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> > ");
    for (i, step) in steps.iter().enumerate() {
        check_callout_step(step, if i < 2 { 1 } else { 2 });
    }
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_callout_labels(&items);
    let applied = apply_completion(&last.text, find_item(&items, "tip"), last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\n> > [!tip] Title\n> > Description\n"
    );
}

// ---------------------------------------------------------------------------
// Code
// ---------------------------------------------------------------------------

/// Nothing completes inside a backtick fence: neither links nor tags.
#[test]
fn no_completion_inside_backtick_fence() {
    let mut s = start("code_fence");
    let cs = s.open("Code snippets.md");
    let line = "fmap :: (a -> b) -> f a -> f b";
    let (l, c) = pos_of(&cs, line);
    let at = (l, c + line.chars().count() as u32);
    for typed in [" [[Fun", " #ct/"] {
        s.change("Code snippets.md", &cs);
        for step in type_steps(&mut s, "Code snippets.md", at, typed) {
            assert!(
                items_of(&step.resp).is_empty(),
                "{typed:?}: {:?}",
                labels(&items_of(&step.resp))
            );
        }
    }
    // Existing link- and tag-like text in the fence.
    s.change("Code snippets.md", &cs);
    for needle in ["[[Functor]] in a comment", "#functor-law"] {
        let (l, c) = pos_of(&cs, needle);
        assert!(
            s.completion("Code snippets.md", (l, c + 4)).is_empty(),
            "{needle}"
        );
    }
}

/// Nothing completes inside inline code.
#[test]
fn no_completion_inside_inline_code() {
    let mut s = start_with_scratch("code_inline", "Study plan for the week.\n\nUse ``.\n");
    for step in type_steps(&mut s, SCRATCH, (2, 5), "[[Fun") {
        assert!(
            items_of(&step.resp).is_empty(),
            "{:?}: {:?}",
            step.text,
            labels(&items_of(&step.resp))
        );
    }
    let cs = s.open("Code snippets.md");
    let (l, c) = pos_of(&cs, "[[double brackets]]");
    assert!(s.completion("Code snippets.md", (l, c + 5)).is_empty());
    let (l, c) = pos_of(&cs, "#tag` for");
    assert!(s.completion("Code snippets.md", (l, c + 3)).is_empty());
}

// ---------------------------------------------------------------------------
// Known bugs (ignored)
// ---------------------------------------------------------------------------

/// Clients sort by `sortText` ascending (lexically); the server sends the raw
/// score, so the best match sorts last.
#[test]
fn bug_sort_text_orders_best_first() {
    let mut s = start("bug_sort");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Functor#^");
    let items = items_of(&steps.last().unwrap().resp);
    let best = top_item(&items)["label"].clone();
    let mut by_sort_text = items.clone();
    by_sort_text.sort_by(|a, b| a["sortText"].as_str().cmp(&b["sortText"].as_str()));
    let client_first = &by_sort_text[0];
    assert_eq!(
        scores(std::slice::from_ref(client_first))[0],
        scores(&items)[0],
        "client shows {} first; server's best is {best}",
        client_first["label"]
    );
}

#[test]
fn bug_callout_completion_offers_all_27_types() {
    let mut s = start("bug_callout");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "> ");
    let items = items_of(&steps.last().unwrap().resp);
    let l = labels(&items);
    for t in [
        "missing", "danger", "error", "bug", "example", "quote", "cite",
    ] {
        assert!(l.contains(&t.to_string()), "{t} missing from {l:?}");
    }
    assert_eq!(items.len(), 27);
}

/// At the end of a file without a trailing newline the edit ends at
/// `chars_in_line - 1`, one before the cursor.
#[test]
fn bug_wikilink_completion_at_eof_without_newline() {
    let mut s = start_with_scratch("bug_eof", "Study plan for the week.\n\n");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Fun");
    let last = steps.last().unwrap();
    assert_eq!(last.text, "Study plan for the week.\n\n[[Fun");
    let items = items_of(&last.resp);
    let item = find_item(&items, "Functor");
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 5));
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Functor]]");
}

#[test]
fn bug_wikilink_autopaired_at_eof_without_newline() {
    let mut s = start_with_scratch("bug_eof_pair", "Study plan for the week.\n\n[[]]");
    let steps = type_steps(&mut s, SCRATCH, (2, 2), "Fun");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let applied = apply_completion(&last.text, find_item(&items, "Functor"), last.cursor);
    assert_eq!(applied, "Study plan for the week.\n\n[[Functor]]");
}

/// The wikilink edit always extends two characters past the cursor (to
/// swallow auto-paired `]]`), even when what follows is ordinary text.
#[test]
fn bug_wikilink_completion_swallows_following_text() {
    let mut s = start_with_scratch(
        "bug_swallow",
        "Study plan for the week.\n\nSee  for details.\n",
    );
    let steps = type_steps(&mut s, SCRATCH, (2, 4), "[[Fun");
    let last = steps.last().unwrap();
    assert_eq!(
        last.text,
        "Study plan for the week.\n\nSee [[Fun for details.\n"
    );
    let items = items_of(&last.resp);
    let applied = apply_completion(&last.text, find_item(&items, "Functor"), last.cursor);
    assert_eq!(
        applied,
        "Study plan for the week.\n\nSee [[Functor]] for details.\n"
    );
}

#[test]
fn bug_wikilink_folder_qualified_typing() {
    let mut s = start("bug_folder");
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[Limits/Pu");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert!(!items.is_empty(), "no candidates for [[Limits/Pu");
    let applied = apply_completion(&last.text, top_item(&items), last.cursor);
    assert!(
        applied.contains("[[Limits/Pullback]]") || applied.contains("[[Pullback]]"),
        "{applied}"
    );
}

/// `Vault::select_blocks` uses `RopeSlice::as_str()`, which is `None` for lines
/// that span two rope chunks; those lines are never offered.
#[test]
fn bug_block_completion_misses_lines_across_rope_chunks() {
    let mut s = start("bug_chunks");
    let rl = s.vault.read("Reading list.md");
    let mut missing = vec![];
    for k in 1..=30u32 {
        let q = format!("{k:03}. Re-read");
        let line = rl
            .lines()
            .find(|l| l.contains(&q))
            .unwrap()
            .trim()
            .to_string();
        s.change(SCRATCH, &format!("Study plan for the week.\n\n[[ {q}\n"));
        let items = s.completion(SCRATCH, (2, (q.len() + 3) as u32));
        if !items.iter().any(|i| i["label"] == json!(line)) {
            missing.push(k);
        }
    }
    assert_eq!(missing, Vec::<u32>::new());
}

/// The block-id edit is placed at `byte_len(line incl. newline) - 1`; on a last
/// line without a newline that is before the final character.
#[test]
fn bug_unindexed_block_on_last_line_without_newline() {
    let vault = TempVault::new("bug_block_eof");
    vault.write(SCRATCH, SCRATCH_TEXT);
    vault.write(
        "Glossary.md",
        "# Glossary\n\nTerms.\n\nA presheaf is a functor out of the opposite category",
    );
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    let steps = type_steps(&mut s, SCRATCH, (2, 0), "[[ presheaf is a functor out");
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(
        &items,
        "A presheaf is a functor out of the opposite category",
    );
    assert_eq!(item["kind"], json!(1));
    let args = item["command"]["arguments"].as_array().unwrap().clone();
    let id = item["textEdit"]["newText"]
        .as_str()
        .unwrap()
        .split("#^")
        .nth(1)
        .unwrap()[..5]
        .to_string();
    s.execute_command("apply_edits", args);
    assert_eq!(
        s.vault.read("Glossary.md"),
        format!(
            "# Glossary\n\nTerms.\n\nA presheaf is a functor out of the opposite category   ^{id}"
        )
    );
}

/// The "block under the cursor" filter compares only line/character, not the
/// file, so blocks in other notes whose range spans the cursor position are
/// dropped.
#[test]
fn bug_block_completion_drops_other_files_blocks_at_cursor_position() {
    let vault = TempVault::new("bug_block_pos");
    vault.write(SCRATCH, SCRATCH_TEXT);
    vault.write(
        "Glossary.md",
        "# Glossary\n\nA presheaf is a functor out of the opposite category.\n",
    );
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    // Same query typed on line 4 finds the line; on line 2 (the line Glossary's block is on) it does not.
    s.change(
        SCRATCH,
        "Study plan for the week.\n\n\n\n[[ presheaf is a functor out\n",
    );
    let found_elsewhere = labels(&s.completion(SCRATCH, (4, 28)));
    let line = "A presheaf is a functor out of the opposite category.".to_string();
    assert!(found_elsewhere.contains(&line), "{found_elsewhere:?}");
    s.change(
        SCRATCH,
        "Study plan for the week.\n\n[[ presheaf is a functor out\n",
    );
    let on_line_2 = labels(&s.completion(SCRATCH, (2, 28)));
    assert!(on_line_2.contains(&line), "{on_line_2:?}");
}

/// Code blocks are found by a regex for backtick fences at line start only.
#[test]
fn bug_no_completion_inside_tilde_fence() {
    let mut s = start("bug_tilde");
    let cs = s.open("Code snippets.md");
    let (l, c) = pos_of(&cs, "[[Monad]] inside a tilde fence");
    let items = s.completion("Code snippets.md", (l, c + 4));
    assert!(items.is_empty(), "{:?}", labels(&items));
}

#[test]
fn bug_no_completion_inside_list_indented_fence() {
    let mut s = start("bug_indented");
    let cs = s.open("Code snippets.md");
    let (l, c) = pos_of(&cs, "[[not_a_wikilink_in_indented_fence]]");
    let items = s.completion("Code snippets.md", (l, c + 4));
    assert!(items.is_empty(), "{:?}", labels(&items));
}

fn completion_answers(s: &mut Server, pos: (u32, u32)) -> Option<Value> {
    let uri = s.uri(SCRATCH);
    let id = s.send_request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": position(pos.0, pos.1)}),
    );
    s.try_response(id, std::time::Duration::from_secs(5))
}

/// Debug builds (overflow checks on, as in `cargo test`): `character - 1` in
/// the tag completer underflows at column 0 and the handler panics.
#[test]
fn bug_completion_at_column_zero_of_heading_line() {
    let mut s = start_with_scratch("bug_col0", "# Study plan\n\n\n");
    let resp = completion_answers(&mut s, (0, 0));
    assert!(resp.is_some(), "no completion response");
    assert!(s.alive());
}

/// Debug builds: on the empty last line (after the final newline)
/// `line_chars.len() - 1` underflows in the wikilink completer.
#[test]
fn bug_completion_on_empty_last_line() {
    let mut s = start("bug_last_line");
    let resp = completion_answers(&mut s, (3, 0));
    assert!(resp.is_some(), "no completion response");
    assert!(s.alive());
}

/// Vault for the multi-word wikilink query tests: several `<P> <n> …` notes
/// that share a prefix and differ by a number, an unresolved `[[<P> 0 Launch
/// plan]]`, and a run of dated daily notes around the mocked today (whose
/// relative names, e.g. `last Tuesday: 2026-11-17`, share letters and digits
/// with a prefix such as `T1`).
fn start_numbered(name: &str, p: &str) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    vault.write(
        &format!("{p} board.md"),
        &format!("# {p} board\n\nNext: [[{p} 0 Launch plan]] then [[{p} 1 Budget]].\n"),
    );
    for rest in ["1 Budget", "2 Hiring", "10 Retro", "20 Vendors"] {
        vault.write(&format!("{p} {rest}.md"), &format!("Notes on {rest}.\n"));
    }
    for day in 1..=28 {
        vault.write(&format!("2026-01-{day:02}.md"), "Daily log.\n");
        vault.write(&format!("2026-11-{day:02}.md"), "Daily log.\n");
    }
    let mut s = Server::spawn(
        vault,
        Options {
            today: Some("2026-11-20"),
            ..Options::default()
        },
    );
    s.open(SCRATCH);
    s
}

fn is_dated(label: &str) -> bool {
    let b = label.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-'
}

/// `[[T1 0`: the space separates words of one note name; it does not start a
/// second, independent fuzzy pattern. Before the fix nucleo split the query
/// into the atoms `T1` and `0`, so dated daily notes and their headings
/// (`2025-01-14#Tuesday, 14 January 2025`: `T…1`, `0`) filled the 20-item list.
/// Editors that re-filter by the word before the cursor (Zed uses just `0`)
/// then ranked those above the intended note.
#[test]
fn multi_word_wikilink_query_does_not_match_unrelated_dated_notes() {
    for p in ["T1", "Q7"] {
        let mut s = start_numbered(&format!("multi_word_{p}"), p);
        let steps = type_steps(&mut s, SCRATCH, (2, 0), &format!("[[{p} 0"));
        let target = format!("{p} 0 Launch plan");

        // `[[P ` (trailing space): every `P …` note is offered.
        let before = labels(&items_of(&steps[steps.len() - 2].resp));
        for rest in [
            "0 Launch plan",
            "1 Budget",
            "2 Hiring",
            "10 Retro",
            "20 Vendors",
        ] {
            let want = format!("{p} {rest}");
            assert!(
                before.contains(&want),
                "{want:?} missing after `[[{p} `: {before:?}"
            );
        }

        // `[[P 0`: the unresolved target is first and nothing dated is offered.
        let last = steps.last().unwrap();
        let items = items_of(&last.resp);
        let ls = labels(&items);
        assert_eq!(ls.first(), Some(&target), "after `[[{p} 0`: {ls:?}");
        let dated: Vec<_> = ls.iter().filter(|l| is_dated(l)).collect();
        assert!(dated.is_empty(), "dated entries for `[[{p} 0`: {dated:?}");
        check_scores_non_increasing(&items, &format!("[[{p} 0"));

        let text = apply_completion(&last.text, &items[0], last.cursor);
        assert_eq!(text.lines().nth(2), Some(format!("[[{target}]]").as_str()));
    }
}
