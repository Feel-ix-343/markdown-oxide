//! Proof tests for section H of the feature claims: code actions (Create
//! File, Append Heading, target folders), unresolved-reference diagnostics,
//! semantic tokens and rename (file, heading, tag).
//!
//! Every test writes its own notes into the temp vault copy before the server
//! starts, so expected positions and texts are fully known. Edits returned by
//! the server are applied the way an editor does (`Server::apply_edit`), then
//! files on disk, diagnostics, tokens, definitions and references are
//! re-checked.

use crate::harness::*;
use serde_json::{json, Value};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Local helpers
// ---------------------------------------------------------------------------

/// Start a server on a study vault copy with extra notes written first.
fn start_notes(
    name: &str,
    config: Option<&'static str>,
    semantic_tokens: bool,
    notes: &[(&str, &str)],
) -> Server {
    let vault = TempVault::new(name);
    for (rel, text) in notes {
        vault.write(rel, text);
    }
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    Server::spawn(
        vault,
        Options {
            semantic_tokens,
            config,
            ..Options::default()
        },
    )
}

fn diag(r: Value, message: &str) -> Value {
    json!({"range": r, "message": message, "severity": 3, "source": "markdown-oxide"})
}

/// Diagnostics sorted by range (the server computes them in parallel).
fn sorted(mut d: Vec<Value>) -> Vec<Value> {
    d.sort_by_key(|v| v["range"].to_string());
    d
}

/// Cursor two chars into the first occurrence of `needle`.
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

fn rel_of(s: &Server, uri: &str) -> String {
    let path = tower_lsp::lsp_types::Url::parse(uri)
        .unwrap()
        .to_file_path()
        .unwrap();
    path.strip_prefix(s.root())
        .unwrap()
        .to_string_lossy()
        .to_string()
}

/// Bounded wait for negative checks only ("nothing is published"):
/// diagnostics are debounced by 300 ms, 1.5 s is ample.
fn quiet_period(s: &Server) {
    let _ = s.try_response(i64::MAX, Duration::from_millis(1500));
}

/// Semantic tokens as (deltaLine, deltaStart, length, type, modifiers).
fn tokens(s: &mut Server, rel: &str) -> Vec<[u64; 5]> {
    let res = s.semantic_tokens(rel);
    res["data"]
        .as_array()
        .unwrap_or_else(|| panic!("no token data: {res}"))
        .chunks(5)
        .map(|c| {
            [
                c[0].as_u64().unwrap(),
                c[1].as_u64().unwrap(),
                c[2].as_u64().unwrap(),
                c[3].as_u64().unwrap(),
                c[4].as_u64().unwrap(),
            ]
        })
        .collect()
}

/// (rel path, range, newText) for every text edit of a WorkspaceEdit's
/// `documentChanges` (sorted); resource operations returned separately.
fn edit_triples(s: &Server, edit: &Value) -> (Vec<(String, Value, String)>, Vec<Value>) {
    let mut edits = vec![];
    let mut ops = vec![];
    for op in edit["documentChanges"].as_array().expect("documentChanges") {
        if op.get("kind").is_some() {
            ops.push(op.clone());
            continue;
        }
        let rel = rel_of(s, op["textDocument"]["uri"].as_str().unwrap());
        for e in op["edits"].as_array().unwrap() {
            edits.push((
                rel.clone(),
                e["range"].clone(),
                e["newText"].as_str().unwrap().to_string(),
            ));
        }
    }
    edits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    (edits, ops)
}

fn triple(rel: &str, r: Value, new_text: &str) -> (String, Value, String) {
    (rel.to_string(), r, new_text.to_string())
}

fn sort_triples(mut v: Vec<(String, Value, String)>) -> Vec<(String, Value, String)> {
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    v
}

fn sort_locs(mut v: Vec<(String, Value)>) -> Vec<(String, Value)> {
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    v
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

fn refs(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.references(rel, pos);
    locations(s, &v)
}

/// Ranges of every `[...](...)` markdown link on line `line` of `text`.
fn md_link_ranges(text: &str, line: u32) -> Vec<Value> {
    let chars: Vec<char> = text.lines().nth(line as usize).unwrap().chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i;
            while j + 1 < chars.len() && !(chars[j] == ']' && chars[j + 1] == '(') {
                j += 1;
            }
            let mut k = j;
            while k < chars.len() && chars[k] != ')' {
                k += 1;
            }
            out.push(range(line, i as u32, line, k as u32 + 1));
            i = k + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// Command of a note-creating action (#491, `open_created_notes` on by
/// default): the server applies `edit` (`workspace/applyEdit`), then opens
/// `rel` (`window/showDocument`). Such actions carry no `edit` of their own.
fn open_note_command(s: &Server, rel: &str, edit: Value) -> Value {
    json!({"title": "Open created note", "command": "moxide.openNote", "arguments": [s.uri(rel), edit]})
}

fn create_file_action(s: &Server, rel: &str) -> Value {
    let edit = json!({"documentChanges": [{"kind": "create", "uri": s.uri(rel)}]});
    json!({
        "title": format!("Create File: {rel:?}"),
        "command": open_note_command(s, rel, edit),
    })
}

/// The `window/showDocument` request that opens `rel`.
fn show_document(s: &Server, rel: &str) -> Value {
    json!({"uri": s.uri(rel), "external": false, "takeFocus": true})
}

/// LSP forbids start > end; swap them so the Append Heading edit (whose range
/// is inverted on main, see `bug_append_heading_range_is_not_inverted`) can
/// be applied by the harness.
fn normalise_ranges(edit: &Value) -> Value {
    let mut edit = edit.clone();
    for op in edit["documentChanges"].as_array_mut().unwrap() {
        if let Some(edits) = op.get_mut("edits").and_then(|e| e.as_array_mut()) {
            for e in edits {
                let r = &mut e["range"];
                let key = |p: &Value| {
                    (
                        p["line"].as_u64().unwrap(),
                        p["character"].as_u64().unwrap(),
                    )
                };
                if key(&r["start"]) > key(&r["end"]) {
                    let start = r["start"].clone();
                    r["start"] = r["end"].clone();
                    r["end"] = start;
                }
            }
        }
    }
    edit
}

// ---------------------------------------------------------------------------
// H1: Create File code action
// ---------------------------------------------------------------------------

const PLAN: &str = "Plan.md";
const PLAN_TEXT: &str = "# Plan\n\nRead [[Sheaf cohomology]] next.\n";

/// The unresolved `[[Sheaf cohomology]]` is flagged (diagnostic + token type
/// 1); the only code action is exactly `Create File: "Sheaf cohomology.md"`
/// (no kind) whose edit is one CreateFile. Applied by the editor,
/// the empty file exists, the diagnostic clears, the token turns resolved,
/// the link resolves and the new note's references contain the link.
/// The code actions for fixing an unresolved link (Create File / Append
/// Heading). Other actions the server may add at the same position, such as a
/// table-of-contents action on feat/toc-code-action, are not under test here.
fn link_fix_actions(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<Value> {
    s.code_actions(rel, pos)
        .into_iter()
        .filter(|a| {
            let t = a["title"].as_str().unwrap_or("");
            t.starts_with("Create File") || t.starts_with("Append Heading")
        })
        .collect()
}

#[test]
fn h1_create_file_creates_note_and_clears_diagnostic() {
    let mut s = start_notes("pe_h1", None, true, &[(PLAN, PLAN_TEXT)]);
    s.open(PLAN);
    let link = range_of(PLAN_TEXT, "[[Sheaf cohomology]]");
    assert_eq!(link, range(2, 5, 2, 25));
    let d = s.wait_diagnostics(PLAN, "unresolved link", |d| !d.is_empty());
    assert_eq!(d, vec![diag(link.clone(), "Unresolved Reference")]);
    assert_eq!(tokens(&mut s, PLAN), vec![[2, 5, 20, 1, 0]]);
    assert_eq!(def(&mut s, PLAN, (2, 8)), vec![]);

    let expected = create_file_action(&s, "Sheaf cohomology.md");
    for pos in [(2, 5), (2, 14), (2, 25)] {
        assert_eq!(
            link_fix_actions(&mut s, PLAN, pos),
            vec![expected.clone()],
            "at {pos:?}"
        );
    }
    for pos in [(0, 2), (2, 4), (2, 26)] {
        assert_eq!(
            link_fix_actions(&mut s, PLAN, pos),
            Vec::<Value>::new(),
            "at {pos:?}"
        );
    }
    let act = &link_fix_actions(&mut s, PLAN, (2, 14))[0];

    assert!(!s.vault.path("Sheaf cohomology.md").exists());
    s.apply_action(act).unwrap();
    assert_eq!(s.vault.read("Sheaf cohomology.md"), "");
    assert_eq!(
        s.show_documents(),
        vec![show_document(&s, "Sheaf cohomology.md")]
    );

    s.wait_diagnostics(PLAN, "cleared", |d| d.is_empty());
    assert_eq!(tokens(&mut s, PLAN), vec![[2, 5, 20, 0, 0]]);
    assert_eq!(
        def(&mut s, PLAN, (2, 8)),
        vec![loc("Sheaf cohomology.md", range(0, 0, 0, 1))]
    );
    assert_eq!(
        refs(&mut s, "Sheaf cohomology.md", (0, 0)),
        vec![loc(PLAN, link)]
    );
    assert_eq!(link_fix_actions(&mut s, PLAN, (2, 14)), Vec::<Value>::new());
    // The server applied the action's edit through the editor (#491).
    assert_eq!(s.applied_edits(), vec![action_edit(act)]);
}

// ---------------------------------------------------------------------------
// H2 / H3: Append Heading code action
// ---------------------------------------------------------------------------

const BASIS: &str = "Basis.md";
const BASIS_TEXT: &str = "# Basis\n\nA basis of a space.\n\n## Examples\n\nThe standard basis.\n";

/// `[[Basis#Dimension]]` (file exists, heading missing): one action titled
/// `Append Heading "Dimension" to file Basis.md, creating it if it doesn't
/// exist` = CreateFile(ignoreIfExists) + an insert of `\n\n# Dimension` at
/// the end of Basis.md. Applied (range normalised, see the bug test), Basis.md
/// is exactly the old text + `\n\n# Dimension`, the diagnostic clears and the
/// link goes to the new heading, whose references contain the link.
#[test]
fn h2_append_heading_to_existing_note() {
    let text = "# Plan\n\nThen [[Basis#Dimension]].\n";
    let mut s = start_notes("pe_h2", None, true, &[(PLAN, text), (BASIS, BASIS_TEXT)]);
    s.open(PLAN);
    let link = range_of(text, "[[Basis#Dimension]]");
    let d = s.wait_diagnostics(PLAN, "unresolved heading", |d| !d.is_empty());
    assert_eq!(d, vec![diag(link.clone(), "Unresolved Reference")]);
    assert_eq!(tokens(&mut s, PLAN), vec![[2, 5, 19, 1, 0]]);

    let acts = link_fix_actions(&mut s, PLAN, inside(text, "[[Basis#Dimension]]"));
    assert_eq!(acts.len(), 1, "{acts:#?}");
    let act = &acts[0];
    assert_eq!(
        act["title"],
        json!("Append Heading \"Dimension\" to file Basis.md, creating it if it doesn't exist")
    );
    let uri = s.uri(BASIS);
    let ops = act["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(
        ops[0],
        json!({"kind": "create", "uri": uri, "options": {"ignoreIfExists": true, "overwrite": false}})
    );
    assert_eq!(ops[1]["textDocument"], json!({"uri": uri, "version": null}));
    let edits = ops[1]["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["newText"], json!("\n\n# Dimension"));
    // Insertion point: the end of the file, the start of the empty last
    // line (ropey counts 8 lines including the one after the final newline).
    assert_eq!(edits[0]["range"]["end"], position(7, 0));

    s.apply_edit(&normalise_ranges(&act["edit"])).unwrap();
    let expected = format!("{BASIS_TEXT}\n\n# Dimension");
    assert_eq!(s.vault.read(BASIS), expected);
    assert_eq!(
        expected,
        "# Basis\n\nA basis of a space.\n\n## Examples\n\nThe standard basis.\n\n\n# Dimension"
    );

    s.wait_diagnostics(PLAN, "cleared", |d| d.is_empty());
    assert_eq!(tokens(&mut s, PLAN), vec![[2, 5, 19, 0, 0]]);
    let heading = range(9, 0, 9, 11);
    assert_eq!(heading, range_of(&expected, "# Dimension"));
    assert_eq!(def(&mut s, PLAN, (2, 8)), vec![loc(BASIS, heading)]);
    assert_eq!(refs(&mut s, BASIS, (9, 3)), vec![loc(PLAN, link)]);
    assert_eq!(
        link_fix_actions(&mut s, PLAN, inside(text, "[[Basis#Dimension]]")),
        Vec::<Value>::new()
    );
}

/// `[[Kan lift#Intro]]` (neither file nor heading exists): exactly one
/// action, Append Heading, = CreateFile(ignoreIfExists) + insert `# Intro`,
/// carried by the open command (#491). Applied, `Kan lift.md` contains
/// exactly `# Intro`, is opened, and the link resolves to that heading.
#[test]
fn h3_append_heading_creates_missing_note() {
    let text = "# Plan\n\nSee [[Kan lift#Intro]].\n";
    let mut s = start_notes("pe_h3", None, true, &[(PLAN, text)]);
    s.open(PLAN);
    let link = range_of(text, "[[Kan lift#Intro]]");
    let d = s.wait_diagnostics(PLAN, "unresolved", |d| !d.is_empty());
    assert_eq!(d, vec![diag(link.clone(), "Unresolved Reference")]);

    let acts = link_fix_actions(&mut s, PLAN, inside(text, "[[Kan lift#Intro]]"));
    let uri = s.uri("Kan lift.md");
    assert_eq!(
        acts,
        vec![json!({
            "title": "Append Heading \"Intro\" to file Kan lift.md, creating it if it doesn't exist",
            "command": open_note_command(&s, "Kan lift.md", json!({"documentChanges": [
                {"kind": "create", "uri": uri, "options": {"ignoreIfExists": true, "overwrite": false}},
                {"textDocument": {"uri": uri, "version": null}, "edits": [
                    {"newText": "# Intro", "range": range(0, 0, 0, 0)}
                ]},
            ]})),
        })]
    );
    assert!(!s.vault.path("Kan lift.md").exists());
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(s.vault.read("Kan lift.md"), "# Intro");
    assert_eq!(s.show_documents(), vec![show_document(&s, "Kan lift.md")]);

    s.wait_diagnostics(PLAN, "cleared", |d| d.is_empty());
    assert_eq!(tokens(&mut s, PLAN), vec![[2, 4, 18, 0, 0]]);
    assert_eq!(
        def(&mut s, PLAN, (2, 8)),
        vec![loc("Kan lift.md", range(0, 0, 0, 7))]
    );
    assert_eq!(refs(&mut s, "Kan lift.md", (0, 3)), vec![loc(PLAN, link)]);
}

// ---------------------------------------------------------------------------
// H4: target folders (both values of both keys)
// ---------------------------------------------------------------------------

const FOLDERS_TEXT: &str =
    "# Plan\n\n[[2025-04-20]] [[Kan lift]] [[Toposes#Intro]] [[2025-04-21#Morning]]\n";

/// Apply every action offered at the four links and return them.
fn folder_actions(s: &mut Server) -> Vec<Value> {
    let mut all = vec![];
    for needle in [
        "[[2025-04-20]]",
        "[[Kan lift]]",
        "[[Toposes#Intro]]",
        "[[2025-04-21#Morning]]",
    ] {
        let acts = link_fix_actions(s, PLAN, inside(FOLDERS_TEXT, needle));
        assert_eq!(acts.len(), 1, "{needle}: {acts:#?}");
        all.push(acts[0].clone());
    }
    all
}

fn check_folders(s: &mut Server, daily: &str, new: &str) {
    s.open(PLAN);
    s.wait_diagnostics(PLAN, "four unresolved", |d| d.len() == 4);
    let p = |dir: &str, f: &str| {
        if dir.is_empty() {
            f.to_string()
        } else {
            format!("{dir}/{f}")
        }
    };
    let acts = folder_actions(s);
    assert_eq!(acts[0], create_file_action(s, &p(daily, "2025-04-20.md")));
    assert_eq!(acts[1], create_file_action(s, &p(new, "Kan lift.md")));
    // Append Heading: the title names the link path, the edit the folder.
    assert_eq!(
        acts[2]["title"],
        json!("Append Heading \"Intro\" to file Toposes.md, creating it if it doesn't exist")
    );
    assert_eq!(
        action_edit(&acts[2])["documentChanges"][0]["uri"],
        json!(s.uri(&p(new, "Toposes.md")))
    );
    assert_eq!(
        acts[3]["title"],
        json!("Append Heading \"Morning\" to file 2025-04-21.md, creating it if it doesn't exist")
    );
    assert_eq!(
        action_edit(&acts[3])["documentChanges"][0]["uri"],
        json!(s.uri(&p(daily, "2025-04-21.md")))
    );
    for a in &acts {
        s.apply_action(a).unwrap();
    }
    // All four notes were new, so each was opened (#491).
    assert_eq!(
        s.show_documents(),
        vec![
            show_document(s, &p(daily, "2025-04-20.md")),
            show_document(s, &p(new, "Kan lift.md")),
            show_document(s, &p(new, "Toposes.md")),
            show_document(s, &p(daily, "2025-04-21.md")),
        ]
    );
    assert_eq!(s.vault.read(&p(daily, "2025-04-20.md")), "");
    assert_eq!(s.vault.read(&p(new, "Kan lift.md")), "");
    assert_eq!(s.vault.read(&p(new, "Toposes.md")), "# Intro");
    assert_eq!(s.vault.read(&p(daily, "2025-04-21.md")), "# Morning");
    s.wait_diagnostics(PLAN, "all resolved", |d| d.is_empty());
    assert_eq!(
        def(&mut *s, PLAN, inside(FOLDERS_TEXT, "[[2025-04-20]]")),
        vec![loc(&p(daily, "2025-04-20.md"), range(0, 0, 0, 1))]
    );
    assert_eq!(
        def(&mut *s, PLAN, inside(FOLDERS_TEXT, "[[Kan lift]]")),
        vec![loc(&p(new, "Kan lift.md"), range(0, 0, 0, 1))]
    );
    assert_eq!(
        def(&mut *s, PLAN, inside(FOLDERS_TEXT, "[[Toposes#Intro]]")),
        vec![loc(&p(new, "Toposes.md"), range(0, 0, 0, 7))]
    );
    assert_eq!(
        def(
            &mut *s,
            PLAN,
            inside(FOLDERS_TEXT, "[[2025-04-21#Morning]]")
        ),
        vec![loc(&p(daily, "2025-04-21.md"), range(0, 0, 0, 9))]
    );
}

/// Defaults (both keys unset = ""): date notes and other notes (Create File
/// and Append Heading) are all created in the vault root.
#[test]
fn h4_default_folders_create_in_vault_root() {
    let mut s = start_notes("pe_h4_default", None, true, &[(PLAN, FOLDERS_TEXT)]);
    check_folders(&mut s, "", "");
    assert!(!s.vault.path("Daily").exists() && !s.vault.path("Inbox").exists());
}

/// `daily_notes_folder = "Daily"`, `new_file_folder_path = "Inbox"`: date
/// links (file and heading) go to Daily/, all other notes to Inbox/.
#[test]
fn h4_configured_folders_route_daily_and_new_notes() {
    let mut s = start_notes(
        "pe_h4_cfg",
        Some("daily_notes_folder = \"Daily\"\nnew_file_folder_path = \"Inbox\"\n"),
        true,
        &[(PLAN, FOLDERS_TEXT)],
    );
    check_folders(&mut s, "Daily", "Inbox");
    assert!(!s.vault.path("2025-04-20.md").exists());
    assert!(!s.vault.path("Kan lift.md").exists());
}

// ---------------------------------------------------------------------------
// H5: diagnostics
// ---------------------------------------------------------------------------

/// Exact diagnostics for an open note: unresolved file link (once), an
/// unresolved file linked 12 times elsewhere, 11 wikilinks and 1 markdown
/// link ("used 13 times" with this one),
/// an unresolved heading of an existing file, an unresolved markdown link.
/// Resolved file/heading/block links and tags get none; a note that is not
/// open gets nothing published. Removing a link and creating a target clear
/// exactly the matching diagnostics.
#[test]
fn h5_diagnostics_exact_messages_ranges_and_clearing() {
    let text = "# Draft\n\n\
                Links: [[Nowhere note]], [[Homotopy type theory]], [[Functor#No such heading]].\n\
                Markdown: [later](Elsewhere note).\n\
                Fine: [[Functor]], [[Functor#Definition]], [[Functor#^fdef]], [f](Functor), #review.\n";
    let other = "Closed note with [[Nowhere note]].\n";
    let mut s = start_notes(
        "pe_h5",
        None,
        true,
        &[("Draft.md", text), ("Closed.md", other)],
    );
    s.open("Draft.md");
    let hott = occurrences(
        &s,
        &[
            "[[Homotopy type theory]]",
            "[Homotopy type theory](<Homotopy type theory.md>)",
        ],
    )
    .len();
    assert_eq!(hott, 13);
    let expected = sorted(vec![
        diag(
            range_of(text, "[[Nowhere note]]"),
            "Unresolved Reference used 2 times",
        ),
        diag(
            range_of(text, "[[Homotopy type theory]]"),
            "Unresolved Reference used 13 times",
        ),
        diag(
            range_of(text, "[[Functor#No such heading]]"),
            "Unresolved Reference",
        ),
        diag(
            range_of(text, "[later](Elsewhere note)"),
            "Unresolved Reference",
        ),
    ]);
    assert_eq!(expected[0]["range"], range(2, 7, 2, 23));
    let got = s.wait_diagnostics("Draft.md", "four", |d| d.len() == 4);
    assert_eq!(sorted(got), expected);
    assert_eq!(s.latest_diagnostics("Closed.md"), None);

    // Remove the heading link: exactly the three others remain.
    let text2 = text.replace(", [[Functor#No such heading]]", "");
    s.change("Draft.md", &text2);
    let got = s.wait_diagnostics("Draft.md", "three", |d| d.len() == 3);
    assert_eq!(
        sorted(got),
        sorted(vec![
            diag(
                range_of(&text2, "[[Nowhere note]]"),
                "Unresolved Reference used 2 times"
            ),
            diag(
                range_of(&text2, "[[Homotopy type theory]]"),
                "Unresolved Reference used 13 times"
            ),
            diag(
                range_of(&text2, "[later](Elsewhere note)"),
                "Unresolved Reference"
            ),
        ])
    );
    // Create two targets on disk (file watcher): only HoTT is left.
    s.vault.write("Nowhere note.md", "# Nowhere note\n");
    s.vault.write("Elsewhere note.md", "# Elsewhere note\n");
    let ev = vec![
        json!({"uri": s.uri("Nowhere note.md"), "type": 1}),
        json!({"uri": s.uri("Elsewhere note.md"), "type": 1}),
    ];
    s.save("Draft.md");
    s.watched_files_changed(ev);
    let got = s.wait_diagnostics("Draft.md", "one", |d| d.len() == 1);
    assert_eq!(
        got,
        vec![diag(
            range_of(&text2, "[[Homotopy type theory]]"),
            "Unresolved Reference used 13 times"
        )]
    );
    // Removing the last one publishes an empty list.
    let text3 = text2.replace(", [[Homotopy type theory]]", "");
    s.change("Draft.md", &text3);
    s.wait_diagnostics("Draft.md", "empty", |d| d.is_empty());
}

/// "used N times" counts references of the same link syntax only: a
/// wikilink and a markdown link to the same missing note each say
/// "Unresolved Reference", although find-references on either returns both.
#[test]
fn bug_unresolved_count_spans_link_syntaxes() {
    let text = "# Draft\n\nSee [[Nowhere note]] and [again](Nowhere note).\n";
    let mut s = start_notes("pe_h5_mixed", None, true, &[("Draft.md", text)]);
    s.open("Draft.md");
    let both = sort_locs(vec![
        loc("Draft.md", range_of(text, "[[Nowhere note]]")),
        loc("Draft.md", range_of(text, "[again](Nowhere note)")),
    ]);
    assert_eq!(
        refs(&mut s, "Draft.md", inside(text, "[[Nowhere note]]")),
        both
    );
    let got = s.wait_diagnostics("Draft.md", "two", |d| d.len() == 2);
    assert_eq!(
        sorted(got),
        sorted(vec![
            diag(
                range_of(text, "[[Nowhere note]]"),
                "Unresolved Reference used 2 times"
            ),
            diag(
                range_of(text, "[again](Nowhere note)"),
                "Unresolved Reference used 2 times"
            ),
        ])
    );
}

// ---------------------------------------------------------------------------
// H6: unresolved_diagnostics = false keeps unresolved tokens
// ---------------------------------------------------------------------------

const TOK: &str = "Tok.md";
const TOK_TEXT: &str =
    "See [[Functor]] and [[Nowhere note]] #draft\n\nAlso [m](Monad) and [x](Nowhere else).\n";

fn tok_expected() -> Vec<[u64; 5]> {
    // [[Functor]] 0:4 len 11 resolved; [[Nowhere note]] 0:20 len 16
    // unresolved; #draft 0:37 len 6 (tags are never unresolved); [m](Monad)
    // 2:5 len 10 resolved; [x](Nowhere else) 2:20 len 17 unresolved.
    vec![
        [0, 4, 11, 0, 0],
        [0, 16, 16, 1, 0],
        [0, 17, 6, 0, 0],
        [2, 5, 10, 0, 0],
        [0, 15, 17, 1, 0],
    ]
}

/// With `unresolved_diagnostics = false` nothing is published for the open
/// note, but semantic tokens still mark both unresolved links with type 1
/// (`comment` in the legend) and the Create File action is still offered.
/// Control: the same note with `unresolved_diagnostics = true` gets exactly
/// two diagnostics and the same tokens.
#[test]
fn h6_no_diagnostics_but_unresolved_tokens() {
    let mut s = start_notes(
        "pe_h6_off",
        Some("unresolved_diagnostics = false\n"),
        true,
        &[(TOK, TOK_TEXT)],
    );
    s.open(TOK);
    assert_eq!(tokens(&mut s, TOK), tok_expected());
    quiet_period(&s);
    assert_eq!(s.latest_diagnostics(TOK), None, "nothing is published");
    assert_eq!(s.diagnostics_seq(), 0);
    assert_eq!(
        link_fix_actions(&mut s, TOK, inside(TOK_TEXT, "[[Nowhere note]]")),
        vec![create_file_action(&s, "Nowhere note.md")]
    );

    let mut on = start_notes(
        "pe_h6_on",
        Some("unresolved_diagnostics = true\n"),
        true,
        &[(TOK, TOK_TEXT)],
    );
    on.open(TOK);
    let got = on.wait_diagnostics(TOK, "two", |d| d.len() == 2);
    assert_eq!(
        sorted(got),
        sorted(vec![
            diag(
                range_of(TOK_TEXT, "[[Nowhere note]]"),
                "Unresolved Reference"
            ),
            diag(
                range_of(TOK_TEXT, "[x](Nowhere else)"),
                "Unresolved Reference"
            ),
        ])
    );
    assert_eq!(tokens(&mut on, TOK), tok_expected());
}

// ---------------------------------------------------------------------------
// H7: semantic_tokens switch and client capability
// ---------------------------------------------------------------------------

/// `semantic_tokens = false`: the request returns null and no
/// `workspace/semanticTokens/refresh` is sent after edits. `semantic_tokens =
/// true` (with the client capability): exact token data, refreshes sent. A
/// client without the semanticTokens capability gets null even when the
/// config says true.
#[test]
fn h7_semantic_tokens_switch_and_capability() {
    // Explicitly on.
    let mut on = start_notes(
        "pe_h7_on",
        Some("semantic_tokens = true\n"),
        true,
        &[(TOK, TOK_TEXT)],
    );
    on.open(TOK);
    assert_eq!(tokens(&mut on, TOK), tok_expected());
    on.wait_diagnostics(TOK, "published", |_| true);
    assert!(on.semantic_refreshes() >= 1);
    // Tokens follow edits: drop the first line.
    on.change(TOK, "\nAlso [m](Monad) and [x](Nowhere else).\n");
    assert_eq!(
        tokens(&mut on, TOK),
        vec![[1, 5, 10, 0, 0], [0, 15, 17, 1, 0]]
    );

    // Off in the config.
    let mut off = start_notes(
        "pe_h7_off",
        Some("semantic_tokens = false\n"),
        true,
        &[(TOK, TOK_TEXT)],
    );
    off.open(TOK);
    assert_eq!(off.semantic_tokens(TOK), Value::Null);
    let seq = off.diagnostics_seq();
    off.change(TOK, "See [[Monad]]\n");
    off.wait_diagnostics_after(seq);
    assert_eq!(off.semantic_tokens(TOK), Value::Null);
    assert_eq!(off.semantic_refreshes(), 0);

    // Client without the capability, config says true.
    let mut nocap = start_notes(
        "pe_h7_nocap",
        Some("semantic_tokens = true\n"),
        false,
        &[(TOK, TOK_TEXT)],
    );
    nocap.open(TOK);
    let seq = nocap.diagnostics_seq();
    nocap.change(TOK, "See [[Monad]] and [[Nowhere note]]\n");
    nocap.wait_diagnostics_after(seq);
    assert_eq!(nocap.semantic_tokens(TOK), Value::Null);
    assert_eq!(nocap.semantic_refreshes(), 0);
}

// ---------------------------------------------------------------------------
// H8: rename a file
// ---------------------------------------------------------------------------

const SHEAF: &str = "Cosheaf.md";
const SHEAF_TEXT: &str =
    "# Cosheaf\n\nA sheaf on a space.\n\n## Gluing\n\nLocal sections glue. ^glue1\n";
const REFS: &str = "Refs.md";
const REFS_WIKI: &str = "# Refs\n\n\
     Wiki: [[Cosheaf]] and [[Cosheaf|sheaves]].\n\
     Heading: [[Cosheaf#Gluing]] and [[Cosheaf#Gluing|glue]].\n";
const REFS_BLOCK: &str = "Block: [[Cosheaf#^glue1]].\n";
const REFS_MD: &str = "Markdown: [sheaves](Cosheaf) and [gluing](Cosheaf#Gluing).\n";

/// Rename `Cosheaf.md` to `Cosheaves` (cursor in the body): a RenameFile
/// (last operation) plus one edit per reference. Wikilinks keep display text
/// and heading: `[[Cosheaves]]`, `[[Cosheaves|sheaves]]`,
/// `[[Cosheaves#Gluing]]`, `[[Cosheaves#Gluing|glue]]`; both markdown links
/// are edited too (exact md text: see the ignored
/// `bug_rename_file_markdown_links_exact`; block links: see
/// `bug_rename_file_keeps_block_link_caret`). Applied: Cosheaves.md has the
/// old content, Cosheaf.md is gone, all 6 links point at Cosheaves, nothing
/// is unresolved, references to Cosheaves list all 6 links.
#[test]
fn h8_rename_file_updates_wiki_and_markdown_links() {
    let refs_text = format!("{REFS_WIKI}{REFS_MD}");
    let mut s = start_notes(
        "pe_h8",
        None,
        true,
        &[(SHEAF, SHEAF_TEXT), (REFS, &refs_text)],
    );
    s.open(REFS);
    s.open(SHEAF);
    let edit = s.rename(SHEAF, (2, 3), "Cosheaves");
    let ops_all = edit["documentChanges"].as_array().unwrap();
    assert_eq!(
        ops_all.last().unwrap(),
        &json!({"kind": "rename", "oldUri": s.uri(SHEAF), "newUri": s.uri("Cosheaves.md")})
    );
    let (edits, ops) = edit_triples(&s, &edit);
    assert_eq!(ops.len(), 1);
    let r = |n: &str| range_of(&refs_text, n);
    let wiki: Vec<_> = edits
        .iter()
        .filter(|e| !e.2.starts_with("[s") && !e.2.starts_with("[g") && !e.2.starts_with("[|"))
        .cloned()
        .collect();
    assert_eq!(
        wiki,
        sort_triples(vec![
            triple(REFS, r("[[Cosheaf]]"), "[[Cosheaves]]"),
            triple(REFS, r("[[Cosheaf|sheaves]]"), "[[Cosheaves|sheaves]]"),
            triple(REFS, r("[[Cosheaf#Gluing]]"), "[[Cosheaves#Gluing]]"),
            triple(
                REFS,
                r("[[Cosheaf#Gluing|glue]]"),
                "[[Cosheaves#Gluing|glue]]"
            ),
        ])
    );
    // Both markdown links are edited, pointing at the new name.
    let md: Vec<_> = edits.iter().filter(|e| !wiki.contains(e)).collect();
    assert_eq!(md.len(), 2, "{md:?}");
    assert_eq!(md[0].1, r("[sheaves](Cosheaf)"));
    assert!(md[0].2.ends_with("](Cosheaves)"), "{:?}", md[0].2);
    assert_eq!(md[1].1, r("[gluing](Cosheaf#Gluing)"));
    assert!(md[1].2.ends_with("](Cosheaves#Gluing)"), "{:?}", md[1].2);

    s.apply_edit(&edit).unwrap();
    assert!(!s.vault.path(SHEAF).exists());
    assert_eq!(s.vault.read("Cosheaves.md"), SHEAF_TEXT);
    let new_refs = s.vault.read(REFS);
    assert_eq!(new_refs, s.text(REFS));
    assert!(new_refs.starts_with(&REFS_WIKI.replace("[[Cosheaf", "[[Cosheaves")));
    assert!(!new_refs.contains("Cosheaf"));

    s.wait_diagnostics(REFS, "nothing unresolved", |d| d.is_empty());
    assert!(tokens(&mut s, REFS).iter().all(|t| t[3] == 0));
    assert_eq!(tokens(&mut s, REFS).len(), 6);
    let mut all: Vec<_> = [
        "[[Cosheaves]]",
        "[[Cosheaves|sheaves]]",
        "[[Cosheaves#Gluing]]",
        "[[Cosheaves#Gluing|glue]]",
    ]
    .iter()
    .map(|n| loc(REFS, range_of(&new_refs, n)))
    .collect();
    all.extend(
        md_link_ranges(&new_refs, 4)
            .into_iter()
            .map(|r| loc(REFS, r)),
    );
    assert_eq!(all.len(), 6);
    assert_eq!(refs(&mut s, "Cosheaves.md", (2, 3)), sort_locs(all));
    assert_eq!(
        def(&mut s, REFS, inside(&new_refs, "[[Cosheaves]]")),
        vec![loc("Cosheaves.md", range(0, 0, 0, 1))]
    );
    assert_eq!(
        def(&mut s, REFS, inside(&new_refs, "[[Cosheaves#Gluing|glue]]")),
        vec![loc("Cosheaves.md", range_of(SHEAF_TEXT, "## Gluing"))]
    );
}

/// A block link keeps its caret through a file rename:
/// `[[Cosheaf#^glue1]]` -> `[[Cosheaves#^glue1]]`. Main writes
/// `[[Cosheaves#glue1]]` (a heading link to a heading that does not exist),
/// so the link becomes unresolved.
#[test]
fn bug_rename_file_keeps_block_link_caret() {
    let refs_text = format!("{REFS_WIKI}{REFS_BLOCK}");
    let mut s = start_notes(
        "pe_h8_block",
        None,
        true,
        &[(SHEAF, SHEAF_TEXT), (REFS, &refs_text)],
    );
    s.open(REFS);
    let edit = s.rename(SHEAF, (2, 3), "Cosheaves");
    let (edits, _) = edit_triples(&s, &edit);
    assert!(
        edits.contains(&triple(
            REFS,
            range_of(&refs_text, "[[Cosheaf#^glue1]]"),
            "[[Cosheaves#^glue1]]"
        )),
        "{edits:?}"
    );
    s.apply_edit(&edit).unwrap();
    let new_refs = refs_text.replace("Cosheaf", "Cosheaves");
    assert_eq!(s.vault.read(REFS), new_refs);
    s.wait_diagnostics(REFS, "nothing unresolved", |d| d.is_empty());
    assert_eq!(
        def(&mut s, REFS, inside(&new_refs, "[[Cosheaves#^glue1]]")),
        // Block definitions point at the `^id`, as pinned by
        // proof_nav::definition_from_wikilinks_and_markdown_links_to_file_heading_block_and_footnote.
        vec![loc("Cosheaves.md", range_of(SHEAF_TEXT, "^glue1"))]
    );
}

/// Exact markdown-link output of a file rename: `[sheaves](Cosheaves)` and
/// `[gluing](Cosheaves#Gluing)`. Main writes `[|sheaves](Cosheaves)` and
/// `[|gluing](Cosheaves#Gluing)` (wikilink display syntax inside `[...]`).
#[test]
fn bug_rename_file_markdown_links_exact() {
    let refs_text = format!("{REFS_WIKI}{REFS_MD}");
    let mut s = start_notes(
        "pe_h8_md",
        None,
        true,
        &[(SHEAF, SHEAF_TEXT), (REFS, &refs_text)],
    );
    s.open(REFS);
    let edit = s.rename(SHEAF, (2, 3), "Cosheaves");
    let (edits, _) = edit_triples(&s, &edit);
    let md: Vec<_> = edits
        .into_iter()
        .filter(|e| e.1["start"]["line"] == 4)
        .collect();
    assert_eq!(
        md,
        sort_triples(vec![
            triple(
                REFS,
                range_of(&refs_text, "[sheaves](Cosheaf)"),
                "[sheaves](Cosheaves)"
            ),
            triple(
                REFS,
                range_of(&refs_text, "[gluing](Cosheaf#Gluing)"),
                "[gluing](Cosheaves#Gluing)"
            ),
        ])
    );
    s.apply_edit(&edit).unwrap();
    assert_eq!(
        s.vault.read(REFS),
        refs_text.replace("Cosheaf", "Cosheaves")
    );
}

// ---------------------------------------------------------------------------
// H9: rename a heading
// ---------------------------------------------------------------------------

/// Rename `## Gluing` to `Descent` from the heading line: the heading line
/// becomes `## Descent` (last operation) and both wikilinks to it become
/// `[[Cosheaf#Descent]]` / `[[Cosheaf#Descent|glue]]`; file and block links are
/// untouched. Applied: both notes on disk exactly, references from the
/// heading list the two links, they resolve, nothing is unresolved.
#[test]
fn h9_rename_heading_updates_wikilinks() {
    let mut s = start_notes(
        "pe_h9",
        None,
        true,
        &[
            (SHEAF, SHEAF_TEXT),
            (REFS, &format!("{REFS_WIKI}{REFS_BLOCK}")),
        ],
    );
    s.open(REFS);
    s.open(SHEAF);
    let heading = range_of(SHEAF_TEXT, "## Gluing");
    assert_eq!(heading, range(4, 0, 4, 9));
    let edit = s.rename(SHEAF, (4, 4), "Descent");
    let ops = edit["documentChanges"].as_array().unwrap();
    assert_eq!(
        ops.last().unwrap(),
        &json!({"textDocument": {"uri": s.uri(SHEAF), "version": null},
                "edits": [{"range": heading, "newText": "## Descent"}]})
    );
    let (edits, res_ops) = edit_triples(&s, &edit);
    assert!(res_ops.is_empty());
    assert_eq!(
        edits,
        sort_triples(vec![
            triple(SHEAF, heading.clone(), "## Descent"),
            triple(
                REFS,
                range_of(REFS_WIKI, "[[Cosheaf#Gluing]]"),
                "[[Cosheaf#Descent]]"
            ),
            triple(
                REFS,
                range_of(REFS_WIKI, "[[Cosheaf#Gluing|glue]]"),
                "[[Cosheaf#Descent|glue]]"
            ),
        ])
    );

    s.apply_edit(&edit).unwrap();
    let sheaf = SHEAF_TEXT.replace("## Gluing", "## Descent");
    let refs_new = format!("{REFS_WIKI}{REFS_BLOCK}").replace("#Gluing", "#Descent");
    assert_eq!(s.vault.read(SHEAF), sheaf);
    assert_eq!(s.vault.read(REFS), refs_new);
    assert_eq!(
        refs(&mut s, SHEAF, (4, 4)),
        sort_locs(vec![
            loc(REFS, range_of(&refs_new, "[[Cosheaf#Descent]]")),
            loc(REFS, range_of(&refs_new, "[[Cosheaf#Descent|glue]]")),
        ])
    );
    assert_eq!(
        def(&mut s, REFS, inside(&refs_new, "[[Cosheaf#Descent|glue]]")),
        vec![loc(SHEAF, range(4, 0, 4, 10))]
    );
    s.wait_diagnostics(REFS, "nothing unresolved", |d| d.is_empty());
    let t = tokens(&mut s, REFS);
    assert_eq!(t.len(), 5);
    assert!(t.iter().all(|t| t[3] == 0), "{t:?}");
}

/// Markdown links to a heading are renamed too: `[gluing](Cosheaf#Gluing)` →
/// `[gluing](Cosheaf#Descent)`. Main leaves them alone (they then become
/// unresolved).
#[test]
fn bug_rename_heading_updates_markdown_links() {
    let refs_text = format!("{REFS_WIKI}{REFS_MD}");
    let mut s = start_notes(
        "pe_h9_md",
        None,
        true,
        &[(SHEAF, SHEAF_TEXT), (REFS, &refs_text)],
    );
    s.open(REFS);
    let edit = s.rename(SHEAF, (4, 4), "Descent");
    s.apply_edit(&edit).unwrap();
    assert_eq!(s.vault.read(REFS), refs_text.replace("#Gluing", "#Descent"));
    s.wait_diagnostics(REFS, "nothing unresolved", |d| d.is_empty());
}

// ---------------------------------------------------------------------------
// H10: rename a tag
// ---------------------------------------------------------------------------

const TAGS_A: &str = "Tags A.md";
const TAGS_A_TEXT: &str = "# Tags A\n\nStatus #draft and #draft/ideas here.\n";
const TAGS_B: &str = "Tags B.md";
const TAGS_B_TEXT: &str = "# Tags B\n\n- [ ] #draft/ideas/late item\n- #draft\n";

/// Rename `#draft` to `wip` from a tag occurrence: every `#draft` and every
/// subtag in both notes is rewritten (`#wip`, `#wip/ideas`,
/// `#wip/ideas/late`), nothing else. Applied: notes on disk exactly, the old
/// tag has no references, references to `#wip` list all five.
#[test]
fn h10_rename_tag_with_subtags() {
    let mut s = start_notes(
        "pe_h10",
        None,
        true,
        &[(TAGS_A, TAGS_A_TEXT), (TAGS_B, TAGS_B_TEXT)],
    );
    s.open(TAGS_A);
    s.open(TAGS_B);
    let edit = s.rename(TAGS_A, inside(TAGS_A_TEXT, "#draft "), "wip");
    let (edits, ops) = edit_triples(&s, &edit);
    assert!(ops.is_empty());
    let a = |n: &str, i: usize| range_of_nth(TAGS_A_TEXT, n, i);
    let b = |n: &str| range_of(TAGS_B_TEXT, n);
    assert_eq!(
        edits,
        sort_triples(vec![
            triple(TAGS_A, a("#draft", 0), "#wip"),
            triple(TAGS_A, a("#draft/ideas", 0), "#wip/ideas"),
            triple(TAGS_B, b("#draft/ideas/late"), "#wip/ideas/late"),
            triple(TAGS_B, range_of_nth(TAGS_B_TEXT, "#draft", 1), "#wip"),
        ])
    );
    s.apply_edit(&edit).unwrap();
    let a_new = TAGS_A_TEXT.replace("#draft", "#wip");
    let b_new = TAGS_B_TEXT.replace("#draft", "#wip");
    assert_eq!(s.vault.read(TAGS_A), a_new);
    assert_eq!(s.vault.read(TAGS_B), b_new);
    assert_eq!(a_new, "# Tags A\n\nStatus #wip and #wip/ideas here.\n");
    assert_eq!(
        refs(&mut s, TAGS_A, inside(&a_new, "#wip ")),
        sort_locs(vec![
            loc(TAGS_A, range_of_nth(&a_new, "#wip", 0)),
            loc(TAGS_A, range_of(&a_new, "#wip/ideas")),
            loc(TAGS_B, range_of(&b_new, "#wip/ideas/late")),
            loc(TAGS_B, range_of_nth(&b_new, "#wip", 1)),
        ])
    );
    assert!(occurrences(&s, &["#draft"]).is_empty());
}

/// A tag in YAML frontmatter is renamed in YAML form (`tags: [wip]`), not
/// with a `#` inserted into the list.
#[test]
fn bug_rename_tag_keeps_frontmatter_form() {
    let fm = "---\ntags: [draft]\n---\n# Front\n\nBody #draft\n";
    let mut s = start_notes("pe_h10_fm", None, true, &[("Front.md", fm)]);
    s.open("Front.md");
    let edit = s.rename("Front.md", inside(fm, "#draft"), "wip");
    s.apply_edit(&edit).unwrap();
    assert_eq!(
        s.vault.read("Front.md"),
        "---\ntags: [wip]\n---\n# Front\n\nBody #wip\n"
    );
}

// ---------------------------------------------------------------------------
// Code action bugs
// ---------------------------------------------------------------------------

/// The Append Heading edit range runs from line len+1 to line len (start
/// after end); a spec-strict editor refuses it.
#[test]
fn bug_append_heading_range_is_not_inverted() {
    let text = "# Plan\n\nThen [[Basis#Dimension]] and [[Kan lift#Intro]].\n";
    let mut s = start_notes(
        "pe_h2_strict",
        None,
        true,
        &[(PLAN, text), (BASIS, BASIS_TEXT)],
    );
    s.open(PLAN);
    for needle in ["[[Basis#Dimension]]", "[[Kan lift#Intro]]"] {
        let acts = link_fix_actions(&mut s, PLAN, inside(text, needle));
        s.apply_action(&acts[0])
            .unwrap_or_else(|e| panic!("{needle}: editor refused the edit: {e}"));
    }
    assert_eq!(s.vault.read(BASIS), format!("{BASIS_TEXT}\n\n# Dimension"));
    assert_eq!(s.vault.read("Kan lift.md"), "# Intro");
}

/// Append Heading for a heading of an existing note in a subfolder
/// (`[[Pullback#Fibre squares]]`, the note is Limits/Pullback.md and the
/// short link resolves to it) must append to Limits/Pullback.md. Main
/// creates a new root `Pullback.md` holding only the heading.
#[test]
fn bug_append_heading_to_note_in_subfolder() {
    let text = "# Plan\n\nSee [[Pullback]] and [[Pullback#Fibre squares]].\n";
    let mut s = start_notes("pe_h2_sub", None, true, &[(PLAN, text)]);
    s.open(PLAN);
    let pullback = s.vault.read("Limits/Pullback.md");
    assert_eq!(
        def(&mut s, PLAN, inside(text, "[[Pullback]]")),
        vec![loc("Limits/Pullback.md", range(0, 0, 0, 1))]
    );
    let acts = link_fix_actions(&mut s, PLAN, inside(text, "[[Pullback#Fibre"));
    assert_eq!(acts.len(), 1, "{acts:#?}");
    assert_eq!(
        action_edit(&acts[0])["documentChanges"][0]["uri"],
        json!(s.uri("Limits/Pullback.md"))
    );
    s.apply_edit(&normalise_ranges(&action_edit(&acts[0])))
        .unwrap();
    assert!(!s.vault.path("Pullback.md").exists());
    assert_eq!(
        s.vault.read("Limits/Pullback.md"),
        format!("{pullback}\n\n# Fibre squares")
    );
}

/// With `new_file_folder_path = "Inbox"`, Append Heading for an existing
/// root note (`[[Basis#Dimension]]`) must still append to Basis.md; main
/// creates `Inbox/Basis.md` instead.
#[test]
fn bug_append_heading_existing_note_with_new_file_folder() {
    let text = "# Plan\n\nThen [[Basis#Dimension]].\n";
    let mut s = start_notes(
        "pe_h4_existing",
        Some("new_file_folder_path = \"Inbox\"\n"),
        true,
        &[(PLAN, text), (BASIS, BASIS_TEXT)],
    );
    s.open(PLAN);
    let acts = link_fix_actions(&mut s, PLAN, inside(text, "[[Basis#Dimension]]"));
    assert_eq!(acts.len(), 1, "{acts:#?}");
    assert_eq!(
        action_edit(&acts[0])["documentChanges"][0]["uri"],
        json!(s.uri(BASIS))
    );
    s.apply_edit(&normalise_ranges(&action_edit(&acts[0])))
        .unwrap();
    assert!(!s.vault.path("Inbox/Basis.md").exists());
    assert_eq!(s.vault.read(BASIS), format!("{BASIS_TEXT}\n\n# Dimension"));
}

/// Create File for a dotted name keeps the whole name.
#[test]
fn bug_create_file_keeps_dotted_name() {
    let text = "# Plan\n\nDo [[Mac Lane 3.4 exercises]].\n";
    let mut s = start_notes("pe_h1_dots", None, true, &[(PLAN, text)]);
    s.open(PLAN);
    let acts = link_fix_actions(&mut s, PLAN, inside(text, "[[Mac Lane"));
    assert_eq!(
        acts,
        vec![create_file_action(&s, "Mac Lane 3.4 exercises.md")]
    );
    s.apply_action(&acts[0]).unwrap();
    s.wait_diagnostics(PLAN, "cleared", |d| d.is_empty());
}
