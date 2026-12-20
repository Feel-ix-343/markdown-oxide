//! Proof tests for section E of the feature claims: daily-link completion.
//!
//! The server offers relative daily notes for the 15 days around today
//! (src/completion/link_completer.rs `MDDailyNote`): `today`, `tomorrow`,
//! `yesterday`, `next <Weekday>` for +2..+7 days and `last <Weekday>` for
//! -2..-7 days, labelled `<name>: <formatted date>` (kind 23, EVENT).
//! Every expectation is computed from `today()`, so the tests pass on any
//! date; the weekday edge cases (+7/-7 share today's weekday, +1/-1 have no
//! `next`/`last` name, +-8 are outside the window) are derived from today too.
//!
//! Interactive: one didChange per keystroke, a completion request after every
//! keystroke, then the chosen item's textEdit is applied and the resulting
//! buffer checked exactly.

#[allow(unused_imports)]
use crate::harness::*;
use chrono::{Duration, NaiveDate};
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
/// Tests type on line 2 (the empty line before the last newline).
const SCRATCH_TEXT: &str = "Study plan for the week.\n\n\n";
const ISO: &str = "%Y-%m-%d";

/// Server on a fresh copy of `fixture` with `Scratch.md` plus `extra` notes
/// written into the temp vault, `config` as `.moxide.toml`, Scratch open.
fn start(
    fixture: &'static str,
    name: &str,
    config: Option<&'static str>,
    extra: &[(String, String)],
) -> Server {
    let vault = TempVault::from_fixture(fixture, name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    for (rel, text) in extra {
        vault.write(rel, text);
    }
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    let mut s = Server::spawn(
        vault,
        Options {
            fixture,
            ..Options::default()
        },
    );
    s.open(SCRATCH);
    s
}

struct Step {
    text: String,
    cursor: (u32, u32),
    items: Vec<Value>,
}

/// Reset Scratch to `before` + `SCRATCH_TEXT`-style line and type `typed` at
/// `at`, requesting completion after every keystroke.
fn type_steps(s: &mut Server, base: &str, at: (u32, u32), typed: &str) -> Vec<Step> {
    s.change(SCRATCH, base);
    let mut steps = vec![];
    s.type_text(SCRATCH, at, typed, |srv, text, cursor| {
        let items = srv.completion(SCRATCH, cursor);
        steps.push(Step {
            text: text.to_string(),
            cursor,
            items,
        });
    });
    steps
}

fn day(offset: i64) -> NaiveDate {
    today() + Duration::days(offset)
}

/// The relative name the claim promises for `offset` days from today.
/// `next`/`last` name the days 2..=7 away; +-1 are tomorrow/yesterday (#204).
fn rel_name(offset: i64) -> Option<String> {
    let d = day(offset);
    match offset {
        0 => Some("today".into()),
        1 => Some("tomorrow".into()),
        -1 => Some("yesterday".into()),
        2..=7 => Some(format!("next {}", d.format("%A"))),
        -7..=-2 => Some(format!("last {}", d.format("%A"))),
        _ => None,
    }
}

fn fmt(offset: i64, f: &str) -> String {
    day(offset).format(f).to_string()
}

fn rel_label(offset: i64, f: &str) -> String {
    format!("{}: {}", rel_name(offset).unwrap(), fmt(offset, f))
}

fn is_relative(label: &str) -> bool {
    ["today: ", "tomorrow: ", "yesterday: ", "next ", "last "]
        .iter()
        .any(|p| label.starts_with(p))
        && label.contains(": ")
}

fn relative_items(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .filter(|i| is_relative(i["label"].as_str().unwrap()))
        .cloned()
        .collect()
}

fn sorted_labels(items: &[Value]) -> Vec<String> {
    let mut v = labels(items);
    v.sort();
    v
}

/// nucleo-style match (whitespace-separated atoms, each a case-insensitive
/// subsequence of the label when it is all lowercase).
fn fuzzy(query: &str, label: &str) -> bool {
    query.split_whitespace().all(|atom| {
        let sensitive = atom.chars().any(|c| c.is_uppercase());
        let norm = |s: &str| {
            if sensitive {
                s.to_string()
            } else {
                s.to_lowercase()
            }
        };
        let (atom, hay) = (norm(atom), norm(label));
        let mut h = hay.chars();
        atom.chars().all(|c| h.any(|x| x == c))
    })
}

/// Invariants for every relative item at every keystroke: its label is the
/// right relative name for the date it inserts (date parsed with `f`), it is
/// kind 23, it matches what was typed, and its textEdit replaces `range` with
/// the date (wiki) or `[name](date)` (markdown).
fn check_relative_items(step: &Step, query: &str, f: &str, wiki: bool, edit_range: &Value) {
    for item in relative_items(&step.items) {
        let label = item["label"].as_str().unwrap();
        let (name, date) = label.split_once(": ").unwrap();
        let d = NaiveDate::parse_from_str(date, f)
            .unwrap_or_else(|e| panic!("label {label:?} date not in format {f}: {e}"));
        let offset = (d - today()).num_days();
        assert_eq!(
            rel_name(offset).as_deref(),
            Some(name),
            "label {label:?} after typing {:?}",
            step.text
        );
        assert_eq!(item["kind"], json!(23), "{label}");
        assert_eq!(item["insertTextFormat"], json!(2), "{label}");
        assert!(fuzzy(query, label), "{label:?} does not match {query:?}");
        assert_eq!(item["textEdit"]["range"], *edit_range, "{label}");
        let link = if date.contains(' ') {
            format!("<{date}>")
        } else {
            date.to_string()
        };
        let new_text = if wiki {
            format!("{date}]]${{2:}}")
        } else {
            format!("[${{1:{name}}}]({link})")
        };
        assert_eq!(item["textEdit"]["newText"], json!(new_text), "{label}");
    }
}

/// Type `[[<query>` on line 2, check every keystroke, return the last step.
fn type_wiki(s: &mut Server, query: &str, f: &str) -> Step {
    let steps = type_steps(s, SCRATCH_TEXT, (2, 0), &format!("[[{query}"));
    for step in &steps[2..] {
        let typed: String = query.chars().take(step.cursor.1 as usize - 2).collect();
        check_relative_items(step, &typed, f, true, &range(2, 2, 2, step.cursor.1));
    }
    steps.into_iter().last().unwrap()
}

/// Type `[](<query>` on line 2, check every keystroke, return the last step.
fn type_md(s: &mut Server, query: &str, f: &str) -> Step {
    let steps = type_steps(s, SCRATCH_TEXT, (2, 0), &format!("[]({query}"));
    for step in &steps[3..] {
        let typed: String = query.chars().take(step.cursor.1 as usize - 3).collect();
        check_relative_items(step, &typed, f, false, &range(2, 0, 2, step.cursor.1));
    }
    steps.into_iter().last().unwrap()
}

/// The relative item labelled `label`: present exactly once, ranked first by
/// the server (best fuzzy score), and the only item inserting its date.
/// (Other relative items may also fuzzy-match, e.g. `today` matches
/// `last Monday`; those are checked by `check_relative_items`.)
fn pick(step: &Step, label: &str) -> Value {
    let same: Vec<&Value> = step
        .items
        .iter()
        .filter(|i| i["label"] == json!(label))
        .collect();
    assert_eq!(
        same.len(),
        1,
        "{label:?} after {:?}: {:?}",
        step.text,
        labels(&step.items)
    );
    assert_eq!(
        step.items[0]["label"],
        json!(label),
        "not ranked first after {:?}: {:?}",
        step.text,
        labels(&step.items)
    );
    let date = label.split_once(": ").unwrap().1;
    let inserting: Vec<String> = step
        .items
        .iter()
        .filter(|i| {
            let t = i["textEdit"]["newText"].as_str().unwrap();
            t.starts_with(&format!("{date}]]"))
                || t.ends_with(&format!("({date})"))
                || t.ends_with(&format!("(<{date}>)"))
        })
        .map(|i| i["label"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(inserting, vec![label.to_string()], "after {:?}", step.text);
    same[0].clone()
}

/// Apply `item` to the buffer of `step`, sync it and return the new text.
fn accept(s: &mut Server, step: &Step, item: &Value) -> String {
    let applied = apply_completion(&step.text, item, step.cursor);
    s.change(SCRATCH, &applied);
    applied
}

fn def(s: &mut Server, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(SCRATCH, pos);
    locations(s, &v)
}

fn file_loc(rel: &str) -> Vec<(String, Value)> {
    vec![loc(rel, range(0, 0, 0, 1))]
}

const NO_PREVIEW: &str = "No Preview\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks";

// ---------------------------------------------------------------------------
// E1: today / tomorrow / yesterday (wikilinks)
// ---------------------------------------------------------------------------

/// `[[today`, `[[tomorrow`, `[[yesterday`: exactly one relative item each,
/// labelled `<word>: YYYY-MM-DD` (date from today()), inserting the date; the
/// accepted link resolves to the daily note (written into the vault copy).
#[test]
fn e1_wikilink_today_tomorrow_yesterday() {
    let extra: Vec<(String, String)> = [-1, 0, 1]
        .iter()
        .map(|&o| {
            (
                format!("Journal/{}.md", fmt(o, ISO)),
                format!("# Log {}\n", fmt(o, ISO)),
            )
        })
        .collect();
    let mut s = start("study", "e1_wiki_rel", None, &extra);
    for (word, offset) in [("today", 0), ("tomorrow", 1), ("yesterday", -1)] {
        let date = fmt(offset, ISO);
        let last = type_wiki(&mut s, word, ISO);
        let item = pick(&last, &format!("{word}: {date}"));
        assert_eq!(item["kind"], json!(23));
        assert_eq!(item["preselect"], json!(true));
        assert_eq!(item["filterText"], json!(format!("{word}: {date}")));
        assert_eq!(
            item["textEdit"],
            json!({"range": range(2, 2, 2, 2 + word.len() as u32), "newText": format!("{date}]]${{2:}}")})
        );
        let applied = accept(&mut s, &last, &item);
        assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
        assert_eq!(def(&mut s, (2, 4)), file_loc(&format!("Journal/{date}.md")));
    }
}

// ---------------------------------------------------------------------------
// E2: next <weekday> / last <weekday>
// ---------------------------------------------------------------------------

/// `[[next <weekday>` (typed lowercase, as people type) for each of the six
/// days +2..+7: exactly one relative item `next <Weekday>: <date>`, inserting
/// that date. +7 is today's weekday ("next Sunday" on a Sunday).
#[test]
fn e2_next_weekday_each_of_six() {
    let mut s = start("study", "e2_next", None, &[]);
    for offset in 2..=7 {
        let name = rel_name(offset).unwrap();
        let date = fmt(offset, ISO);
        let last = type_wiki(&mut s, &name.to_lowercase(), ISO);
        let item = pick(&last, &format!("{name}: {date}"));
        assert_eq!(
            relative_items(&last.items).len(),
            1,
            "{:?}",
            labels(&last.items)
        );
        assert_eq!(
            item["textEdit"]["newText"],
            json!(format!("{date}]]${{2:}}"))
        );
        let applied = accept(&mut s, &last, &item);
        assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
    }
    assert_eq!(
        rel_name(7).unwrap(),
        format!("next {}", today().format("%A"))
    );
}

/// `[[last <Weekday>` (capitalised) for each of the six days -2..-7: exactly
/// one relative item, preselected (typed text equals the relative name).
#[test]
fn e2_last_weekday_each_of_six() {
    let mut s = start("study", "e2_last", None, &[]);
    for offset in -7..=-2 {
        let name = rel_name(offset).unwrap();
        let date = fmt(offset, ISO);
        let last = type_wiki(&mut s, &name, ISO);
        let item = pick(&last, &format!("{name}: {date}"));
        assert_eq!(
            relative_items(&last.items).len(),
            1,
            "{:?}",
            labels(&last.items)
        );
        assert_eq!(item["preselect"], json!(true));
        let applied = accept(&mut s, &last, &item);
        assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
    }
}

/// The whole window: `[[next ` lists exactly the six `next` days (+2..+7),
/// `[[last ` exactly the six `last` days; typing the date of +7/-7 finds the
/// relative item; the dates +8/-8 and +9/-9 get no relative item (outside the
/// window: `next <W>` is the closest W, so tomorrow's weekday is tomorrow, #204).
#[test]
fn e2_relative_window_and_edges() {
    let mut s = start("study", "e2_window", None, &[]);
    let last = type_wiki(&mut s, "next ", ISO);
    let mut want: Vec<String> = (2..=7).map(|o| rel_label(o, ISO)).collect();
    want.sort();
    assert_eq!(sorted_labels(&relative_items(&last.items)), want);

    let last = type_wiki(&mut s, "last ", ISO);
    let mut want: Vec<String> = (-7..=-2).map(|o| rel_label(o, ISO)).collect();
    want.sort();
    assert_eq!(sorted_labels(&relative_items(&last.items)), want);

    for offset in [7, -7] {
        let last = type_wiki(&mut s, &fmt(offset, ISO), ISO);
        let item = pick(&last, &rel_label(offset, ISO));
        assert_eq!(item["preselect"], json!(false));
    }
    for offset in [8, -8, 9, -9] {
        let date = fmt(offset, ISO);
        let last = type_wiki(&mut s, &date, ISO);
        assert_eq!(relative_items(&last.items), Vec::<Value>::new());
        assert!(
            last.items.iter().all(|i| !i["textEdit"]["newText"]
                .as_str()
                .unwrap()
                .starts_with(&date)),
            "{:?}",
            labels(&last.items)
        );
    }
}

/// "next monday" on a Sunday is tomorrow (#204): `next <W>` is the closest W
/// after today, so for tomorrow's weekday completion offers no `next` item a
/// week out (today+8), and none `last` for yesterday's weekday (today-8);
/// those days are `tomorrow` / `yesterday`.
#[test]
fn e2_next_weekday_of_tomorrow_is_tomorrow() {
    let mut s = start("study", "e2_next_tomorrow_wd", None, &[]);
    for (offset, word, week_off) in [(1, "next", 8), (-1, "last", -8)] {
        let wd = day(offset).format("%A").to_string();
        let query = format!("{word} {}", wd.to_lowercase());
        let last = type_wiki(&mut s, &query, ISO);
        let rel = labels(&relative_items(&last.items));
        assert!(
            !rel.contains(&format!("{word} {wd}: {}", fmt(week_off, ISO))),
            "after {query:?}: {rel:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// E3: markdown-link daily completion
// ---------------------------------------------------------------------------

/// `[](today`, `[](tomorrow`, `[](yesterday`, `[](next <W+3>`,
/// `[](last <W-3>`: the item replaces the whole partial link with
/// `[${1:<name>}](<date>)`; the accepted `[today](<date>)` resolves to the
/// existing daily note. With an auto-paired `)` after the cursor the edit
/// swallows it.
#[test]
fn e3_markdown_link_relative_days() {
    let extra = vec![(format!("{}.md", fmt(0, ISO)), "# Today\n".to_string())];
    let mut s = start("study", "e3_md", None, &extra);
    for offset in [0, 1, -1, 3, -3] {
        let name = rel_name(offset).unwrap();
        let date = fmt(offset, ISO);
        let last = type_md(&mut s, &name.to_lowercase(), ISO);
        let item = pick(&last, &format!("{name}: {date}"));
        assert_eq!(item["kind"], json!(23));
        assert_eq!(
            item["textEdit"],
            json!({"range": range(2, 0, 2, last.cursor.1), "newText": format!("[${{1:{name}}}]({date})")})
        );
        let applied = accept(&mut s, &last, &item);
        assert_eq!(
            applied,
            format!("Study plan for the week.\n\n[{name}]({date})\n")
        );
        if offset == 0 {
            assert_eq!(item["preselect"], json!(true));
            assert_eq!(def(&mut s, (2, 3)), file_loc(&format!("{date}.md")));
        }
    }

    // Auto-paired `)`: buffer `[]()`, typing inside the parentheses.
    let date = fmt(1, ISO);
    let steps = type_steps(
        &mut s,
        "Study plan for the week.\n\n[]()\n",
        (2, 3),
        "tomorrow",
    );
    let last = steps.last().unwrap();
    assert_eq!(last.text, "Study plan for the week.\n\n[](tomorrow)\n");
    let item = pick(last, &format!("tomorrow: {date}"));
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 12));
    let applied = accept(&mut s, last, &item);
    assert_eq!(
        applied,
        format!("Study plan for the week.\n\n[tomorrow]({date})\n")
    );
}

// ---------------------------------------------------------------------------
// E4: configured `dailynote` format
// ---------------------------------------------------------------------------

/// `dailynote = "%B %d, %Y"` (with spaces): wikilink and markdown-link
/// relative items use it (`today: December 20, 2026`, md target in `<>`);
/// no item carries the default ISO date; an existing note in that format
/// gets the relative label and both link forms resolve to it.
#[test]
fn e4_custom_format_with_spaces_wiki_and_md() {
    const F: &str = "%B %d, %Y";
    let extra = vec![(
        format!("{}.md", fmt(-1, F)),
        "# Yesterday\n\nWrote up limits.\n".to_string(),
    )];
    let mut s = start(
        "study",
        "e4_spaces",
        Some("dailynote = \"%B %d, %Y\"\n"),
        &extra,
    );
    for (word, offset) in [("today", 0), ("yesterday", -1), ("tomorrow", 1)] {
        let date = fmt(offset, F);
        let last = type_wiki(&mut s, word, F);
        let item = pick(&last, &format!("{word}: {date}"));
        assert_eq!(
            item["textEdit"]["newText"],
            json!(format!("{date}]]${{2:}}"))
        );
        assert!(
            last.items
                .iter()
                .all(|i| !i["label"].as_str().unwrap().contains(&fmt(offset, ISO))),
            "{:?}",
            labels(&last.items)
        );
        let applied = accept(&mut s, &last, &item);
        assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
        if offset == -1 {
            assert_eq!(def(&mut s, (2, 4)), file_loc(&format!("{date}.md")));
        }

        let last = type_md(&mut s, word, F);
        let item = pick(&last, &format!("{word}: {date}"));
        assert_eq!(
            item["textEdit"]["newText"],
            json!(format!("[${{1:{word}}}](<{date}>)"))
        );
        let applied = accept(&mut s, &last, &item);
        assert_eq!(
            applied,
            format!("Study plan for the week.\n\n[{word}](<{date}>)\n")
        );
        if offset == -1 {
            assert_eq!(def(&mut s, (2, 3)), file_loc(&format!("{date}.md")));
        }
    }
    // A weekday name in the custom format.
    let last = type_wiki(&mut s, &rel_name(4).unwrap(), F);
    pick(&last, &rel_label(4, F));
}

/// obsidian_dots vault (`dailynote = "%d.%m.%Y"`, notes in `Daily/`):
/// `[[today` -> `today: DD.MM.YYYY`; a note for today in `Daily/` resolves
/// from both the wikilink and the markdown link.
#[test]
fn e4_dotted_format_wiki_and_md() {
    const F: &str = "%d.%m.%Y";
    let extra = vec![(format!("Daily/{}.md", fmt(0, F)), "# Today\n".to_string())];
    let mut s = start("obsidian_dots", "e4_dots", None, &extra);
    let date = fmt(0, F);
    let last = type_wiki(&mut s, "today", F);
    let item = pick(&last, &format!("today: {date}"));
    let applied = accept(&mut s, &last, &item);
    assert_eq!(applied, format!("Study plan for the week.\n\n[[{date}]]\n"));
    assert_eq!(def(&mut s, (2, 4)), file_loc(&format!("Daily/{date}.md")));

    let last = type_md(&mut s, "today", F);
    let item = pick(&last, &format!("today: {date}"));
    let applied = accept(&mut s, &last, &item);
    assert_eq!(
        applied,
        format!("Study plan for the week.\n\n[today]({date})\n")
    );
    assert_eq!(def(&mut s, (2, 3)), file_loc(&format!("Daily/{date}.md")));

    // tomorrow has no note: still offered in the configured format.
    let last = type_wiki(&mut s, "tomorrow", F);
    pick(&last, &rel_label(1, F));
}

// ---------------------------------------------------------------------------
// E5: existing vs non-existing daily notes
// ---------------------------------------------------------------------------

/// An existing daily note in the window (yesterday) is offered once, with the
/// relative label, kind 23 and a preview of its text, and resolves; today
/// (no note) is still offered (preview "No Preview"), its link unresolved;
/// tomorrow, linked unresolved from another note, is offered once.
/// Typing the existing note's date gives the relative label, not the plain
/// file name; a daily note outside the window keeps its plain file item.
#[test]
fn e5_existing_and_missing_daily_notes() {
    let (y, t) = (fmt(-1, ISO), fmt(1, ISO));
    let extra = vec![
        (
            format!("{y}.md"),
            "# Yesterday log\n\nReviewed adjunctions.\n".to_string(),
        ),
        (
            "Plans.md".to_string(),
            format!("Revisit limits on [[{t}]].\n"),
        ),
    ];
    let mut s = start("study", "e5_exist", None, &extra);

    let last = type_wiki(&mut s, "yesterday", ISO);
    let item = pick(&last, &format!("yesterday: {y}"));
    assert_eq!(item["kind"], json!(23));
    assert_eq!(item["preselect"], json!(true));
    assert_eq!(
        item["documentation"],
        json!({"kind": "markdown", "value": "`File Preview:`\n\n# Yesterday log\n\nReviewed adjunctions.\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks"})
    );
    accept(&mut s, &last, &item);
    assert_eq!(def(&mut s, (2, 4)), file_loc(&format!("{y}.md")));

    let last = type_wiki(&mut s, "today", ISO);
    let item = pick(&last, &format!("today: {}", fmt(0, ISO)));
    assert_eq!(
        item["documentation"],
        json!({"kind": "markdown", "value": NO_PREVIEW})
    );
    let applied = accept(&mut s, &last, &item);
    assert_eq!(
        applied,
        format!("Study plan for the week.\n\n[[{}]]\n", fmt(0, ISO))
    );
    assert_eq!(def(&mut s, (2, 4)), vec![]);

    let last = type_wiki(&mut s, "tomorrow", ISO);
    let item = pick(&last, &format!("tomorrow: {t}"));
    assert_eq!(item["textEdit"]["newText"], json!(format!("{t}]]${{2:}}")));

    let last = type_wiki(&mut s, &y, ISO);
    assert_eq!(
        sorted_labels(&last.items),
        vec![format!("{y}#Yesterday log"), format!("yesterday: {y}")]
    );

    let last = type_wiki(&mut s, "2025-03-14", ISO);
    assert_eq!(relative_items(&last.items), Vec::<Value>::new());
    let item = find_item(&last.items, "2025-03-14");
    assert_eq!(item["kind"], json!(17));
}
