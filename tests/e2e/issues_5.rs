//! Repro tests for reported issues/PRs 361..450 (chunk 5). Each test reproduces
//! the scenario of one report with ad-hoc notes written into a copy of the
//! small `flat` fixture vault. Tests that fail on main are `#[ignore]`d with
//! the cause, per the suite convention (see README.md).

#![allow(dead_code)]

use crate::harness::*;
use serde_json::{json, Value};

/// Server on a copy of the `flat` vault plus the given notes.
fn vault_with(name: &str, notes: &[(&str, &str)]) -> Server {
    let vault = TempVault::from_fixture("flat", name);
    for (rel, text) in notes {
        vault.write(rel, text);
    }
    Server::spawn(vault, Options::default())
}

/// `pos_of(text, needle)` moved right by `k` chars.
fn inside(text: &str, needle: &str, k: u32) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + k)
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

/// Definition target of a whole file.
fn file(rel: &str) -> Vec<(String, Value)> {
    vec![loc(rel, range(0, 0, 0, 1))]
}

/// Is `needle` a (char) subsequence of `hay`? This is the loosest filter an
/// editor applies between the typed text and an item's filterText.
fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// All TextEdits of a WorkspaceEdit that target `rel`.
fn text_edits_for(s: &Server, edit: &Value, rel: &str) -> Vec<Value> {
    let uri = s.uri(rel);
    let mut out = vec![];
    if let Some(ops) = edit["documentChanges"].as_array() {
        for op in ops {
            if op["textDocument"]["uri"] == json!(uri) {
                out.extend(op["edits"].as_array().cloned().unwrap_or_default());
            }
        }
    }
    if let Some(edits) = edit["changes"][uri.as_str()].as_array() {
        out.extend(edits.iter().cloned());
    }
    out
}

// ---------------------------------------------------------------------------
// #325 / PR #378
// ---------------------------------------------------------------------------

/// #325 "link completion does not work when linking to a specific section in a
/// file if the file name includes the .md extension" (fixed by PR #378).
/// Typing `[Section2](Section.md#Head` lists `Section#Header2`; its filterText
/// matches what was typed (so the editor keeps it) and accepting it gives a
/// link that resolves to `## Header2`.
#[test]
fn issue_325_md_link_heading_completion_with_md_extension() {
    let section = "# Section\n\n## Header2\n\nBody.\n";
    let line = "[Section2](Section.md#Head";
    let text = format!("{line}\n");
    let mut s = vault_with("i325", &[("Section.md", section), ("Linker.md", "")]);
    s.open_with("Linker.md", &text);
    let cursor = (0, line.chars().count() as u32);
    let items = s.completion("Linker.md", cursor);
    let item = find_item(&items, "Section#Header2");

    let start = item["textEdit"]["range"]["start"]["character"]
        .as_u64()
        .unwrap() as usize;
    let typed: String = line
        .chars()
        .skip(start)
        .take(cursor.1 as usize - start)
        .collect();
    let filter = item["filterText"]
        .as_str()
        .or(item["label"].as_str())
        .unwrap();
    assert!(
        is_subsequence(&typed, filter),
        "editor would drop the item: typed {typed:?} vs filterText {filter:?}"
    );

    let applied = apply_completion(&text, item, cursor);
    assert!(
        applied == "[Section2](Section#Header2)\n" || applied == "[Section2](Section.md#Header2)\n",
        "accepted completion gave {applied:?}"
    );
    s.change("Linker.md", &applied);
    assert_eq!(
        def(&mut s, "Linker.md", (0, 12)),
        vec![loc("Section.md", range_of(section, "## Header2"))]
    );
}

// ---------------------------------------------------------------------------
// #331 / PRs #372, #400
// ---------------------------------------------------------------------------

/// #331 "file renaming breaks URI links" (PRs #372, #400). Renaming
/// `🌀 General/Lorem Ipsum.md` to "Hello World" must rewrite
/// `[Lorem Ipsum](./%F0%9F%8C%80%20General/Lorem%20Ipsum.md)` to
/// `[Lorem Ipsum](./%F0%9F%8C%80%20General/Hello%20World.md)`: same display
/// text, directory and percent-encoding kept, `.md` kept. Main writes
/// `[|Lorem Ipsum](Hello World)`.
#[test]
#[ignore = "BUG: file rename rewrites markdown links as `[|display](new name)`: drops the directory, percent-encoding and .md (src/rename.rs MDFileLink arm); #331"]
fn issue_331_rename_keeps_url_encoded_markdown_link_path() {
    let target_rel = "🌀 General/Lorem Ipsum.md";
    let target = "# Lorem Ipsum\n\nSome text.\n";
    let index = "See [Lorem Ipsum](./%F0%9F%8C%80%20General/Lorem%20Ipsum.md).\n";
    let mut s = vault_with("i331", &[(target_rel, target), ("Index.md", index)]);
    s.open("Index.md");
    // Precondition: the link resolves before the rename.
    assert_eq!(
        def(&mut s, "Index.md", inside(index, "[Lorem Ipsum]", 2)),
        file(target_rel)
    );

    let edit = s.rename(target_rel, (1, 0), "Hello World");
    assert!(!edit.is_null(), "no rename edit");
    let new_texts: Vec<String> = text_edits_for(&s, &edit, "Index.md")
        .iter()
        .map(|e| e["newText"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        new_texts,
        vec!["[Lorem Ipsum](./%F0%9F%8C%80%20General/Hello%20World.md)".to_string()],
        "markdown link rewritten by the file rename"
    );
}

// ---------------------------------------------------------------------------
// #292 / PR #405
// ---------------------------------------------------------------------------

/// #292 "Wikilinks to files containing dots not recognized", scenario of PR
/// #405: a note `meeting.log.md` linked as `[[meeting.log]]`. The suffix looks
/// like a file extension, but no `meeting.log` attachment exists, so (as in
/// Obsidian) the link resolves to the note. Main drops the link entirely
/// because `log` is on the non-markdown extension blocklist.
#[test]
#[ignore = "BUG: has_non_markdown_extension drops [[name.log]] (and .js, .json, .py, ...) before resolution, so dotted notes like meeting.log.md are unreachable; #292"]
fn issue_292_dotted_note_named_like_code_extension_resolves() {
    let main = "Notes: [[meeting.log]] from Monday.\n";
    let mut s = vault_with(
        "i292",
        &[
            ("meeting.log.md", "# Meeting log\n\nMinutes.\n"),
            ("Main.md", main),
        ],
    );
    s.open("Main.md");
    assert_eq!(
        def(&mut s, "Main.md", inside(main, "[[meeting.log]]", 3)),
        file("meeting.log.md"),
        "[[meeting.log]] should resolve to meeting.log.md"
    );
}

// ---------------------------------------------------------------------------
// #412 / PR #414 (and PR #609 scenarios)
// ---------------------------------------------------------------------------

/// #412 "unresolved reference when linking to header" with the reporter's
/// exact note: `[...](#Foofoo-Barbar)` to `## Foofoo Barbar` in the same file
/// resolves and gives no Unresolved Reference.
#[test]
fn issue_412_dash_slug_link_to_multi_word_heading_resolves() {
    let rel = "Headers.md";
    let text = "# Hahaha\n\n## Foofoo Barbar\n\n### Random\n\n[this is where the unresolved reference is](#Foofoo-Barbar)\n";
    let mut s = vault_with("i412", &[(rel, text)]);
    s.open(rel);
    let diags = s.wait_diagnostics(rel, "first publication", |_| true);
    assert_eq!(diags, Vec::<Value>::new());
    assert_eq!(
        def(&mut s, rel, inside(text, "[this is", 2)),
        vec![loc(rel, range_of(text, "## Foofoo Barbar"))]
    );
}

/// #412 variant reported in PR #609: percent-encoded heading links
/// `[a](#Local%20Heading)` and `[b](note.md#Some%20Heading)` (the form
/// Obsidian writes for markdown links) resolve to their headings. Main only
/// percent-decodes the file part, so the heading part `Local%20Heading` never
/// matches.
#[test]
#[ignore = "BUG: the heading part of markdown links is not percent-decoded (generic_link_constructor decodes only the file path): [x](#Some%20Heading) is unresolved; #412"]
fn issue_412_percent_encoded_heading_links_resolve() {
    let note = "# Note\n\n## Some Heading\n\nBody.\n";
    let rel = "Links.md";
    let text = "## Local Heading\n\n- [a](#Local%20Heading)\n- [b](note.md#Some%20Heading)\n";
    let mut s = vault_with("i412_pct", &[("note.md", note), (rel, text)]);
    s.open(rel);
    let mut failures = vec![];
    for (needle, expected) in [
        (
            "[a](#Local%20Heading)",
            vec![loc(rel, range_of(text, "## Local Heading"))],
        ),
        (
            "[b](note.md#Some%20Heading)",
            vec![loc("note.md", range_of(note, "## Some Heading"))],
        ),
    ] {
        let got = def(&mut s, rel, inside(text, needle, 1));
        if got != expected {
            failures.push(format!("{needle}: definition {got:?}, want {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ---------------------------------------------------------------------------
// #418 (PR #609 scenarios)
// ---------------------------------------------------------------------------

/// #418 "support obsidian like custom name syntax for wikilinks", variants
/// reported in PR #609: `[[note|Custom]]`, `[[note | Custom]]` (spaces around
/// the pipe) and `[[ note ]]` (padded target) all link to `note.md`, as in
/// Obsidian, which trims the link target. Main keeps the spaces in the target
/// (`note `, ` note `), so only the first resolves.
#[test]
#[ignore = "BUG: wikilink targets are not trimmed: [[note | Custom]] and [[ note ]] look up 'note ' / ' note ' and are unresolved; #418"]
fn issue_418_wikilink_display_text_with_spaces_resolves() {
    let rel = "Wiki.md";
    let text = "- [[note|Custom]]\n- [[note | Custom]]\n- [[ note ]]\n";
    let mut s = vault_with("i418", &[("note.md", "# Note\n\nBody.\n"), (rel, text)]);
    s.open(rel);
    let mut failures = vec![];
    for needle in ["[[note|Custom]]", "[[note | Custom]]", "[[ note ]]"] {
        let got = def(&mut s, rel, inside(text, needle, 4));
        if got != file("note.md") {
            failures.push(format!("{needle}: definition {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ---------------------------------------------------------------------------
// #419
// ---------------------------------------------------------------------------

/// #419 "Unresolved Reference diagnostic persists after code-action file
/// creation": Create File on `[[nonexistent-note]]`, the editor creates the
/// file and the link should resolve without an LSP restart. With a client
/// that does send didChangeWatchedFiles this works
/// (`code_actions::create_file_for_unresolved_link`). This is the path
/// without file-watcher events (Neovim, like the reporter's, often has none):
/// the client creates the file and sends `workspace/didCreateFiles`, which
/// the server advertises in `workspace.fileOperations.didCreate`. Then the
/// user saves/edits the buffer. The link must resolve. Main has no
/// didCreateFiles handler, so the new file stays unknown.
#[test]
#[ignore = "BUG: server advertises workspace.fileOperations.didCreate but has no did_create_files handler; without a file-watcher event the created note stays unknown and the link unresolved; #419"]
fn issue_419_created_file_resolves_after_did_create_files() {
    let rel = "Scratch.md";
    let text = "Plan for today.\n\n[[nonexistent-note]]\n";
    let mut s = vault_with("i419", &[(rel, text)]);
    s.open(rel);
    let d = s.wait_diagnostics(rel, "the unresolved link", |d| d.len() == 1);
    assert_eq!(d[0]["message"], json!("Unresolved Reference"));

    let actions = s.code_actions(rel, (2, 4));
    let create = actions
        .iter()
        .find(|a| {
            a["title"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Create File")
        })
        .unwrap_or_else(|| panic!("no Create File action in {actions:?}"));
    let new_rel = "nonexistent-note.md";
    assert_eq!(
        create["edit"]["documentChanges"],
        json!([{"kind": "create", "uri": s.uri(new_rel)}])
    );

    // The editor applies the create (no file-watcher event) and notifies the
    // server through the advertised file operation.
    s.vault.write(new_rel, "");
    s.notify(
        "workspace/didCreateFiles",
        json!({"files": [{"uri": s.uri(new_rel)}]}),
    );
    // The user keeps editing / saves the source note.
    s.change(rel, text);
    assert_eq!(
        def(&mut s, rel, (2, 4)),
        file(new_rel),
        "link to the created note still unresolved"
    );
}
