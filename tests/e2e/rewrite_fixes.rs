//! Bug fixes made in the rewrite (REWRITE.md "Behaviour differences") that the rest of
//! the e2e suite does not cover. One test per fix: it reproduces the bug through LSP the
//! way a user hits it (exact inputs, exact expected output). Each fails on `main` and
//! passes on rewrite/v2.
//!
//! Every test runs on an empty vault with only the notes it writes, so expected sets are
//! complete and exact.

#[allow(unused_imports)]
use crate::harness::*;
use serde_json::{json, Value};
use std::time::Duration;

/// Separator between a hover preview and its backlinks (`main`'s harness dropped its copy).
const BACKLINKS_SEP: &str = "\n\n`...`\n\n---\n\n# Backlinks\n\n";

/// Start a server on an empty vault holding exactly `notes` (and `.moxide.toml` = `config`).
fn start_vault(name: &str, notes: &[(&str, &str)], config: Option<&str>) -> Server {
    let vault = TempVault::from_fixture("flat", name);
    for entry in std::fs::read_dir(&vault.root).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            std::fs::remove_dir_all(&p).unwrap();
        } else {
            std::fs::remove_file(&p).unwrap();
        }
    }
    for (rel, text) in notes {
        vault.write(rel, text);
    }
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    Server::spawn(vault, Options::default())
}

/// `pos_of(text, needle)` moved right by `k` chars.
fn at(text: &str, needle: &str, k: u32) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + k)
}

fn def(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.definition(rel, pos);
    locations(s, &v)
}

fn refs(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let v = s.references(rel, pos);
    locations(s, &v)
}

/// Definition target of a whole file.
fn file(rel: &str) -> Vec<(String, Value)> {
    vec![loc(rel, range(0, 0, 0, 1))]
}

/// A request that must be answered within `secs`; returns the whole response.
fn respond_within(s: &mut Server, method: &str, params: Value, secs: u64) -> Value {
    let id = s.send_request(method, params);
    s.try_response(id, Duration::from_secs(secs))
        .unwrap_or_else(|| {
            panic!(
                "{method}: no response within {secs} s (server alive: {})",
                s.alive()
            )
        })
}

/// Open `rel` and return its text plus the first diagnostics published for it as sorted
/// (range, message) pairs (all must be the informational markdown-oxide kind).
fn open_diagnostics(s: &mut Server, rel: &str) -> (String, Vec<(Value, String)>) {
    let text = s.open(rel);
    let d = s.wait_diagnostics(rel, "first publication", |_| true);
    let mut out: Vec<(Value, String)> = d
        .iter()
        .map(|x| {
            assert_eq!(x["severity"], json!(3), "{x}");
            assert_eq!(x["source"], json!("markdown-oxide"), "{x}");
            (
                x["range"].clone(),
                x["message"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    out.sort_by_key(|(r, m)| (r.to_string(), m.clone()));
    (text, out)
}

/// A documentSymbol for a heading (kind 23 = STRUCT, as the server sends).
fn sym(name: &str, r: Value, children: Vec<Value>) -> Value {
    let mut v = json!({"kind": 23, "name": name, "range": r, "selectionRange": r});
    if !children.is_empty() {
        v["children"] = json!(children);
    }
    v
}

// ---------------------------------------------------------------------------
// Link reference definitions
// ---------------------------------------------------------------------------

/// Bug: in a full reference link `[text][label]` whose `[text]` is not a defined label,
/// `main` took `[text]` as the reference and skipped `[label]`, so go-to-definition on
/// `[label]` found nothing and the definition had no references. Now `[label]` resolves to
/// its `[label]: url` definition both ways.
#[test]
fn full_reference_link_resolves_through_its_label() {
    let rel = "Full reference.md";
    let mut s = start_vault(
        "full_ref",
        &[(
            rel,
            "# Full reference\n\nRead [docs][spec] first.\n\n[spec]: https://example.com/spec\n",
        )],
        None,
    );
    let text = s.open(rel);
    let definition = loc(rel, range_of(&text, "[spec]: https://example.com/spec"));
    assert_eq!(definition.1, range(4, 0, 4, 32));
    assert_eq!(
        def(&mut s, rel, at(&text, "[spec] first", 2)),
        vec![definition]
    );
    // The first `[spec]` in the text is the one in `[docs][spec]`.
    assert_eq!(range_of(&text, "[spec]"), range(2, 11, 2, 17));
    assert_eq!(
        refs(&mut s, rel, at(&text, "[spec]: https", 2)),
        vec![loc(rel, range(2, 11, 2, 17))]
    );
}

/// Bug: once a file had any link reference definition, `main` made every `[x]` a link
/// reference, including the Obsidian callout marker `> [!note]`; its semantic tokens
/// highlighted `[!note]` as a link. Now `[x]` is a link reference only if `x` is defined,
/// so the only token is the real reference `[spec]`.
#[test]
fn undefined_bracket_is_not_a_link_reference() {
    let rel = "Callout.md";
    let mut s = start_vault(
        "undefined_bracket",
        &[(
            rel,
            "> [!note]\n> Read [spec] first.\n\n[spec]: https://example.com/spec\n",
        )],
        None,
    );
    let text = s.open(rel);
    assert_eq!(pos_of(&text, "[spec] first"), (1, 7));
    // One resolved token: line 1, char 7, length 6.
    assert_eq!(s.semantic_tokens(rel), json!({"data": [1, 7, 6, 0, 0]}));
}

/// Bug: hovering a reference to a link reference definition that wraps lines (here the
/// title is on the next line) previewed only the definition's first line. Now the preview
/// shows every line of the definition.
#[test]
fn hover_previews_whole_wrapped_link_reference_definition() {
    let rel = "Wrapped hover.md";
    let mut s = start_vault(
        "wrapped_hover",
        &[(
            rel,
            "# Wrapped hover\n\nSee [spec] for details.\n\n[spec]: https://example.com/spec\n  \"The spec title\"\n",
        )],
        None,
    );
    let text = s.open(rel);
    let h = s.hover(rel, at(&text, "[spec] for", 2));
    let value = h["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let preview = value.split(BACKLINKS_SEP).next().unwrap();
    assert_eq!(
        preview,
        "`Preview:`\n[spec]: https://example.com/spec\n  \"The spec title\"\n"
    );
    assert_eq!(
        h["contents"],
        json!({
            "kind": "markdown",
            "value": format!(
                "`Preview:`\n[spec]: https://example.com/spec\n  \"The spec title\"\n{BACKLINKS_SEP}No Backlinks"
            ),
        })
    );
}

/// Bug: link reference labels were compared case-insensitively but byte for byte
/// otherwise, so a reference whose whitespace differs from its definition's (`[Tide\t\tTable]`
/// vs `[tide\ttable]:`, or `[Foo   Bar]` vs `[foo bar]:`) was not resolved. Now labels are
/// normalized as in CommonMark (case-fold, whitespace collapsed).
#[test]
fn link_reference_labels_are_normalized() {
    let rel = "Labels.md";
    let mut s = start_vault(
        "label_norm",
        &[(
            rel,
            "# Labels\n\nCheck the [Tide\t\tTable] and [Foo   Bar].\n\n[tide\ttable]: https://example.com/tides\n[foo bar]: https://example.com/foo\n",
        )],
        None,
    );
    let text = s.open(rel);
    assert_eq!(
        def(&mut s, rel, at(&text, "[Tide", 2)),
        vec![loc(
            rel,
            range_of(&text, "[tide\ttable]: https://example.com/tides")
        )]
    );
    assert_eq!(
        def(&mut s, rel, at(&text, "[Foo   Bar]", 2)),
        vec![loc(
            rel,
            range_of(&text, "[foo bar]: https://example.com/foo")
        )]
    );
}

// ---------------------------------------------------------------------------
// Links and tags
// ---------------------------------------------------------------------------

/// Bug: markdown link anchors were not percent-decoded, so `[the note](Note.md#Old%20Name)`
/// did not resolve to the heading `# Old Name` (no definition, "Unresolved Reference").
/// Now it resolves.
#[test]
fn markdown_link_anchor_is_percent_decoded() {
    let mut s = start_vault(
        "pct_anchor",
        &[
            ("Note.md", "# Old Name\n\nBody text.\n"),
            (
                "Index.md",
                "# Index\n\nSee [the note](Note.md#Old%20Name).\n",
            ),
        ],
        None,
    );
    let (text, diags) = open_diagnostics(&mut s, "Index.md");
    assert_eq!(diags, vec![]);
    assert_eq!(
        def(&mut s, "Index.md", at(&text, "[the note]", 2)),
        vec![loc("Note.md", range(0, 0, 0, 10))]
    );
}

/// Bug: a tag `#area/topic` made `[[topic]]` count as resolved (the tag's last segment
/// matched), so a link to a note that does not exist got no "Unresolved Reference"
/// diagnostic. Now it does.
#[test]
fn nested_tag_does_not_resolve_a_wikilink() {
    let mut s = start_vault(
        "tag_wikilink",
        &[
            ("Topics.md", "# Topics\n\nFiled under #area/topic\n"),
            ("Reading.md", "# Reading\n\nSee [[topic]] next.\n"),
        ],
        None,
    );
    let (text, diags) = open_diagnostics(&mut s, "Reading.md");
    assert_eq!(
        diags,
        vec![(
            range_of(&text, "[[topic]]"),
            "Unresolved Reference".to_string()
        )]
    );
}

/// Bug: tag completion compared the cursor's character column with byte offsets, so on a
/// line with non-ASCII text before the cursor (`Café crème brûlée #gar`) it found no tag
/// and offered nothing. Now it offers `#garden` replacing `#gar`.
#[test]
fn tag_completion_after_non_ascii_text() {
    let rel = "Market day.md";
    let mut s = start_vault(
        "tag_non_ascii",
        &[
            ("Garden.md", "# Garden\n\nPlanting notes #garden\n"),
            (rel, "# Market day\n\nCafé crème brûlée #gar\n"),
        ],
        None,
    );
    let text = s.open(rel);
    let cursor = at(&text, "#gar", 4);
    assert_eq!(cursor, (2, 22));
    let items = s.completion(rel, cursor);
    assert_eq!(labels(&items), vec!["garden"]);
    let item = &items[0];
    assert_eq!(item["filterText"], json!("#garden"));
    assert_eq!(
        item["textEdit"],
        json!({"newText": "#garden", "range": range(2, 18, 2, 22)})
    );
    assert_eq!(item["labelDetails"], json!({"detail": "1 reference"}));
    assert_eq!(
        apply_completion(&text, item, cursor),
        "# Market day\n\nCafé crème brûlée #garden\n"
    );
}

// ---------------------------------------------------------------------------
// Headings
// ---------------------------------------------------------------------------

/// Bug: an ATX heading with only spaces after the `#`s (`##  `) was a heading with an empty
/// name (a document symbol named ""), and heading text kept its leading spaces
/// (`###   Padded heading` was named "  Padded heading", its range including trailing
/// spaces). Now empty headings are not symbols and heading text is trimmed at both ends.
#[test]
fn empty_heading_is_not_a_symbol_and_text_is_trimmed() {
    let rel = "Symbols.md";
    let mut s = start_vault(
        "heading_trim",
        &[(rel, "# Symbols\n\n##  \n###   Padded heading   \n")],
        None,
    );
    s.open(rel);
    assert_eq!(
        s.document_symbols(rel),
        json!([sym(
            "Symbols",
            range(0, 0, 0, 9),
            vec![sym("Padded heading", range(3, 0, 3, 20), vec![])]
        )])
    );
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// Bug: with an invalid daily-note format (`dailynote = "%Q"`), the `today` command
/// panicked while formatting the note name and took the server down. Now it returns an
/// invalid-params error and the server keeps answering (a following hover works).
#[test]
fn invalid_daily_note_format_returns_error_not_crash() {
    let mut s = start_vault(
        "bad_dailynote",
        &[
            ("Plan.md", "# Plan\n\nThe plan.\n"),
            ("Home.md", "# Home\n\nNext: [[Plan]]\n"),
        ],
        Some("dailynote = \"%Q\"\n"),
    );
    let text = s.open("Home.md");
    let resp = respond_within(
        &mut s,
        "workspace/executeCommand",
        json!({"command": "today", "arguments": []}),
        10,
    );
    assert_eq!(resp["error"]["code"], json!(-32602), "{resp}");
    let message = resp["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("Could not parse journal format (Some(\"today\")) as a valid uri: "),
        "{resp}"
    );
    assert_eq!(s.show_documents(), Vec::<Value>::new());
    let (l, c) = at(&text, "[[Plan]]", 3);
    let uri = s.uri("Home.md");
    let hover = respond_within(
        &mut s,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": position(l, c)}),
        10,
    );
    assert!(hover.get("error").is_none(), "{hover}");
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        value.starts_with("`File Preview:`\n\n# Plan\n\nThe plan.\n"),
        "{value}"
    );
}

const PLAN: &str = "Projects/Plan.md";
const HOME: &str = "Home.md";
const HOME_TEXT: &str = "# Home\n\nNext: [[Plan]]\n";

fn folder_vault(name: &str) -> (Server, String) {
    let mut s = start_vault(
        name,
        &[(PLAN, "# Plan\n\nThe plan.\n"), (HOME, HOME_TEXT)],
        None,
    );
    let text = s.open(HOME);
    assert_eq!(def(&mut s, HOME, at(&text, "[[Plan]]", 3)), file(PLAN));
    (s, text)
}

/// Bug: renaming a folder (`workspace/didRenameFiles` with the folder's URIs, which the
/// server registers for) was ignored, so links into it kept resolving to the old path.
/// Now the folder's notes move: `[[Plan]]` goes to `Done/Plan.md`.
#[test]
fn folder_rename_moves_its_notes() {
    let (mut s, text) = folder_vault("folder_rename");
    std::fs::rename(s.vault.path("Projects"), s.vault.path("Done")).unwrap();
    let (old_uri, new_uri) = (s.uri("Projects"), s.uri("Done"));
    s.notify(
        "workspace/didRenameFiles",
        json!({"files": [{"oldUri": old_uri, "newUri": new_uri}]}),
    );
    assert_eq!(
        def(&mut s, HOME, at(&text, "[[Plan]]", 3)),
        file("Done/Plan.md")
    );
}

/// Bug: deleting a folder (`workspace/didDeleteFiles` with the folder's URI) was ignored,
/// so links into it kept resolving to notes that no longer exist. Now its notes are
/// removed: `[[Plan]]` has no definition.
#[test]
fn folder_delete_removes_its_notes() {
    let (mut s, text) = folder_vault("folder_delete");
    std::fs::remove_dir_all(s.vault.path("Projects")).unwrap();
    let uri = s.uri("Projects");
    s.notify("workspace/didDeleteFiles", json!({"files": [{"uri": uri}]}));
    assert_eq!(def(&mut s, HOME, at(&text, "[[Plan]]", 3)), vec![]);
}
