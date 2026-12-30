//! Interactive code-action tests: type an unresolved link one keystroke at a
//! time (asking for code actions after each), then request the actions at the
//! cursor inside it, apply the returned edit as an editor would and check the
//! files on disk and the server's updated state (diagnostics, definition).

use crate::harness::*;
use serde_json::{json, Value};

const SCRATCH: &str = "Scratch.md";
const SCRATCH_TEXT: &str = "Study plan for the week.\n\n\n";

fn start(name: &str) -> Server {
    start_with(name, None)
}

fn start_with(name: &str, config: Option<&str>) -> Server {
    start_opts(name, config, Options::default())
}

fn start_opts(name: &str, config: Option<&str>, opts: Options) -> Server {
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    let mut s = Server::spawn(vault, opts);
    s.open(SCRATCH);
    s
}

/// Type `link` on line 2 of the scratch note, requesting code actions at the
/// cursor after every keystroke. Returns the actions per keystroke.
fn type_link(s: &mut Server, link: &str) -> Vec<Vec<Value>> {
    let mut per_key = vec![];
    s.type_text(SCRATCH, (2, 0), link, |srv, _text, cursor| {
        per_key.push(srv.code_actions(SCRATCH, cursor));
    });
    assert_eq!(
        s.text(SCRATCH),
        format!("Study plan for the week.\n\n{link}\n")
    );
    per_key
}

/// Only the completed link (after its final `]`) gets actions.
fn assert_only_complete_link_has_actions(per_key: &[Vec<Value>]) {
    let (last, partial) = per_key.split_last().unwrap();
    for (i, acts) in partial.iter().enumerate() {
        assert!(
            acts.is_empty(),
            "keystroke {i}: unexpected actions {acts:?}"
        );
    }
    assert!(!last.is_empty(), "no action once the link is complete");
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

/// The edit that creates `rel`.
fn create_edit(s: &Server, rel: &str) -> Value {
    json!({"documentChanges": [{"kind": "create", "uri": s.uri(rel)}]})
}

/// The Create File action with `open_created_notes` on (the default, #491): a
/// command-only action. Running `moxide.openNote` makes the server apply the
/// edit (`workspace/applyEdit`) and then open the note (`window/showDocument`);
/// a command-only action is one every editor runs (Zed skips the command of an
/// action that also has an edit).
fn create_file_action(s: &Server, rel: &str) -> Value {
    json!({
        "title": format!("Create File: {rel:?}"),
        "command": {
            "title": "Open created note",
            "command": "moxide.openNote",
            "arguments": [s.uri(rel), create_edit(s, rel)],
        },
    })
}

/// The `window/showDocument` request that opens `rel`.
fn show_document(s: &Server, rel: &str) -> Value {
    json!({"uri": s.uri(rel), "external": false, "takeFocus": true})
}

/// Wait until the scratch note shows exactly one unresolved diagnostic for
/// `link` on line 2 (proves the server state before the fix is applied).
fn wait_unresolved(s: &Server, link: &str) {
    let diags = s.wait_diagnostics(SCRATCH, "the unresolved link", |d| d.len() == 1);
    assert_eq!(
        diags[0]["range"],
        range(2, 0, 2, link.chars().count() as u32)
    );
    assert_eq!(diags[0]["message"], json!("Unresolved Reference"));
    assert_eq!(diags[0]["severity"], json!(3));
    assert_eq!(diags[0]["source"], json!("markdown-oxide"));
}

/// LSP forbids start > end; swap them so the edit can be applied.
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

/// Create File for `[[Kan lift]]`: offered only once the link is complete and
/// only at a cursor inside it; applying creates the note, clears the
/// diagnostic and makes the link resolve.
#[test]
fn create_file_for_unresolved_link() {
    let mut s = start("ca_create");
    let link = "[[Kan lift]]";
    let per_key = type_link(&mut s, link);
    assert_only_complete_link_has_actions(&per_key);
    s.save(SCRATCH);
    wait_unresolved(&s, link);

    let expected = create_file_action(&s, "Kan lift.md");
    assert_eq!(per_key.last().unwrap(), &vec![expected.clone()]); // cursor right after `]]`
    for pos in [(2, 0), (2, 5), (2, 12)] {
        assert_eq!(
            s.code_actions(SCRATCH, pos),
            vec![expected.clone()],
            "at {pos:?}"
        );
    }
    for pos in [(0, 3), (1, 0), (2, 13)] {
        assert!(s.code_actions(SCRATCH, pos).is_empty(), "at {pos:?}");
    }

    assert!(!s.vault.path("Kan lift.md").exists());
    assert!(s.show_documents().is_empty());
    // #491: the server creates the note through the editor, then opens it.
    s.apply_action(&expected).unwrap();
    assert_eq!(s.applied_edits(), vec![create_edit(&s, "Kan lift.md")]);
    assert_eq!(s.vault.read("Kan lift.md"), "");
    assert_eq!(s.show_documents(), vec![show_document(&s, "Kan lift.md")]);

    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("Kan lift.md", range(0, 0, 0, 1))]
    );
    assert!(s.code_actions(SCRATCH, (2, 5)).is_empty());
}

/// #491: `open_created_notes = false` gives the plain edit-only action (the
/// behaviour before #491): the note is created, nothing asks to open it.
#[test]
fn create_file_without_opening_when_disabled() {
    let mut s = start_with("ca_open_off", Some("open_created_notes = false\n"));
    s.change(SCRATCH, "Study plan for the week.\n\n[[Kan lift]]\n");
    let acts = s.code_actions(SCRATCH, (2, 5));
    assert_eq!(
        acts,
        vec![
            json!({"title": "Create File: \"Kan lift.md\"", "edit": create_edit(&s, "Kan lift.md")})
        ]
    );
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(s.vault.read("Kan lift.md"), "");
    assert!(s.applied_edits().is_empty());
    assert!(s.show_documents().is_empty());
}

/// #491: if the editor refuses the server's edit, the note is not opened.
#[test]
fn create_file_not_opened_when_editor_refuses_edit() {
    let mut s = start("ca_open_refused");
    s.change(SCRATCH, "Study plan for the week.\n\n[[Kan lift]]\n");
    let acts = s.code_actions(SCRATCH, (2, 5));
    assert_eq!(acts, vec![create_file_action(&s, "Kan lift.md")]);
    // The note appears on disk before the edit arrives, so the editor
    // (like VS Code for a create without ignoreIfExists) refuses it.
    s.vault.write("Kan lift.md", "already here");
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(s.applied_edits(), vec![create_edit(&s, "Kan lift.md")]);
    assert_eq!(s.vault.read("Kan lift.md"), "already here");
    assert!(s.show_documents().is_empty());
}

/// #491: a client without `window.showDocument` support gets the edit-only
/// action even with the option on, so it keeps the old create-only behaviour.
#[test]
fn create_file_without_show_document_support() {
    let mut s = start_opts(
        "ca_open_unsupported",
        Some("open_created_notes = true\n"),
        Options {
            show_document: false,
            ..Options::default()
        },
    );
    s.change(SCRATCH, "Study plan for the week.\n\n[[Kan lift]]\n");
    let acts = s.code_actions(SCRATCH, (2, 5));
    assert_eq!(
        acts,
        vec![
            json!({"title": "Create File: \"Kan lift.md\"", "edit": create_edit(&s, "Kan lift.md")})
        ]
    );
}

/// Nothing is offered for resolved links (file, heading, block), for
/// unresolved block links, or with the cursor outside any link.
#[test]
fn no_action_on_resolved_links_or_outside_links() {
    let mut s = start("ca_none");
    for link in [
        "[[Functor]]",
        "[[Functor#Definition]]",
        "[[Functor#^flaws]]",
        "[[Limits/Pullback]]",
        "[[Functor#^nope]]",
    ] {
        s.change(SCRATCH, SCRATCH_TEXT);
        let per_key = type_link(&mut s, link);
        for (i, acts) in per_key.iter().enumerate() {
            assert!(acts.is_empty(), "{link} keystroke {i}: {acts:?}");
        }
        assert!(s.code_actions(SCRATCH, (2, 4)).is_empty(), "{link}");
    }
    // An unresolved link elsewhere in the note: nothing outside it.
    s.change(
        SCRATCH,
        "Study plan for the week.\n\nRead [[Kan lift]] later.\n",
    );
    assert!(s.code_actions(SCRATCH, (2, 2)).is_empty());
    assert!(s.code_actions(SCRATCH, (2, 20)).is_empty());
    assert!(s.code_actions(SCRATCH, (0, 3)).is_empty());
    assert_eq!(s.code_actions(SCRATCH, (2, 9)).len(), 1);
}

/// A daily-note-formatted link is created in the daily notes folder (the vault
/// root by default).
#[test]
fn create_daily_note_for_date_link() {
    let mut s = start("ca_daily");
    let link = "[[2025-04-20]]";
    let per_key = type_link(&mut s, link);
    assert_only_complete_link_has_actions(&per_key);
    s.save(SCRATCH);
    wait_unresolved(&s, link);
    let acts = s.code_actions(SCRATCH, (2, 6));
    assert_eq!(acts, vec![create_file_action(&s, "2025-04-20.md")]);
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(s.show_documents(), vec![show_document(&s, "2025-04-20.md")]);
    assert_eq!(s.vault.read("2025-04-20.md"), "");
    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("2025-04-20.md", range(0, 0, 0, 1))]
    );
}

/// With `daily_notes_folder` / `new_file_folder_path` configured, dates go to
/// the daily folder and other notes to the new-file folder.
#[test]
fn create_file_respects_configured_folders() {
    let mut s = start_with(
        "ca_folders",
        Some("daily_notes_folder = \"Daily\"\nnew_file_folder_path = \"Inbox\"\n"),
    );
    s.change(
        SCRATCH,
        "Study plan for the week.\n\n[[2025-04-20]] and [[Kan lift]]\n",
    );
    s.save(SCRATCH);
    let daily = s.code_actions(SCRATCH, (2, 3));
    assert_eq!(daily, vec![create_file_action(&s, "Daily/2025-04-20.md")]);
    let note = s.code_actions(SCRATCH, (2, 22));
    assert_eq!(note, vec![create_file_action(&s, "Inbox/Kan lift.md")]);
    s.apply_action(&daily[0]).unwrap();
    s.apply_action(&note[0]).unwrap();
    assert_eq!(
        s.show_documents(),
        vec![
            show_document(&s, "Daily/2025-04-20.md"),
            show_document(&s, "Inbox/Kan lift.md"),
        ]
    );
    assert_eq!(s.vault.read("Daily/2025-04-20.md"), "");
    assert_eq!(s.vault.read("Inbox/Kan lift.md"), "");
    s.wait_diagnostics(SCRATCH, "diagnostics cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 22)),
        vec![loc("Inbox/Kan lift.md", range(0, 0, 0, 1))]
    );
}

/// Append Heading for `[[Functor#Fibred functors]]`. The edit's range is
/// inverted (see the ignored strict test); applied with normalised ranges it
/// appends the heading to Functor.md and the link resolves.
#[test]
fn append_heading_to_existing_note() {
    let mut s = start("ca_heading");
    let functor = s.vault.read("Functor.md");
    let link = "[[Functor#Fibred functors]]";
    let per_key = type_link(&mut s, link);
    assert_only_complete_link_has_actions(&per_key);
    s.save(SCRATCH);
    wait_unresolved(&s, link);

    let acts = s.code_actions(SCRATCH, (2, 10));
    assert_eq!(acts.len(), 1);
    let act = &acts[0];
    assert_eq!(
        act["title"],
        json!("Append Heading \"Fibred functors\" to file Functor.md, creating it if it doesn't exist")
    );
    // #491: Functor.md exists, so no note is created and nothing is opened.
    assert!(act.get("command").is_none(), "{act}");
    // Rope line count of Functor.md (ropey counts the empty line after the final newline).
    let n = functor.matches('\n').count() as u32 + 1;
    assert_eq!(n, 35);
    // The heading is inserted at the end of the file: an empty range on the
    // last (empty) line, n - 1.
    let uri = s.uri("Functor.md");
    assert_eq!(
        act["edit"],
        json!({"documentChanges": [
            {"kind": "create", "uri": uri, "options": {"ignoreIfExists": true, "overwrite": false}},
            {"textDocument": {"uri": uri, "version": null}, "edits": [
                {"newText": "\n\n# Fibred functors", "range": range(n - 1, 0, n - 1, 0)}
            ]},
        ]})
    );

    s.apply_edit(&normalise_ranges(&act["edit"])).unwrap();
    let expected = format!("{functor}\n\n# Fibred functors");
    assert_eq!(s.vault.read("Functor.md"), expected);
    assert!(s.show_documents().is_empty());

    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 12)),
        vec![loc("Functor.md", range_of(&expected, "# Fibred functors"))]
    );
    assert!(s.code_actions(SCRATCH, (2, 10)).is_empty());
}

/// Append Heading for a note that does not exist yet creates it with the
/// heading and (#491) opens it.
#[test]
fn append_heading_creates_missing_note() {
    let mut s = start("ca_heading_new");
    let link = "[[Kan lift#Intro]]";
    let per_key = type_link(&mut s, link);
    assert_only_complete_link_has_actions(&per_key);
    s.save(SCRATCH);
    wait_unresolved(&s, link);
    let acts = s.code_actions(SCRATCH, (2, 4));
    assert_eq!(acts.len(), 1);
    assert_eq!(
        acts[0]["title"],
        json!("Append Heading \"Intro\" to file Kan lift.md, creating it if it doesn't exist")
    );
    let uri = s.uri("Kan lift.md");
    let edit = json!({"documentChanges": [
        {"kind": "create", "uri": uri, "options": {"ignoreIfExists": true, "overwrite": false}},
        {"textDocument": {"uri": uri, "version": null}, "edits": [
            {"newText": "# Intro", "range": range(0, 0, 0, 0)}
        ]},
    ]});
    assert_eq!(
        acts[0]["command"],
        json!({"title": "Open created note", "command": "moxide.openNote", "arguments": [uri, edit]})
    );
    assert!(acts[0].get("edit").is_none());
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(s.vault.read("Kan lift.md"), "# Intro");
    assert_eq!(s.show_documents(), vec![show_document(&s, "Kan lift.md")]);
    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 12)),
        vec![loc("Kan lift.md", range(0, 0, 0, 7))]
    );
}

// ---------------------------------------------------------------------------
// Table of contents (#528)
// ---------------------------------------------------------------------------

const TOC_NOTE: &str = "Toc demo.md";
const TOC_TEXT: &str = "# Adjunctions\n\nIntro.\n\n## Units\n\n### Example\n\n```sh\n# not a heading\n```\n\n## Counits\n\n### Example\n";

fn toc_action(s: &mut Server, rel: &str, pos: (u32, u32)) -> Option<Value> {
    s.code_actions(rel, pos).into_iter().find(|a| {
        a["title"]
            .as_str()
            .unwrap_or("")
            .contains("table of contents")
    })
}

/// #528: "Insert table of contents" (kind `source`) adds a nested wikilink
/// list between `<!--toc:start-->`/`<!--toc:end-->` before the cursor line,
/// listing duplicate headings and skipping the one in a code block. After a
/// new heading is typed, "Update table of contents" rewrites the block in
/// place from anywhere in the note, the entries resolve to their headings, and
/// a second update changes nothing.
#[test]
fn table_of_contents_insert_and_update() {
    let vault = TempVault::new("ca_toc");
    vault.write(TOC_NOTE, TOC_TEXT);
    let mut s = Server::spawn(vault, Options::default());
    s.open(TOC_NOTE);

    let insert = toc_action(&mut s, TOC_NOTE, (1, 0)).expect("TOC action offered");
    assert_eq!(insert["title"], "Insert table of contents");
    assert_eq!(insert["kind"], "source");
    s.apply_edit(&insert["edit"]).unwrap();
    let toc = "<!--toc:start-->\n- [[#Adjunctions]]\n  - [[#Units]]\n    - [[#Example]]\n  - [[#Counits]]\n    - [[#Example]]\n<!--toc:end-->\n";
    assert_eq!(
        s.text(TOC_NOTE),
        format!("# Adjunctions\n{toc}\nIntro.\n\n## Units\n\n### Example\n\n```sh\n# not a heading\n```\n\n## Counits\n\n### Example\n")
    );
    // `[[#Units]]` (line 3) resolves to the `## Units` heading.
    let text = s.text(TOC_NOTE);
    assert_eq!(
        def(&mut s, TOC_NOTE, (3, 8)),
        vec![loc(TOC_NOTE, range_of(&text, "## Units"))]
    );

    let edited = format!("{text}\n## Examples\n");
    s.change(TOC_NOTE, &edited);
    let last_line = edited.lines().count() as u32 - 1;
    let update = toc_action(&mut s, TOC_NOTE, (last_line, 0)).expect("update offered");
    assert_eq!(update["title"], "Update table of contents");
    s.apply_edit(&update["edit"]).unwrap();
    let updated = s.text(TOC_NOTE);
    assert!(
        updated.contains("    - [[#Example]]\n  - [[#Examples]]\n<!--toc:end-->\n"),
        "{updated}"
    );
    assert_eq!(updated.matches(TOC_START_MARKER).count(), 1);

    let again = toc_action(&mut s, TOC_NOTE, (0, 0)).unwrap();
    s.apply_edit(&again["edit"]).unwrap();
    assert_eq!(s.text(TOC_NOTE), updated);
}

/// A note without headings gets no TOC action.
#[test]
fn table_of_contents_not_offered_without_headings() {
    let mut s = start("ca_toc_none");
    assert!(toc_action(&mut s, SCRATCH, (0, 0)).is_none());
}

const TOC_START_MARKER: &str = "<!--toc:start-->";

// ---------------------------------------------------------------------------
// Known bugs (ignored)
// ---------------------------------------------------------------------------

/// The edit's range starts on line `len+1` and ends on line `len`; a strict
/// client (the harness rejects inverted ranges, as the LSP spec requires)
/// refuses the edit.
#[test]
fn bug_append_heading_edit_range_not_inverted() {
    let mut s = start("ca_heading_strict");
    let functor = s.vault.read("Functor.md");
    type_link(&mut s, "[[Functor#Fibred functors]]");
    s.save(SCRATCH);
    let acts = s.code_actions(SCRATCH, (2, 10));
    s.apply_edit(&acts[0]["edit"])
        .expect("editor refused the edit");
    assert_eq!(
        s.vault.read("Functor.md"),
        format!("{functor}\n\n# Fibred functors")
    );
}

/// `set_extension("md")` replaces everything after the last dot.
#[test]
fn bug_create_file_for_dotted_name() {
    let mut s = start("ca_dotted");
    let link = "[[Mac Lane 3.4 exercises]]";
    type_link(&mut s, link);
    s.save(SCRATCH);
    let acts = s.code_actions(SCRATCH, (2, 5));
    assert_eq!(
        acts,
        vec![create_file_action(&s, "Mac Lane 3.4 exercises.md")]
    );
    s.apply_action(&acts[0]).unwrap();
    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
}

/// A file-system event makes the server rebuild the vault from disk, dropping
/// the unsaved contents of open buffers: after Create File on an unsaved note
/// the server no longer knows the link that was just typed.
#[test]
fn bug_rebuild_after_create_file_keeps_unsaved_buffer() {
    let mut s = start("ca_unsaved");
    let link = "[[Kan lift]]";
    type_link(&mut s, link); // not saved
    wait_unresolved(&s, link);
    let acts = s.code_actions(SCRATCH, (2, 5));
    s.apply_action(&acts[0]).unwrap();
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("Kan lift.md", range(0, 0, 0, 1))]
    );
}
