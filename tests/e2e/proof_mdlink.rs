//! Proof tests for markdown-link completion (claims B1-B7).
//!
//! Every test types into `Scratch.md` one keystroke at a time (one didChange
//! per key), requests completion after each keystroke and checks the exact
//! candidate set as it narrows, then applies the chosen item's textEdit like an
//! editor (snippet placeholders keep their default text), checks the exact
//! buffer and runs go-to-definition on the inserted link.
//!
//! Fixture: a copy of the study vault plus notes written into the temp copy
//! before the server starts (`Quokka field guide.md` with an alias, a block id
//! and two subheadings whose first heading differs from the file name; a
//! backlinking `Trip log.md`; `Field notes inbox.md` with unresolved links).

use crate::harness::*;
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
const SCRATCH_TEXT: &str = "Study plan.\n\n\n";

const GUIDE: &str = "Quokka field guide.md";
const GUIDE_TEXT: &str = "---\naliases: [marsupial handbook]\n---\n# Field guide to quokkas\n\nQuokkas live on islands off the south-west coast and are mostly nocturnal. ^nocturnal\n\n## Diet and foraging\n\nThey browse on grasses, leaves and succulent shrubs after dark.\n\n## Habitat\n\nDense scrub near swamps gives them shade during the day.\n";

const TRIP: &str = "Trip log.md";
const TRIP_TEXT: &str =
    "# Trip log\n\nSpotted two quokkas near the jetty, see [[Quokka field guide]].\n";

const INBOX: &str = "Field notes inbox.md";
const INBOX_TEXT: &str = "# Field notes inbox\n\nTo write up: [[Wombat burrows]] and [[Wombat burrows#Tunnel depth]].\nAlso check [[Quokka field guide#Water sources]].\n";
/// The inbox without the link into the guide (keeps the guide's backlinks to
/// the single `Trip log` line, so their mtime order cannot matter).
const INBOX_WOMBAT_TEXT: &str =
    "# Field notes inbox\n\nTo write up: [[Wombat burrows]] and [[Wombat burrows#Tunnel depth]].\n";

/// Labels offered for `[](Quo` / `[](Quok` / `[](Quokka` (smart case: `Q` is
/// case-sensitive, so only the guide's file, headings and block remain).
const GUIDE_LABELS: [&str; 5] = [
    "Quokka field guide",
    "Quokka field guide#Diet and foraging",
    "Quokka field guide#Field guide to quokkas",
    "Quokka field guide#Habitat",
    "Quokka field guide#^nocturnal",
];

/// The guide's file preview: lines 0..=13 (the whole note) verbatim.
const GUIDE_FILE_DOC_PREFIX: &str = "`File Preview:`\n\n---\naliases: [marsupial handbook]\n---\n# Field guide to quokkas\n\nQuokkas live on islands off the south-west coast and are mostly nocturnal. ^nocturnal\n\n## Diet and foraging\n\nThey browse on grasses, leaves and succulent shrubs after dark.\n\n## Habitat\n\nDense scrub near swamps gives them shade during the day.\n\n\n`...`\n\n---\n\n# Backlinks\n\n";

/// Study vault copy + `Scratch.md` + the guide + `extra` notes (written before
/// the server starts, so they are indexed at startup) + optional `.moxide.toml`.
fn start(name: &str, config: Option<&'static str>, extra: &[(&str, &str)]) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    vault.write(GUIDE, GUIDE_TEXT);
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

struct Step {
    text: String,
    cursor: (u32, u32),
    resp: Value,
}

impl Step {
    fn line(&self) -> String {
        self.text
            .lines()
            .nth(self.cursor.0 as usize)
            .unwrap_or("")
            .to_string()
    }
}

fn items_of(resp: &Value) -> Vec<Value> {
    match resp {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        o => o["items"].as_array().cloned().unwrap_or_default(),
    }
}

/// Type `typed` at the start of line 2 of the scratch note, one didChange per
/// keystroke, requesting completion after each.
fn type_steps(s: &mut Server, typed: &str) -> Vec<Step> {
    let mut steps = vec![];
    s.type_text(SCRATCH, (2, 0), typed, |srv, text, cursor| {
        let uri = srv.uri(SCRATCH);
        let resp = srv.call(
            "textDocument/completion",
            json!({"textDocument": {"uri": uri}, "position": position(cursor.0, cursor.1)}),
        );
        steps.push(Step {
            text: text.to_string(),
            cursor,
            resp,
        });
    });
    steps
}

fn sorted_labels(items: &[Value]) -> Vec<String> {
    let mut l = labels(items);
    l.sort();
    l
}

fn strs(v: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    out.sort();
    out
}

/// Invariants of every markdown-link item at every keystroke: a
/// `CompletionList` with `isIncomplete: true`, at most 20 items, snippet
/// format, a textEdit replacing the whole partial link from column 0 to the
/// cursor, `newText` of the form `[${1:...}](...)` and a filterText starting
/// with the typed `[display](`.
fn check_md_step(step: &Step) -> Vec<Value> {
    let line = step.line();
    let items = items_of(&step.resp);
    if !step.resp.is_null() {
        assert_eq!(step.resp["isIncomplete"], json!(true), "after {line:?}");
    }
    assert!(items.len() <= 20, "{} items after {line:?}", items.len());
    let Some(sep) = line.find("](") else {
        return items;
    };
    let display = &line[1..sep];
    for it in &items {
        assert_eq!(it["insertTextFormat"], json!(2), "{it}");
        assert_eq!(
            it["textEdit"]["range"],
            range(step.cursor.0, 0, step.cursor.0, step.cursor.1),
            "range of {} after {line:?}",
            it["label"]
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

/// Check every step's invariants, then the exact label set of each step listed
/// in `exact` (by the text of the typed line).
fn check_narrowing(steps: &[Step], exact: &[(&str, &[&str])]) {
    for step in steps {
        check_md_step(step);
    }
    for (line, want) in exact {
        let step = steps
            .iter()
            .find(|s| s.line() == *line)
            .unwrap_or_else(|| panic!("no step typed {line:?}"));
        assert_eq!(
            sorted_labels(&items_of(&step.resp)),
            strs(want),
            "labels after {line:?}"
        );
    }
}

fn def(s: &mut Server, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(SCRATCH, pos);
    locations(s, &v)
}

fn file_loc(rel: &str) -> Vec<(String, Value)> {
    vec![loc(rel, range(0, 0, 0, 1))]
}

/// Range of the whole line containing `needle` (heading ranges).
fn line_range_of(text: &str, needle: &str) -> Value {
    let (l, _) = pos_of(text, needle);
    let len = text.lines().nth(l as usize).unwrap().chars().count() as u32;
    range(l, 0, l, len)
}

fn new_text(item: &Value) -> &str {
    item["textEdit"]["newText"].as_str().unwrap()
}

/// Apply `item` to the last step's buffer, sync it to the server and return the
/// new buffer text.
fn accept(s: &mut Server, step: &Step, item: &Value) -> String {
    let applied = apply_completion(&step.text, item, step.cursor);
    s.change(SCRATCH, &applied);
    applied
}

// ---------------------------------------------------------------------------
// B1: markdown link to a file
// ---------------------------------------------------------------------------

/// `[](Quok` narrows to the guide; accepting the file item replaces the whole
/// partial link with `[<first heading>](<file name>)` (angle brackets because
/// of the spaces) and the inserted link resolves to the file.
#[test]
fn proof_md_link_to_file_interactive() {
    let mut s = start("pm_file", None, &[]);
    let steps = type_steps(&mut s, "[](Quok");
    // `[` and `[]` are not markdown links yet: no items.
    assert!(items_of(&steps[0].resp).is_empty());
    assert!(items_of(&steps[1].resp).is_empty());
    check_narrowing(
        &steps,
        &[
            // No path typed: the current note is the only candidate.
            ("[](", &["Scratch"]),
            (
                "[](Q",
                &[
                    "Quokka field guide",
                    "Quokka field guide#Diet and foraging",
                    "Quokka field guide#Field guide to quokkas",
                    "Quokka field guide#Habitat",
                    "Quokka field guide#^nocturnal",
                    "Reading list#Queue",
                ],
            ),
            (
                "[](Qu",
                &[
                    "Quokka field guide",
                    "Quokka field guide#Diet and foraging",
                    "Quokka field guide#Field guide to quokkas",
                    "Quokka field guide#Habitat",
                    "Quokka field guide#^nocturnal",
                    "Reading list#Queue",
                ],
            ),
            ("[](Quo", &GUIDE_LABELS),
            ("[](Quok", &GUIDE_LABELS),
        ],
    );
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    assert_eq!(items.len(), 5);
    let item = find_item(&items, "Quokka field guide");
    assert_eq!(item["kind"], json!(17));
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 7));
    assert_eq!(
        new_text(item),
        "[${1:Field guide to quokkas}](<Quokka field guide>)"
    );
    assert_eq!(item["filterText"], json!("[](Quokka field guide"));
    assert_eq!(item["preselect"], json!(false));

    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[Field guide to quokkas](<Quokka field guide>)\n"
    );
    assert_eq!(def(&mut s, (2, 1)), file_loc(GUIDE));
    assert_eq!(def(&mut s, (2, 30)), file_loc(GUIDE));
}

// ---------------------------------------------------------------------------
// B2: markdown link to a heading
// ---------------------------------------------------------------------------

/// `[](Quokka#Di` narrows to one heading; accepting it inserts
/// `[Diet and foraging](<Quokka field guide#Diet and foraging>)`: heading text
/// as display, `file#heading` as target, which resolves to the heading.
#[test]
fn proof_md_link_to_heading_interactive() {
    let mut s = start("pm_heading", None, &[]);
    let steps = type_steps(&mut s, "[](Quokka#Di");
    check_narrowing(
        &steps,
        &[
            ("[](Quo", &GUIDE_LABELS),
            ("[](Quokka", &GUIDE_LABELS),
            (
                "[](Quokka#",
                &[
                    "Quokka field guide#Diet and foraging",
                    "Quokka field guide#Field guide to quokkas",
                    "Quokka field guide#Habitat",
                    "Quokka field guide#^nocturnal",
                ],
            ),
            ("[](Quokka#D", &["Quokka field guide#Diet and foraging"]),
            ("[](Quokka#Di", &["Quokka field guide#Diet and foraging"]),
        ],
    );
    // At `[](Quokka#` every heading/block item already has its final form.
    let hash = steps.iter().find(|s| s.line() == "[](Quokka#").unwrap();
    let items = items_of(&hash.resp);
    for (label, nt) in [
        (
            "Quokka field guide#Diet and foraging",
            "[${1:Diet and foraging}](<Quokka field guide#Diet and foraging>)",
        ),
        (
            "Quokka field guide#Field guide to quokkas",
            "[${1:Field guide to quokkas}](<Quokka field guide#Field guide to quokkas>)",
        ),
        (
            "Quokka field guide#Habitat",
            "[${1:Habitat}](<Quokka field guide#Habitat>)",
        ),
        (
            "Quokka field guide#^nocturnal",
            "[${1:}](<Quokka field guide#^nocturnal>)",
        ),
    ] {
        let it = find_item(&items, label);
        assert_eq!(it["kind"], json!(18), "{label}");
        assert_eq!(new_text(it), nt, "{label}");
        assert_eq!(it["textEdit"]["range"], range(2, 0, 2, 10), "{label}");
    }

    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Quokka field guide#Diet and foraging");
    assert_eq!(item["kind"], json!(18));
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 12));
    assert_eq!(
        item["filterText"],
        json!("[](Quokka field guide#Diet and foraging")
    );
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[Diet and foraging](<Quokka field guide#Diet and foraging>)\n"
    );
    assert_eq!(
        def(&mut s, (2, 25)),
        vec![loc(
            GUIDE,
            line_range_of(GUIDE_TEXT, "## Diet and foraging")
        )]
    );
    // Literal cross-check: `## Diet and foraging` is line 7, 20 chars.
    assert_eq!(
        line_range_of(GUIDE_TEXT, "## Diet and foraging"),
        range(7, 0, 7, 20)
    );
}

// ---------------------------------------------------------------------------
// B3: markdown link to an alias
// ---------------------------------------------------------------------------

/// `[](marsupi` narrows to the alias from the guide's YAML `aliases`; accepting
/// it inserts `[marsupial handbook](<Quokka field guide>)` (alias as display,
/// file as target), which resolves to the file.
#[test]
fn proof_md_link_to_alias_interactive() {
    let mut s = start("pm_alias", None, &[]);
    let steps = type_steps(&mut s, "[](marsupi");
    check_narrowing(
        &steps,
        &[
            (
                "[](marsu",
                &[
                    "Elementary topos#Open questions",
                    "Small and large categories#Open questions",
                    "marsupial handbook",
                ],
            ),
            ("[](marsup", &["marsupial handbook"]),
            ("[](marsupi", &["marsupial handbook"]),
        ],
    );
    // Already offered among the 20 capped candidates at `[](mars`.
    let mars = steps.iter().find(|s| s.line() == "[](mars").unwrap();
    let mars_items = items_of(&mars.resp);
    assert_eq!(mars_items.len(), 20);
    find_item(&mars_items, "marsupial handbook");

    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "marsupial handbook");
    assert_eq!(item["kind"], json!(13));
    assert_eq!(
        item["labelDetails"]["description"],
        json!("Alias: Quokka field guide")
    );
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 10));
    assert_eq!(
        new_text(item),
        "[${1:marsupial handbook}](<Quokka field guide>)"
    );
    assert_eq!(item["filterText"], json!("[](marsupial handbook"));
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[marsupial handbook](<Quokka field guide>)\n"
    );
    assert_eq!(def(&mut s, (2, 5)), file_loc(GUIDE));
    assert_eq!(def(&mut s, (2, 30)), file_loc(GUIDE));
}

// ---------------------------------------------------------------------------
// B4: markdown link to unresolved targets
// ---------------------------------------------------------------------------

/// Unresolved targets linked elsewhere in the vault are offered (kind 14,
/// "Unresolved"): an unresolved file, a heading in an unresolved file, and a
/// missing heading in an existing file. Accepting inserts the markdown link;
/// it has no definition but joins the existing references to that target.
#[test]
fn proof_md_link_to_unresolved_interactive() {
    let mut s = start("pm_unresolved", None, &[(INBOX, INBOX_TEXT)]);

    // Unresolved file.
    let steps = type_steps(&mut s, "[](Womb");
    check_narrowing(
        &steps,
        &[
            (
                "[](Wo",
                &[
                    "Quokka field guide#Water sources",
                    "Whiskering#Definition",
                    "Wombat burrows",
                    "Wombat burrows#Tunnel depth",
                    "Yoneda lemma#Why does it matter?",
                ],
            ),
            (
                "[](Wom",
                &[
                    "Wombat burrows",
                    "Wombat burrows#Tunnel depth",
                    "Yoneda lemma#Why does it matter?",
                ],
            ),
            (
                "[](Womb",
                &["Wombat burrows", "Wombat burrows#Tunnel depth"],
            ),
        ],
    );
    let w = steps.iter().find(|s| s.line() == "[](W").unwrap();
    let w_items = items_of(&w.resp);
    assert_eq!(w_items.len(), 20);
    find_item(&w_items, "Wombat burrows");
    find_item(&w_items, "Wombat burrows#Tunnel depth");

    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let file = find_item(&items, "Wombat burrows");
    let heading = find_item(&items, "Wombat burrows#Tunnel depth");
    for it in [file, heading] {
        assert_eq!(it["kind"], json!(14), "{it}");
        assert_eq!(it["labelDetails"]["description"], json!("Unresolved"));
        assert_eq!(it["textEdit"]["range"], range(2, 0, 2, 7));
    }
    assert_eq!(new_text(file), "[${1:}](<Wombat burrows>)");
    assert_eq!(
        new_text(heading),
        "[${1:Tunnel depth}](<Wombat burrows#Tunnel depth>)"
    );
    let applied = accept(&mut s, last, file);
    assert_eq!(applied, "Study plan.\n\n[](<Wombat burrows>)\n");
    assert_eq!(s.definition(SCRATCH, (2, 6)), json!([]));
    // The inserted link is a reference to the same unresolved file as the
    // inbox's `[[Wombat burrows]]` (and the heading link into it).
    let refs = s.references(SCRATCH, (2, 6));
    assert_eq!(
        locations(&s, &refs),
        vec![
            loc(INBOX, range_of(INBOX_TEXT, "[[Wombat burrows]]")),
            loc(
                INBOX,
                range_of(INBOX_TEXT, "[[Wombat burrows#Tunnel depth]]")
            ),
            loc(SCRATCH, range(2, 0, 2, 20)),
        ]
    );

    // Heading in an unresolved file.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](Wombat#Tun");
    check_narrowing(
        &steps,
        &[
            ("[](Wombat#", &["Wombat burrows#Tunnel depth"]),
            ("[](Wombat#Tun", &["Wombat burrows#Tunnel depth"]),
        ],
    );
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Wombat burrows#Tunnel depth");
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 13));
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[Tunnel depth](<Wombat burrows#Tunnel depth>)\n"
    );
    assert_eq!(s.definition(SCRATCH, (2, 20)), json!([]));

    // Missing heading in an existing file.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](Quokka#Wat");
    check_narrowing(
        &steps,
        &[("[](Quokka#Wat", &["Quokka field guide#Water sources"])],
    );
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Quokka field guide#Water sources");
    assert_eq!(item["kind"], json!(14));
    assert_eq!(item["labelDetails"]["description"], json!("Unresolved"));
    assert_eq!(
        new_text(item),
        "[${1:Water sources}](<Quokka field guide#Water sources>)"
    );
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[Water sources](<Quokka field guide#Water sources>)\n"
    );
    assert_eq!(s.definition(SCRATCH, (2, 20)), json!([]));
}

// ---------------------------------------------------------------------------
// B5: completion preview (documentation)
// ---------------------------------------------------------------------------

fn doc(item: &Value) -> &str {
    assert_eq!(item["documentation"]["kind"], json!("markdown"), "{item}");
    item["documentation"]["value"].as_str().unwrap()
}

/// Each markdown-link item carries a markdown `documentation` preview of its
/// target: file (first 14 lines + backlinks), heading (heading line + next 10
/// lines), block (its line), alias (the aliased file's preview), unresolved
/// target ("No Preview" + the links to it).
#[test]
fn proof_md_link_completion_documentation() {
    let mut s = start(
        "pm_doc",
        None,
        &[(TRIP, TRIP_TEXT), (INBOX, INBOX_WOMBAT_TEXT)],
    );
    // Backlinks in the rewrite/v2 grouped format (see `backlink_groups`).
    let file_doc = format!(
        "{GUIDE_FILE_DOC_PREFIX}{}",
        backlink_groups(&[(
            "Trip log",
            vec!["Spotted two quokkas near the jetty, see [[Quokka field guide]]."]
        )])
    );

    let steps = type_steps(&mut s, "[](Quok");
    check_narrowing(&steps, &[]);
    let items = items_of(&steps.last().unwrap().resp);
    assert_eq!(doc(find_item(&items, "Quokka field guide")), file_doc);
    assert_eq!(
        doc(find_item(&items, "Quokka field guide#Diet and foraging")),
        "`Heading Preview:`\n\n## Diet and foraging\n\nThey browse on grasses, leaves and succulent shrubs after dark.\n\n## Habitat\n\nDense scrub near swamps gives them shade during the day.\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks"
    );
    assert_eq!(
        doc(find_item(&items, "Quokka field guide#Habitat")),
        "`Heading Preview:`\n\n## Habitat\n\nDense scrub near swamps gives them shade during the day.\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks"
    );
    assert_eq!(
        doc(find_item(&items, "Quokka field guide#^nocturnal")),
        "`Block Preview:`\n\nQuokkas live on islands off the south-west coast and are mostly nocturnal. ^nocturnal\n\n\n`...`\n\n---\n\n# Backlinks\n\nNo Backlinks"
    );

    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](marsupi");
    let items = items_of(&steps.last().unwrap().resp);
    assert_eq!(doc(find_item(&items, "marsupial handbook")), file_doc);

    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](Womb");
    let items = items_of(&steps.last().unwrap().resp);
    // Both links on the inbox line point into the unresolved file, so the
    // line is listed once per link.
    let inbox_line = "To write up: [[Wombat burrows]] and [[Wombat burrows#Tunnel depth]].";
    assert_eq!(
        doc(find_item(&items, "Wombat burrows")),
        format!(
            "No Preview{BACKLINKS_SEP}{}",
            backlink_groups(&[("Field notes inbox", vec![inbox_line, inbox_line])])
        )
    );
    assert_eq!(
        doc(find_item(&items, "Wombat burrows#Tunnel depth")),
        format!(
            "No Preview{BACKLINKS_SEP}{}",
            backlink_groups(&[("Field notes inbox", vec![inbox_line])])
        )
    );
}

// ---------------------------------------------------------------------------
// B6: title_headings
// ---------------------------------------------------------------------------

const NO_HEADING: &str = "Packing list.md";
const NO_HEADING_TEXT: &str = "- water bottle\n- sun hat\n- binoculars\n";

/// Type `[](Quok`, accept the file item, check the buffer and definition.
/// Also checks the heading item (always the
/// heading text) and a typed display text (always kept).
fn title_headings_case(name: &str, config: Option<&'static str>, file_display: &str) {
    let mut s = start(name, config, &[(NO_HEADING, NO_HEADING_TEXT)]);
    let steps = type_steps(&mut s, "[](Quok");
    check_narrowing(&steps, &[("[](Quok", &GUIDE_LABELS)]);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Quokka field guide");
    assert_eq!(
        new_text(item),
        format!("[${{1:{file_display}}}](<Quokka field guide>)"),
        "{config:?}"
    );
    assert_eq!(
        new_text(find_item(&items, "Quokka field guide#Habitat")),
        "[${1:Habitat}](<Quokka field guide#Habitat>)",
        "{config:?}"
    );
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        format!("Study plan.\n\n[{file_display}](<Quokka field guide>)\n"),
        "{config:?}"
    );
    let inside = file_display.chars().count() as u32 + 5;
    assert_eq!(def(&mut s, (2, inside)), file_loc(GUIDE), "{config:?}");

    // A file without headings: empty display either way.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](Packing l");
    check_narrowing(&steps, &[]);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Packing list");
    assert_eq!(new_text(item), "[${1:}](<Packing list>)", "{config:?}");
    let applied = accept(&mut s, last, item);
    assert_eq!(applied, "Study plan.\n\n[](<Packing list>)\n");
    assert_eq!(def(&mut s, (2, 6)), file_loc(NO_HEADING));

    // Typed display text wins over the title heading.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[Quokka notes](Quok");
    check_narrowing(&steps, &[("[Quokka notes](Quok", &GUIDE_LABELS)]);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Quokka field guide");
    assert_eq!(
        item["filterText"],
        json!("[Quokka notes](Quokka field guide")
    );
    assert_eq!(item["textEdit"]["range"], range(2, 0, 2, 19));
    assert_eq!(
        new_text(item),
        "[${1:Quokka notes}](<Quokka field guide>)",
        "{config:?}"
    );
    let applied = accept(&mut s, last, item);
    assert_eq!(
        applied,
        "Study plan.\n\n[Quokka notes](<Quokka field guide>)\n"
    );
    assert_eq!(def(&mut s, (2, 20)), file_loc(GUIDE));
}

/// Default (unset) and `title_headings = true`: the file's first heading
/// (`Field guide to quokkas`, not the file name) becomes the display text.
#[test]
fn proof_title_headings_true_and_default_use_first_heading() {
    title_headings_case("pm_title_default", None, "Field guide to quokkas");
    title_headings_case(
        "pm_title_true",
        Some("title_headings = true\n"),
        "Field guide to quokkas",
    );
}

/// `title_headings = false`: file links get an empty display placeholder.
#[test]
fn proof_title_headings_false_leaves_display_empty() {
    title_headings_case("pm_title_false", Some("title_headings = false\n"), "");
}

// ---------------------------------------------------------------------------
// B7: include_md_extension_md_link
// ---------------------------------------------------------------------------

/// Type `[](Quok`, check the file/heading/block newTexts carry `ext` after the
/// file name, and that each inserted link resolves to its target.
fn md_extension_case(name: &str, config: Option<&'static str>, ext: &str) {
    let mut s = start(name, config, &[]);
    let steps = type_steps(&mut s, "[](Quok");
    check_narrowing(&steps, &[("[](Quok", &GUIDE_LABELS)]);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let cases = [
        (
            "Quokka field guide",
            format!("[${{1:Field guide to quokkas}}](<Quokka field guide{ext}>)"),
            format!("[Field guide to quokkas](<Quokka field guide{ext}>)"),
            file_loc(GUIDE),
        ),
        (
            "Quokka field guide#Diet and foraging",
            format!("[${{1:Diet and foraging}}](<Quokka field guide{ext}#Diet and foraging>)"),
            format!("[Diet and foraging](<Quokka field guide{ext}#Diet and foraging>)"),
            vec![loc(
                GUIDE,
                line_range_of(GUIDE_TEXT, "## Diet and foraging"),
            )],
        ),
        (
            "Quokka field guide#^nocturnal",
            format!("[${{1:}}](<Quokka field guide{ext}#^nocturnal>)"),
            format!("[](<Quokka field guide{ext}#^nocturnal>)"),
            vec![loc(GUIDE, range_of(GUIDE_TEXT, "^nocturnal"))],
        ),
    ];
    for (label, nt, link, target) in cases {
        let item = find_item(&items, label);
        assert_eq!(new_text(item), nt, "{config:?}");
        let applied = accept(&mut s, last, item);
        assert_eq!(applied, format!("Study plan.\n\n{link}\n"), "{config:?}");
        let at = link.find("](").unwrap() as u32 + 4;
        assert_eq!(def(&mut s, (2, at)), target, "{label} {config:?}");
        s.change(SCRATCH, &last.text);
    }

    // A file name without spaces: no angle brackets.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, "[](Functo");
    check_narrowing(&steps, &[]);
    let last = steps.last().unwrap();
    let items = items_of(&last.resp);
    let item = find_item(&items, "Functor");
    assert_eq!(new_text(item), format!("[${{1:Functor}}](Functor{ext})"));
    let applied = accept(&mut s, last, item);
    assert_eq!(applied, format!("Study plan.\n\n[Functor](Functor{ext})\n"));
    assert_eq!(def(&mut s, (2, 12)), file_loc("Functor.md"));
}

/// `include_md_extension_md_link = true`: `.md` after the file name, before
/// `#heading` / `#^block`; the inserted links resolve.
#[test]
fn proof_include_md_extension_md_link_true() {
    md_extension_case(
        "pm_ext_true",
        Some("include_md_extension_md_link = true\n"),
        ".md",
    );
}

/// Default (unset) and `include_md_extension_md_link = false`: no extension.
#[test]
fn proof_include_md_extension_md_link_false_and_default() {
    md_extension_case("pm_ext_default", None, "");
    md_extension_case(
        "pm_ext_false",
        Some("include_md_extension_md_link = false\n"),
        "",
    );
}
