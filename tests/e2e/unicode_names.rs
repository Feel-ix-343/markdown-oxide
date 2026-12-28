//! Multi-byte note and link names (v0.26.0 char-boundary panic).
//!
//! v0.26.0 checked for a `.md` extension with `name[name.len() - 3..]`, a byte
//! slice that panics ("start byte index N is not a char boundary") when the
//! last three bytes of a name start inside a multi-byte character: `東京a`,
//! `Reise 😀`, `Ärger öé`, `Résumé` + a combining acute. Link completion ran it
//! on the text of every unresolved wikilink in the vault, so one such link made
//! any wikilink completion with a non-empty query panic. The panic unwinds the
//! whole server: that request and every later one go unanswered, and the
//! process exits (code 101) on the next message, so completions vanish. Code
//! actions on unresolved heading links and rename hit the same function, and
//! rename had its own copy of the slice for markdown-link destinations.
//!
//! The vault content here is invented; nothing comes from a real vault.

use crate::harness::*;
use serde_json::{json, Value};

/// Unresolved link names whose last three bytes start mid-character.
const BAD_NAMES: [&str; 4] = ["東京a", "Reise 😀", "Ärger öé", "Résumé\u{301}"];

const TRIP: &str = "Reisenotizen.md";
const SCRATCH: &str = "Scratch.md";

/// A synthetic travel note: multi-byte headings, tags, block ids and links,
/// including unresolved links whose names end in multi-byte characters.
fn trip_note() -> String {
    format!(
        "# Reisenotizen über Käse 🧀\n\n\
         ## Überblick — 東京 und Zürich\n\n\
         Grüße aus Zürich #reise/schweiz #café 🏔️ ^bloc-ü1\n\n\
         - Nächster Halt: [[{}]] und [[{}]]\n\
         - Ärger mit dem Zug: [[{}]]\n\
         - Lebenslauf: [[{}]] (e + U+0301)\n\
         - Gelöst: [[Basil]] 🌿\n",
        BAD_NAMES[0], BAD_NAMES[1], BAD_NAMES[2], BAD_NAMES[3]
    )
}

fn labels(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|i| i["label"].as_str().unwrap_or("").to_string())
        .collect()
}

/// Completion request that must return a result (not an error, not a timeout).
fn completion_ok(s: &mut Server, rel: &str, pos: (u32, u32), ctx: &str) -> Vec<Value> {
    let resp = s.request("textDocument/completion", s_tdp(s, rel, pos));
    assert!(
        resp.get("error").is_none(),
        "{ctx}: completion returned an error: {resp}"
    );
    match &resp["result"] {
        Value::Null => vec![],
        Value::Array(items) => items.clone(),
        obj => obj["items"].as_array().cloned().unwrap_or_default(),
    }
}

fn s_tdp(s: &Server, rel: &str, pos: (u32, u32)) -> Value {
    json!({"textDocument": {"uri": s.uri(rel)}, "position": position(pos.0, pos.1)})
}

fn start(name: &str, scratch: &str) -> Server {
    let vault = TempVault::from_fixture("flat", name);
    vault.write(TRIP, &trip_note());
    vault.write(SCRATCH, scratch);
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    s
}

/// Completion request on a live server that must be answered without error.
fn completion_answered(s: &mut Server, rel: &str, pos: (u32, u32), ctx: &str) -> Vec<Value> {
    assert!(s.alive(), "{ctx}: server exited before the request");
    completion_ok(s, rel, pos, ctx)
}

/// Typing a wikilink query in a vault that already holds multi-byte unresolved
/// links: every keystroke's completion request must answer, the matching note
/// must be offered, and the unresolved multi-byte names must be offered too.
#[test]
fn wikilink_completion_with_multibyte_unresolved_links() {
    let mut s = start("unicode_unresolved", "Notes for today.\n\n\n");
    s.type_text(SCRATCH, (2, 0), "[[Bas", |s, _, cur| {
        let items = completion_answered(s, SCRATCH, cur, &format!("typing `[[Bas` at {cur:?}"));
        if cur.1 >= 3 {
            assert!(
                labels(&items).iter().any(|l| l == "Basil"),
                "Basil offered at {cur:?}: {:?}",
                labels(&items)
            );
        }
    });
    // Each multi-byte unresolved name is offered for a query matching it.
    for (query, name) in [
        ("東京", BAD_NAMES[0]),
        ("Reise", BAD_NAMES[1]),
        ("Ärger", BAD_NAMES[2]),
        ("Résum", BAD_NAMES[3]),
    ] {
        let text = format!("Notes for today.\n\n[[{query}\n");
        s.change(SCRATCH, &text);
        let col = 2 + query.encode_utf16().count() as u32;
        let items = completion_answered(&mut s, SCRATCH, (2, col), &format!("`[[{query}`"));
        assert!(
            labels(&items).iter().any(|l| l == name),
            "unresolved `{name}` offered for `[[{query}`: {:?}",
            labels(&items)
        );
    }
    assert!(s.alive(), "server exited");
}

/// Reported against v0.26.0: completions vanish after typing a wikilink query. Start in
/// a vault with no multi-byte link names, type a query ending in multi-byte
/// text inside auto-paired brackets (so the buffer holds a complete, unresolved
/// link at every keystroke), then start a new link: completions must come back.
#[test]
fn completions_return_after_typing_multibyte_wikilink_query() {
    let vault = TempVault::from_fixture("flat", "unicode_typing");
    vault.write(SCRATCH, "Notes for today.\n\n\n\n");
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);

    // Before the multi-byte query: `[[Bas]]` offers Basil.
    s.change(SCRATCH, "Notes for today.\n\n[[Bas]]\n\n");
    let items = completion_answered(&mut s, SCRATCH, (2, 5), "`[[Bas]]` before the query");
    assert!(
        labels(&items).iter().any(|l| l == "Basil"),
        "{:?}",
        labels(&items)
    );

    // The editor auto-pairs `]]`; type `東京a` inside it, one key at a time.
    s.change(SCRATCH, "Notes for today.\n\n[[Bas]]\n[[]]\n");
    s.type_text(SCRATCH, (3, 2), "東京a", |s, _, cur| {
        completion_answered(s, SCRATCH, cur, &format!("typing `東京a` at {cur:?}"));
    });

    // Back in the first link: completions still come back.
    let items = completion_answered(&mut s, SCRATCH, (2, 5), "`[[Bas]]` after the query");
    assert!(
        labels(&items).iter().any(|l| l == "Basil"),
        "{:?}",
        labels(&items)
    );
    assert!(s.alive(), "server exited");
}

/// Code actions on an unresolved heading link to a multi-byte note name offer
/// "Append Heading", whose title strips `.md` from the link path.
#[test]
fn code_action_on_multibyte_unresolved_heading_link() {
    let scratch = "Notes for today.\n\nSiehe [[東京a#Überblick]].\n";
    let mut s = start("unicode_code_action", scratch);
    let pos = pos_of(scratch, "Überblick");
    let resp = s.request("textDocument/codeAction", {
        let mut p = s_tdp(&s, SCRATCH, pos);
        p["range"] = range(pos.0, pos.1, pos.0, pos.1);
        p["context"] = json!({"diagnostics": []});
        p
    });
    assert!(resp.get("error").is_none(), "codeAction error: {resp}");
    let titles: Vec<String> = resp["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|a| a["title"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        titles
            .iter()
            .any(|t| t.contains("Append Heading \"Überblick\"") && t.contains("東京a.md")),
        "append-heading action offered: {titles:?}"
    );
}

/// Renaming a note to a name ending in an emoji keeps the name intact.
#[test]
fn rename_note_to_emoji_name() {
    let scratch = "Notes for today.\n\nSee [[Basil]].\n";
    let mut s = start("unicode_rename", scratch);
    let pos = pos_of(scratch, "Basil");
    let resp = s.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": s.uri(SCRATCH)}, "position": position(pos.0, pos.1 + 1), "newName": "Basilikum 🌿"}),
    );
    assert!(resp.get("error").is_none(), "rename error: {resp}");
    let edit = resp["result"].to_string();
    assert!(
        edit.contains("/Basil.md\"") && edit.contains("/Basilikum%20%F0%9F%8C%BF.md\""),
        "Basil.md renamed to `Basilikum 🌿.md`: {edit}"
    );
    assert!(
        edit.contains("[[Basilikum 🌿]]"),
        "wikilink rewritten: {edit}"
    );
}

/// Renaming a note linked by a markdown link without `.md` whose destination
/// ends in multi-byte text (`[Tokio](<東京a>)`) rewrites the link. The new
/// name is ASCII so only the link-destination path (rename.rs) is exercised.
#[test]
fn rename_markdown_link_with_multibyte_destination() {
    let scratch = "Notes for today.\n\nSiehe [Tokio](<東京a>).\n";
    let vault = TempVault::from_fixture("flat", "unicode_rename_mdlink");
    vault.write("東京a.md", "# 東京a\n\nReiseziel 🗼\n");
    vault.write(SCRATCH, scratch);
    let mut s = Server::spawn(vault, Options::default());
    s.open(SCRATCH);
    let pos = pos_of(scratch, "東京a");
    let resp = s.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": s.uri(SCRATCH)}, "position": position(pos.0, pos.1 + 1), "newName": "Kyoto"}),
    );
    assert!(resp.get("error").is_none(), "rename error: {resp}");
    let edit = resp["result"].to_string();
    assert!(
        edit.contains("[Tokio](<Kyoto>)"),
        "markdown link rewritten: {edit}"
    );
}
