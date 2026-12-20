//! Proof tests for wikilink completion (claims A1-A9 in CLAIMS.md).
//!
//! Each test copies the study vault, adds a small, fully known set of notes
//! (`Quokka field guide`, `Ranger log`) to the copy before the server starts,
//! opens `Scratch.md` and types into it one character per didChange, asking
//! for completions after every keystroke. Every step is checked (textEdit
//! range, snippet format, fuzzy match of the typed text, narrowing) and the
//! steps where the candidate set is small are compared exactly. The chosen
//! item is then applied like an editor does and the resulting buffer checked
//! verbatim, usually followed by go-to-definition on the inserted link.

use crate::harness::*;
use serde_json::{json, Value};

/// Target note: YAML alias, H1, an indexed block and two sections.
const GUIDE: &str = "---\naliases: [scrub wallaby]\n---\n# Quokka field guide\n\nQuokkas live on Rottnest Island. ^qhome\n\n## Habitat\n\nDry scrub and swamp edges.\n\n## Diet\n\nGrasses and leaves.\n";
/// Linking note: a file link, a heading link, an unresolved file link and an
/// unresolved heading link (into an existing file), one per line.
const LOG: &str = "# Ranger log\n\nSaw three animals, see [[Quokka field guide]].\n\nThey ate, as in [[Quokka field guide#Diet]].\n\nTodo: start a [[Quokka census]].\n\nOpen question: [[Quokka field guide#Predators]].\n";
const SCRATCH: &str = "Scratch.md";
const SCRATCH_TEXT: &str = "Field notes.\n\n\n";

/// Every candidate for `[[Quok`: file, H1, two headings, block, two unresolved.
const QUOKKA_ALL: [(&str, u64); 7] = [
    ("Quokka field guide", 17),
    ("Quokka field guide#Quokka field guide", 18),
    ("Quokka field guide#Habitat", 18),
    ("Quokka field guide#Diet", 18),
    ("Quokka field guide#^qhome", 18),
    ("Quokka census", 14),
    ("Quokka field guide#Predators", 14),
];

fn quokka_labels(skip_census: bool) -> Vec<&'static str> {
    QUOKKA_ALL
        .iter()
        .map(|(l, _)| *l)
        .filter(|l| !(skip_census && *l == "Quokka census"))
        .collect()
}

fn start_with(name: &str, extra: &[(&str, &str)]) -> Server {
    let vault = TempVault::new(name);
    vault.write("Quokka field guide.md", GUIDE);
    vault.write("Ranger log.md", LOG);
    for (rel, text) in extra {
        vault.write(rel, text);
    }
    vault.write(SCRATCH, SCRATCH_TEXT);
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    s
}

fn start(name: &str) -> Server {
    start_with(name, &[])
}

struct Step {
    /// Text typed after `[[` so far (empty for the first two keystrokes).
    typed: String,
    text: String,
    cursor: (u32, u32),
    items: Vec<Value>,
}

/// Type `s` at `at` (which must be the column where `[[` starts), requesting
/// completion after every keystroke. Checks the response shape each time.
fn type_steps(srv: &mut Server, at: (u32, u32), s: &str) -> Vec<Step> {
    let mut steps = vec![];
    srv.type_text(SCRATCH, at, s, |srv, text, cursor| {
        let uri = srv.uri(SCRATCH);
        let resp = srv.call(
            "textDocument/completion",
            json!({"textDocument": {"uri": uri}, "position": position(cursor.0, cursor.1)}),
        );
        let items = match &resp {
            Value::Null => vec![],
            o => {
                assert_eq!(o["isIncomplete"], json!(true), "{o}");
                o["items"].as_array().cloned().unwrap()
            }
        };
        assert!(items.len() <= 20, "{} items", items.len());
        let line: Vec<char> = text
            .lines()
            .nth(cursor.0 as usize)
            .unwrap()
            .chars()
            .collect();
        let start = (at.1 + 2) as usize;
        let typed: String = if cursor.1 as usize >= start {
            line[start..cursor.1 as usize].iter().collect()
        } else {
            String::new()
        };
        steps.push(Step {
            typed,
            text: text.to_string(),
            cursor,
            items,
        });
    });
    steps
}

/// nucleo semantics: whitespace splits the pattern into atoms; each atom
/// must be a subsequence of the label; smart case per atom.
fn fuzzy(pattern: &str, hay: &str) -> bool {
    pattern.split_whitespace().all(|atom| {
        let cs = atom.chars().any(|c| c.is_uppercase());
        let norm = |c: char| {
            if cs {
                c
            } else {
                c.to_lowercase().next().unwrap()
            }
        };
        let mut h = hay.chars().map(norm);
        atom.chars().map(norm).all(|p| h.any(|c| c == p))
    })
}

/// Per-keystroke checks for wikilink items (after at least `[[`): one shared
/// textEdit range from just after `[[` to the cursor, snippet format,
/// `<refname>]]${2:}` newText, labels fuzzy-matching the typed text, and
/// narrowing relative to the previous step.
fn check_wiki_steps(steps: &[Step], bracket_col: u32) {
    let mut prev: Option<&Step> = None;
    for step in steps {
        let line = step.cursor.0;
        if step.cursor.1 < bracket_col + 2 {
            // `[`: not a wikilink yet (footnote completer; no footnotes here).
            assert!(step.items.is_empty(), "{:?}", labels(&step.items));
            continue;
        }
        for it in &step.items {
            let label = it["label"].as_str().unwrap();
            assert_eq!(it["insertTextFormat"], json!(2), "{it}");
            assert_eq!(
                it["textEdit"]["range"],
                range(line, bracket_col + 2, line, step.cursor.1),
                "range of {label:?} after {:?}",
                step.typed
            );
            let nt = it["textEdit"]["newText"].as_str().unwrap();
            assert!(nt.ends_with("]]${2:}"), "{nt}");
            assert_eq!(it["filterText"], json!(label));
            if !step.typed.is_empty() {
                assert!(
                    fuzzy(&step.typed, label),
                    "{label:?} does not fuzzy-match {:?}",
                    step.typed
                );
            }
        }
        if let Some(p) = prev.filter(|p| !p.typed.is_empty()) {
            // Typing more can only shrink the match set; below the 20-item
            // cap the new list is a subset of the previous one.
            assert!(
                step.items.len() <= p.items.len(),
                "{:?} -> {:?}: {} -> {} items",
                p.typed,
                step.typed,
                p.items.len(),
                step.items.len()
            );
            if p.items.len() < 20 {
                let before = labels(&p.items);
                for l in labels(&step.items) {
                    assert!(before.contains(&l), "{l:?} appeared after {:?}", step.typed);
                }
            }
        }
        prev = Some(step);
    }
}

fn sorted_labels(items: &[Value]) -> Vec<String> {
    let mut v = labels(items);
    v.sort();
    v
}

fn strs(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

fn step<'a>(steps: &'a [Step], typed: &str) -> &'a Step {
    steps
        .iter()
        .find(|s| s.typed == typed && s.cursor.1 >= 2)
        .unwrap_or_else(|| panic!("no step {typed:?}"))
}

fn def(s: &mut Server, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(SCRATCH, pos);
    locations(s, &v)
}

fn guide_file_loc() -> Vec<(String, Value)> {
    vec![loc("Quokka field guide.md", range(0, 0, 0, 1))]
}

/// Range of the heading line containing `needle` in GUIDE.
fn guide_line_range(needle: &str) -> Value {
    let (l, _) = pos_of(GUIDE, needle);
    let len = GUIDE.lines().nth(l as usize).unwrap().chars().count() as u32;
    range(l, 0, l, len)
}

// ---------------------------------------------------------------------------
// A1 file
// ---------------------------------------------------------------------------

/// A1: `[[Quok` narrows keystroke by keystroke to the quokka candidates;
/// accepting the file item gives exactly `[[Quokka field guide]]`, which
/// resolves to the file.
#[test]
fn a1_file_completion_accept_exact_buffer() {
    let mut s = start("a1_file");
    let steps = type_steps(&mut s, (2, 0), "[[Quok");
    assert_eq!(steps.len(), 6);
    check_wiki_steps(&steps, 0);

    // `[[` with nothing typed: only the open file (Scratch).
    assert_eq!(labels(&steps[1].items), vec!["Scratch"]);
    assert_eq!(steps[1].items[0]["textEdit"]["range"], range(2, 2, 2, 2));
    // `[[Q` and `[[Qu` (smart case: capital Q is case-sensitive): the seven
    // quokka candidates plus the study vault's `Reading list#Queue` heading.
    let mut q8 = quokka_labels(false);
    q8.push("Reading list#Queue");
    assert_eq!(sorted_labels(&steps[2].items), strs(&q8));
    assert_eq!(sorted_labels(&steps[3].items), strs(&q8));
    // `[[Quo`, `[[Quok`: exactly the seven quokka candidates.
    assert_eq!(sorted_labels(&steps[4].items), strs(&quokka_labels(false)));
    let last = &steps[5];
    assert_eq!(last.typed, "Quok");
    assert_eq!(sorted_labels(&last.items), strs(&quokka_labels(false)));

    let item = find_item(&last.items, "Quokka field guide");
    assert_eq!(item["kind"], json!(17));
    assert_eq!(item["preselect"], json!(false));
    assert!(item.get("labelDetails").is_none(), "{item}");
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 6));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Quokka field guide]]${2:}")
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Field notes.\n\n[[Quokka field guide]]\n");
    s.change(SCRATCH, &applied);
    assert_eq!(def(&mut s, (2, 5)), guide_file_loc());
}

// ---------------------------------------------------------------------------
// A2 heading
// ---------------------------------------------------------------------------

/// A2: typing the whole `[[Quokka field guide#D`: the exact file name is
/// preselected, `#` leaves headings/blocks only, `#D` leaves only the Diet
/// heading; accepting gives `[[Quokka field guide#Diet]]`, which resolves to
/// the `## Diet` line.
#[test]
fn a2_heading_completion_accept_exact_buffer() {
    let mut s = start("a2_heading");
    let steps = type_steps(&mut s, (2, 0), "[[Quokka field guide#D");
    assert_eq!(steps.len(), 22);
    check_wiki_steps(&steps, 0);

    assert_eq!(
        sorted_labels(&step(&steps, "Quokka").items),
        strs(&quokka_labels(false))
    );
    // ` f` drops `Quokka census` (no "f" in it).
    for typed in ["Quokka f", "Quokka field", "Quokka field guide"] {
        assert_eq!(
            sorted_labels(&step(&steps, typed).items),
            strs(&quokka_labels(true)),
            "after {typed:?}"
        );
    }
    // Exact refname: only the file item is preselected.
    let exact = step(&steps, "Quokka field guide");
    for it in &exact.items {
        assert_eq!(
            it["preselect"],
            json!(it["label"] == json!("Quokka field guide")),
            "{it}"
        );
    }
    assert_eq!(
        sorted_labels(&step(&steps, "Quokka field guide#").items),
        strs(&[
            "Quokka field guide#Quokka field guide",
            "Quokka field guide#Habitat",
            "Quokka field guide#Diet",
            "Quokka field guide#^qhome",
            "Quokka field guide#Predators",
        ])
    );
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec!["Quokka field guide#Diet"]);
    let item = &last.items[0];
    assert_eq!(item["kind"], json!(18));
    assert_eq!(item["preselect"], json!(false));
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 22));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Quokka field guide#Diet]]${2:}")
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Field notes.\n\n[[Quokka field guide#Diet]]\n");
    s.change(SCRATCH, &applied);
    assert_eq!(guide_line_range("## Diet"), range(11, 0, 11, 7));
    assert_eq!(
        def(&mut s, (2, 22)),
        vec![loc("Quokka field guide.md", range(11, 0, 11, 7))]
    );
}

// ---------------------------------------------------------------------------
// A3 alias
// ---------------------------------------------------------------------------

/// A3: the YAML alias `scrub wallaby` is offered (kind 13, "Alias: <file>")
/// and inserts `Quokka field guide|scrub wallaby`, which resolves to the file.
#[test]
fn a3_alias_completion_inserts_file_pipe_alias() {
    let mut s = start("a3_alias");
    let steps = type_steps(&mut s, (2, 0), "[[scrub w");
    check_wiki_steps(&steps, 0);
    // From `sc` on the alias is a candidate (`[[s` is a full page of 20 without it).
    for st in &steps[3..] {
        assert!(
            labels(&st.items).contains(&"scrub wallaby".to_string()),
            "alias missing after {:?}",
            st.typed
        );
    }
    assert_eq!(
        sorted_labels(&step(&steps, "scrub").items),
        strs(&[
            "scrub wallaby",
            "Subobject classifier#Subobject classifier",
            "Reflective subcategory#Reflective subcategory",
        ])
    );
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec!["scrub wallaby"]);
    let item = &last.items[0];
    assert_eq!(item["kind"], json!(13));
    assert_eq!(
        item["labelDetails"],
        json!({"description": "Alias: Quokka field guide"})
    );
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 9));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Quokka field guide|${1:scrub wallaby}]]${2:}")
    );

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Field notes.\n\n[[Quokka field guide|scrub wallaby]]\n"
    );
    s.change(SCRATCH, &applied);
    // Both on the file part and on the alias part.
    assert_eq!(def(&mut s, (2, 5)), guide_file_loc());
    assert_eq!(def(&mut s, (2, 28)), guide_file_loc());
}

// ---------------------------------------------------------------------------
// A4 unresolved file
// ---------------------------------------------------------------------------

/// A4: `[[Quokka census]]` is linked in Ranger log but has no file; it is
/// offered as kind 14 "Unresolved", accepting it gives `[[Quokka census]]`,
/// no file is created, the link stays unresolved (no definition, diagnostic
/// now counts two uses).
#[test]
fn a4_unresolved_file_completion() {
    let mut s = start("a4_unresolved_file");
    assert!(!s.vault.path("Quokka census.md").exists());
    let steps = type_steps(&mut s, (2, 0), "[[Quokka c");
    check_wiki_steps(&steps, 0);
    assert_eq!(
        sorted_labels(&step(&steps, "Quokka").items),
        strs(&quokka_labels(false))
    );
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec!["Quokka census"]);
    let item = &last.items[0];
    assert_eq!(item["kind"], json!(14));
    assert_eq!(item["labelDetails"], json!({"description": "Unresolved"}));
    assert_eq!(item["preselect"], json!(false));
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 10));
    assert_eq!(item["textEdit"]["newText"], json!("Quokka census]]${2:}"));

    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Field notes.\n\n[[Quokka census]]\n");
    s.change(SCRATCH, &applied);
    assert!(!s.vault.path("Quokka census.md").exists());
    assert_eq!(def(&mut s, (2, 5)), vec![]);
    let diags = s.wait_diagnostics(SCRATCH, "unresolved census link", |d| !d.is_empty());
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0]["range"], range(2, 0, 2, 17));
    assert_eq!(
        diags[0]["message"],
        json!("Unresolved Reference used 2 times")
    );
}

// ---------------------------------------------------------------------------
// A5 unresolved heading
// ---------------------------------------------------------------------------

/// A5: headings linked elsewhere but missing from existing files
/// (`[[Quokka field guide#Predators]]` in Ranger log, `[[Functor#Missing
/// section]]` in Seminar) are offered as kind 14 "Unresolved" and inserted
/// verbatim; the inserted links stay unresolved.
#[test]
fn a5_unresolved_heading_completion() {
    let mut s = start_with(
        "a5_unresolved_heading",
        &[(
            "Seminar.md",
            "# Seminar\n\nAsk about [[Functor#Missing section]].\n",
        )],
    );
    let steps = type_steps(&mut s, (2, 0), "[[Quokka field guide#P");
    check_wiki_steps(&steps, 0);
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec!["Quokka field guide#Predators"]);
    let item = &last.items[0];
    assert_eq!(item["kind"], json!(14));
    assert_eq!(item["labelDetails"], json!({"description": "Unresolved"}));
    assert_eq!(item["textEdit"]["range"], range(2, 2, 2, 22));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Quokka field guide#Predators]]${2:}")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Field notes.\n\n[[Quokka field guide#Predators]]\n"
    );

    // Second link on the next line: unresolved heading in a study-vault note.
    let with_line = format!("{applied}\n");
    s.change(SCRATCH, &with_line);
    let steps = type_steps(&mut s, (3, 0), "[[Functor#Mis");
    check_wiki_steps(&steps, 0);
    let last = steps.last().unwrap();
    assert_eq!(labels(&last.items), vec!["Functor#Missing section"]);
    let item = &last.items[0];
    assert_eq!(item["kind"], json!(14));
    assert_eq!(item["labelDetails"], json!({"description": "Unresolved"}));
    assert_eq!(item["textEdit"]["range"], range(3, 2, 3, 13));
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Functor#Missing section]]${2:}")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(
        applied,
        "Field notes.\n\n[[Quokka field guide#Predators]]\n[[Functor#Missing section]]\n"
    );
    s.change(SCRATCH, &applied);
    assert_eq!(def(&mut s, (2, 5)), vec![]);
    assert_eq!(def(&mut s, (3, 5)), vec![]);
}

// ---------------------------------------------------------------------------
// A6 fuzzy matching
// ---------------------------------------------------------------------------

/// A6: non-prefix fuzzy typing `[[qfgd` (initials of Quokka field guide +
/// Diet, lower case) narrows 20 -> 19 -> 13 -> 9 candidates and ranks the
/// Diet heading first; accepting it inserts the full refname. Capitals are
/// case-sensitive (smart case): `[[QFG` matches nothing.
#[test]
fn a6_fuzzy_non_prefix_narrowing() {
    let mut s = start("a6_fuzzy");
    let steps = type_steps(&mut s, (2, 0), "[[qfgd");
    check_wiki_steps(&steps, 0);
    let counts: Vec<usize> = steps[2..].iter().map(|s| s.items.len()).collect();
    assert_eq!(counts, vec![20, 19, 13, 9]);

    let eq_items = [
        "Equivalence of categories",
        "Equivalence of categories#Equivalence of categories",
        "Equivalence of categories#Definition",
        "Equivalence of categories#Examples",
        "Equivalence of categories#Related",
        "Equivalence of categories#Open questions",
        "Equivalence of categories#^d37a34",
    ];
    let mut qf: Vec<&str> = quokka_labels(true);
    qf.extend(eq_items);
    qf.extend([
        "Exact sequence#Definition",
        "Coequalizer#Definition",
        "Equalizer#Definition",
        "Equalizer#^b9fb96",
        "Exact sequence#^09802f",
        "Coequalizer#^97198f",
    ]);
    assert_eq!(sorted_labels(&step(&steps, "qf").items), strs(&qf));
    let mut qfg: Vec<&str> = quokka_labels(true);
    qfg.extend(eq_items);
    assert_eq!(sorted_labels(&step(&steps, "qfg").items), strs(&qfg));
    let mut qfgd: Vec<&str> = quokka_labels(true);
    qfgd.extend([
        "Equivalence of categories#Definition",
        "Equivalence of categories#^d37a34",
        "Equivalence of categories#Related",
    ]);
    let last = steps.last().unwrap();
    assert_eq!(sorted_labels(&last.items), strs(&qfgd));

    // Best match first in server order, not tied with the runner-up (the
    // sortText encoding itself is covered by the sort-text bug test).
    let item = &last.items[0];
    assert_eq!(item["label"], json!("Quokka field guide#Diet"));
    assert_ne!(
        item["sortText"], last.items[1]["sortText"],
        "{:?}",
        last.items
    );
    assert_eq!(
        item["textEdit"]["newText"],
        json!("Quokka field guide#Diet]]${2:}")
    );
    let applied = apply_completion(&last.text, item, last.cursor);
    assert_eq!(applied, "Field notes.\n\n[[Quokka field guide#Diet]]\n");

    // Smart case: upper-case F and G must match upper-case letters.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, (2, 0), "[[QFG");
    check_wiki_steps(&steps, 0);
    assert_eq!(sorted_labels(&steps[2].items), {
        let mut v = quokka_labels(false);
        v.push("Reading list#Queue");
        strs(&v)
    });
    assert!(steps.last().unwrap().items.is_empty());
}

// ---------------------------------------------------------------------------
// A7 files and headings together
// ---------------------------------------------------------------------------

/// A7: one completion list mixes the file (kind 17), its headings and block
/// (kind 18) and unresolved targets (kind 14).
#[test]
fn a7_files_and_headings_in_one_list() {
    let mut s = start("a7_mixed");
    let steps = type_steps(&mut s, (2, 0), "[[Quok");
    check_wiki_steps(&steps, 0);
    let last = steps.last().unwrap();
    let mut got: Vec<(String, u64)> = last
        .items
        .iter()
        .map(|i| {
            (
                i["label"].as_str().unwrap().to_string(),
                i["kind"].as_u64().unwrap(),
            )
        })
        .collect();
    got.sort();
    let mut want: Vec<(String, u64)> = QUOKKA_ALL
        .iter()
        .map(|(l, k)| (l.to_string(), *k))
        .collect();
    want.sort();
    assert_eq!(got, want);

    // Accept a heading from the mixed list, then a file from a fresh mixed
    // list on the next line.
    let heading = find_item(&last.items, "Quokka field guide#Habitat");
    let applied = apply_completion(&last.text, heading, last.cursor);
    assert_eq!(applied, "Field notes.\n\n[[Quokka field guide#Habitat]]\n");
    s.change(SCRATCH, &format!("{applied}\n"));
    let steps = type_steps(&mut s, (3, 0), "[[Quok");
    check_wiki_steps(&steps, 0);
    let last = steps.last().unwrap();
    let file = find_item(&last.items, "Quokka field guide");
    let applied = apply_completion(&last.text, file, last.cursor);
    assert_eq!(
        applied,
        "Field notes.\n\n[[Quokka field guide#Habitat]]\n[[Quokka field guide]]\n"
    );
}

// ---------------------------------------------------------------------------
// A8 documentation preview
// ---------------------------------------------------------------------------

const BACKLINKS_HEAD: &str = "\n\n`...`\n\n---\n\n# Backlinks\n\n";

/// A8: every link item carries a markdown `documentation` preview: the
/// target's text (file: first 14 lines; heading: heading line + 10 lines;
/// block: its line) followed by its backlinks; unresolved targets show
/// "No Preview" plus their backlinks. The alias item previews the file.
#[test]
fn a8_documentation_previews_target_and_backlinks() {
    let mut s = start("a8_docs");
    let steps = type_steps(&mut s, (2, 0), "[[Quokka");
    check_wiki_steps(&steps, 0);
    for st in steps.iter().filter(|s| !s.typed.is_empty()) {
        for it in &st.items {
            assert_eq!(it["documentation"]["kind"], json!("markdown"), "{it}");
            assert!(
                it["documentation"]["value"]
                    .as_str()
                    .unwrap()
                    .contains(BACKLINKS_HEAD),
                "{it}"
            );
        }
    }
    let last = steps.last().unwrap();
    let doc = |label: &str| {
        find_item(&last.items, label)["documentation"]["value"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // Backlinks (rewrite/v2 format): grouped by note, notes oldest first,
    // lines in file order (main: flat "- `<note>`: `<line>\n`" rows, newest
    // first, last line first within a note). All are from Ranger log here.
    let bl = |lines: &[&str]| backlink_groups(&[("Ranger log", lines.to_vec())]);
    let saw = "Saw three animals, see [[Quokka field guide]].";
    let ate = "They ate, as in [[Quokka field guide#Diet]].";
    let todo = bl(&["Todo: start a [[Quokka census]]."]);
    let open = "Open question: [[Quokka field guide#Predators]].";

    let file_doc = format!(
        "`File Preview:`\n\n{GUIDE}{BACKLINKS_HEAD}{}",
        bl(&[saw, ate, open])
    );
    assert_eq!(doc("Quokka field guide"), file_doc);
    let h1_body = GUIDE.split_once("---\n# ").unwrap().1;
    assert_eq!(
        doc("Quokka field guide#Quokka field guide"),
        format!("`Heading Preview:`\n\n# {h1_body}{BACKLINKS_HEAD}No Backlinks")
    );
    assert_eq!(
        doc("Quokka field guide#Habitat"),
        format!(
            "`Heading Preview:`\n\n## Habitat\n\nDry scrub and swamp edges.\n\n## Diet\n\nGrasses and leaves.\n{BACKLINKS_HEAD}No Backlinks"
        )
    );
    assert_eq!(
        doc("Quokka field guide#Diet"),
        format!(
            "`Heading Preview:`\n\n## Diet\n\nGrasses and leaves.\n{BACKLINKS_HEAD}{}",
            bl(&[ate])
        )
    );
    assert_eq!(
        doc("Quokka field guide#^qhome"),
        format!(
            "`Block Preview:`\n\nQuokkas live on Rottnest Island. ^qhome\n{BACKLINKS_HEAD}No Backlinks"
        )
    );
    assert_eq!(
        doc("Quokka census"),
        format!("No Preview{BACKLINKS_HEAD}{todo}")
    );
    assert_eq!(
        doc("Quokka field guide#Predators"),
        format!("No Preview{BACKLINKS_HEAD}{}", bl(&[open]))
    );

    // The alias item previews its file.
    s.change(SCRATCH, SCRATCH_TEXT);
    let steps = type_steps(&mut s, (2, 0), "[[scrub w");
    let last = steps.last().unwrap();
    assert_eq!(
        find_item(&last.items, "scrub wallaby")["documentation"],
        json!({"kind": "markdown", "value": file_doc})
    );
}

// ---------------------------------------------------------------------------
// A9 accept then go to definition
// ---------------------------------------------------------------------------

/// A9: links produced by accepting a candidate resolve with go-to-definition:
/// block (`^qhome` span), heading (its line), dotted file name (file start),
/// in one buffer, typed line by line.
#[test]
fn a9_accepted_links_resolve_with_definition() {
    let mut s = start("a9_definition");
    let mut text = SCRATCH_TEXT.to_string();
    let picks = [
        (2u32, "[[Quokka field guide#^q", "Quokka field guide#^qhome"),
        (3, "[[Quokka field guide#H", "Quokka field guide#Habitat"),
        (4, "[[Mac Lane I.7", "Mac Lane I.7 Foundations"),
    ];
    for (line, typed, label) in picks {
        let steps = type_steps(&mut s, (line, 0), typed);
        check_wiki_steps(&steps, 0);
        let last = steps.last().unwrap();
        let item = find_item(&last.items, label);
        text = apply_completion(&last.text, item, last.cursor);
        text.push('\n'); // next empty line for the next link
        s.change(SCRATCH, &text);
    }
    assert_eq!(
        text,
        "Field notes.\n\n[[Quokka field guide#^qhome]]\n[[Quokka field guide#Habitat]]\n[[Mac Lane I.7 Foundations]]\n\n"
    );
    assert_eq!(range_of(GUIDE, "^qhome"), range(5, 33, 5, 39));
    assert_eq!(
        def(&mut s, (2, 10)),
        vec![loc("Quokka field guide.md", range(5, 33, 5, 39))]
    );
    assert_eq!(
        def(&mut s, (3, 25)),
        vec![loc("Quokka field guide.md", guide_line_range("## Habitat"))]
    );
    assert_eq!(
        def(&mut s, (4, 5)),
        vec![loc("Mac Lane I.7 Foundations.md", range(0, 0, 0, 1))]
    );
}
