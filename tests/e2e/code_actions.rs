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
    let vault = TempVault::new(name);
    vault.write(SCRATCH, SCRATCH_TEXT);
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    let mut s = Server::spawn(vault, Options::default());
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

fn create_file_action(s: &Server, rel: &str) -> Value {
    json!({
        "title": format!("Create File: {rel:?}"),
        "edit": {"documentChanges": [{"kind": "create", "uri": s.uri(rel)}]},
    })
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
    s.apply_edit(&expected["edit"]).unwrap();
    assert_eq!(s.vault.read("Kan lift.md"), "");

    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("Kan lift.md", range(0, 0, 0, 1))]
    );
    assert!(s.code_actions(SCRATCH, (2, 5)).is_empty());

    // #491 (feature request): the action carries no command and the server
    // does not ask the editor to open the new note.
    assert!(expected.get("command").is_none());
    assert!(s.show_documents().is_empty());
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
    s.apply_edit(&acts[0]["edit"]).unwrap();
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
    s.apply_edit(&daily[0]["edit"]).unwrap();
    s.apply_edit(&note[0]["edit"]).unwrap();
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
    // Rope line count of Functor.md (ropey counts the empty line after the final newline).
    let n = functor.matches('\n').count() as u32 + 1;
    assert_eq!(n, 35);
    let uri = s.uri("Functor.md");
    assert_eq!(
        act["edit"],
        json!({"documentChanges": [
            {"kind": "create", "uri": uri, "options": {"ignoreIfExists": true, "overwrite": false}},
            {"textDocument": {"uri": uri, "version": null}, "edits": [
                {"newText": "\n\n# Fibred functors", "range": range(n + 1, 0, n, 0)}
            ]},
        ]})
    );

    s.apply_edit(&normalise_ranges(&act["edit"])).unwrap();
    let expected = format!("{functor}\n\n# Fibred functors");
    assert_eq!(s.vault.read("Functor.md"), expected);

    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 12)),
        vec![loc("Functor.md", range_of(&expected, "# Fibred functors"))]
    );
    assert!(s.code_actions(SCRATCH, (2, 10)).is_empty());
}

/// Append Heading for a note that does not exist yet creates it with the heading.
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
    let edits = &acts[0]["edit"]["documentChanges"][1]["edits"];
    assert_eq!(
        edits,
        &json!([{"newText": "# Intro", "range": range(1, 0, 0, 0)}])
    );
    s.apply_edit(&normalise_ranges(&acts[0]["edit"])).unwrap();
    assert_eq!(s.vault.read("Kan lift.md"), "# Intro");
    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
    assert_eq!(
        def(&mut s, SCRATCH, (2, 12)),
        vec![loc("Kan lift.md", range(0, 0, 0, 7))]
    );
}

// ---------------------------------------------------------------------------
// Known bugs (ignored)
// ---------------------------------------------------------------------------

/// The edit's range starts on line `len+1` and ends on line `len`; a strict
/// client (the harness rejects inverted ranges, as the LSP spec requires)
/// refuses the edit.
#[test]
#[ignore = "BUG: Append Heading code action edit has an inverted range (start line len+1 > end line len)"]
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
#[ignore = "BUG: Create File truncates dotted names: [[Mac Lane 3.4 exercises]] creates 'Mac Lane 3.md'; #540"]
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
    s.apply_edit(&acts[0]["edit"]).unwrap();
    s.wait_diagnostics(SCRATCH, "diagnostic cleared", |d| d.is_empty());
}

/// A file-system event makes the server rebuild the vault from disk, dropping
/// the unsaved contents of open buffers: after Create File on an unsaved note
/// the server no longer knows the link that was just typed.
#[test]
#[ignore = "BUG: didChangeWatchedFiles rebuilds the vault from disk and drops unsaved open-buffer contents (link typed but not saved no longer resolves/exists for the server)"]
fn bug_rebuild_after_create_file_keeps_unsaved_buffer() {
    let mut s = start("ca_unsaved");
    let link = "[[Kan lift]]";
    type_link(&mut s, link); // not saved
    wait_unresolved(&s, link);
    let acts = s.code_actions(SCRATCH, (2, 5));
    s.apply_edit(&acts[0]["edit"]).unwrap();
    assert_eq!(
        def(&mut s, SCRATCH, (2, 4)),
        vec![loc("Kan lift.md", range(0, 0, 0, 1))]
    );
}
