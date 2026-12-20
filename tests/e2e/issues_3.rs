//! Repro tests for upstream issues and PRs #181..#270 (one test per problem
//! report that the LSP can show). Each test writes the issue's own notes into
//! a vault copy where the fixture does not already contain them. Tests that
//! fail on main are `#[ignore]`d with the cause, per the suite convention.

#![allow(dead_code)]

use crate::harness::*;
use serde_json::{json, Value};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Local helpers
// ---------------------------------------------------------------------------

/// Study vault copy with extra notes written before the server starts.
fn start_notes(name: &str, config: Option<&'static str>, notes: &[(&str, &str)]) -> Server {
    let vault = TempVault::new(name);
    for (rel, text) in notes {
        vault.write(rel, text);
    }
    Server::spawn(
        vault,
        Options {
            config,
            ..Options::default()
        },
    )
}

/// Cursor `k` chars into the first occurrence of `needle`.
fn at(text: &str, needle: &str, k: u32) -> (u32, u32) {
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

/// Open `rel` and return its text and the first diagnostics published for it.
fn open_diagnostics(s: &mut Server, rel: &str) -> (String, Vec<Value>) {
    let text = s.open(rel);
    let d = s.wait_diagnostics(rel, "first publication", |_| true);
    (text, d)
}

/// Is `needle` a (case-insensitive) subsequence of `hay`?
fn fuzzy_subsequence(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars().flat_map(|c| c.to_lowercase());
    needle
        .chars()
        .flat_map(|c| c.to_lowercase())
        .all(|n| it.any(|h| h == n))
}

// ---------------------------------------------------------------------------
// #194 References fail in hidden directories
// ---------------------------------------------------------------------------

/// #194 "References fail in hidden directories", third (unintended) case:
/// `.hidden/foo.md` and `.hidden/bar.md`, with the workspace root (and cwd)
/// being `.hidden` itself. `[[bar]]` in foo.md and `[[foo]]` in bar.md must
/// resolve; dot-folder skipping must not apply to the root directory.
#[test]
fn issue_194_links_resolve_when_vault_root_is_hidden_dir() {
    let mut vault = TempVault::from_fixture("obsidian_dots", "issue_194");
    vault.write(".hidden/foo.md", "# Foo\n\nSee [[bar]].\n");
    vault.write(".hidden/bar.md", "# Bar\n\nBack to [[foo]].\n");
    vault.root = vault.root.join(".hidden");
    let mut s = Server::spawn(vault, Options::default());

    let (foo, d) = open_diagnostics(&mut s, "foo.md");
    assert_eq!(d, Vec::<Value>::new(), "foo.md: no unresolved references");
    assert_eq!(
        def(&mut s, "foo.md", at(&foo, "[[bar]]", 3)),
        file("bar.md")
    );

    let (bar, d) = open_diagnostics(&mut s, "bar.md");
    assert_eq!(d, Vec::<Value>::new(), "bar.md: no unresolved references");
    assert_eq!(
        def(&mut s, "bar.md", at(&bar, "[[foo]]", 3)),
        file("foo.md")
    );
}

// ---------------------------------------------------------------------------
// #230 Append Heading for a note in a subfolder
// ---------------------------------------------------------------------------

/// #230 "Missing #target in link is created in a new created file instead of
/// current": editing `know-how/saml2.md`, the link `[[saml2#Test]]` (to a
/// missing heading of the note itself) offers Append Heading. The edit must
/// target the existing `know-how/saml2.md`, not create a new root `saml2.md`.
#[test]
#[ignore = "BUG: Append Heading builds <root>/<new_file_folder_path>/<link>.md instead of using the resolved note, so [[saml2#Test]] in know-how/saml2.md targets a new root saml2.md; #230"]
fn issue_230_append_heading_targets_existing_note_in_subfolder() {
    let rel = "know-how/saml2.md";
    let text = "# SAML2\n\nInsert [[saml2#Test]] here.\n";
    let mut s = start_notes("issue_230", None, &[(rel, text)]);
    s.open(rel);
    let acts: Vec<Value> = s
        .code_actions(rel, at(text, "[[saml2#Test]]", 4))
        .into_iter()
        .filter(|a| {
            a["title"]
                .as_str()
                .is_some_and(|t| t.starts_with("Append Heading"))
        })
        .collect();
    assert_eq!(acts.len(), 1, "one Append Heading action: {acts:#?}");
    let ops = acts[0]["edit"]["documentChanges"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let uris: Vec<String> = ops
        .iter()
        .map(|op| {
            op["uri"]
                .as_str()
                .or(op["textDocument"]["uri"].as_str())
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert!(
        !uris.contains(&s.uri("saml2.md")),
        "Append Heading creates/edits a new root saml2.md instead of {rel}: {uris:?}"
    );
    assert!(
        !uris.is_empty() && uris.iter().all(|u| *u == s.uri(rel)),
        "every operation must target {rel}: {uris:?}"
    );
}

// ---------------------------------------------------------------------------
// #231 Crash with dailynote = "%s"
// ---------------------------------------------------------------------------

/// #231 "Crash as soon as I try to autocomplete wikilinks" with
/// `dailynote = "%s"` (Unix timestamp, a valid chrono specifier). Wikilink
/// completion must answer and the server must stay alive.
#[test]
#[ignore = "BUG: MDDailyNote::from_date formats a NaiveDate with the dailynote format via to_string(); %s needs a time, chrono returns fmt::Error and to_string panics, killing the server; #231"]
fn issue_231_wikilink_completion_with_timestamp_dailynote_does_not_crash() {
    let rel = "Scratch 231.md";
    let text = "Links: [[Fun\n";
    let mut s = start_notes("issue_231", Some("dailynote = \"%s\"\n"), &[(rel, text)]);
    s.open(rel);
    let id = s.send_request(
        "textDocument/completion",
        json!({"textDocument": {"uri": s.uri(rel)}, "position": position(0, 12)}),
    );
    let resp = s.try_response(id, Duration::from_secs(10));
    assert!(
        resp.is_some(),
        "no completion response with dailynote = \"%s\" (server alive: {})",
        s.alive()
    );
    let resp = resp.unwrap();
    assert!(resp.get("error").is_none(), "completion failed: {resp}");
    assert!(s.alive(), "server exited after completion");
}

// ---------------------------------------------------------------------------
// #247 Trailing snippet tabstop after wikilink completion
// ---------------------------------------------------------------------------

/// #247 "Wikilink completion leads to trailing snippet expansion block":
/// after accepting a wikilink completion, the text typed next must not be
/// inside a snippet placeholder. The snippet must not end with an (empty)
/// placeholder after `]]`; the final cursor position is `$0` (or nothing).
#[test]
#[ignore = "BUG: wikilink textEdit newText ends with an empty placeholder `]]${2:}` (src/completion/link_completer.rs completion_text_edit) instead of `$0`, so clients keep a snippet field open after the link; #247"]
fn issue_247_wikilink_completion_leaves_no_trailing_placeholder() {
    let rel = "Scratch 247.md";
    let text = "Links: [[Fun\n";
    let mut s = start_notes("issue_247", None, &[(rel, text)]);
    s.open(rel);
    let items = s.completion(rel, (0, 12));
    let item = find_item(&items, "Functor");
    let new_text = item["textEdit"]["newText"].as_str().unwrap().to_string();
    let after = new_text
        .rsplit_once("]]")
        .map(|(_, a)| a.to_string())
        .unwrap_or_else(|| panic!("no ]] in {new_text:?}"));
    assert!(
        after.is_empty() || after == "$0",
        "snippet leaves a placeholder after the link: {new_text:?}"
    );
}

// ---------------------------------------------------------------------------
// #269 guard: a real link right after inline code
// ---------------------------------------------------------------------------

/// #269 guard (see PR #512): fixing `[[` / `]]` in separate inline code spans
/// must not drop a real wikilink that directly follows an inline code span
/// (`` `code`[[link]] ``). The bug itself is
/// `patterns::inline_code_brackets_are_not_a_link`.
#[test]
fn issue_269_link_right_after_inline_code_resolves() {
    let rel = "Code then link.md";
    let text = "Use `code`[[Yoneda lemma]] here.\n";
    let mut s = start_notes("issue_269", None, &[(rel, text)]);
    let (_, d) = open_diagnostics(&mut s, rel);
    assert_eq!(d, Vec::<Value>::new(), "no unresolved references");
    assert_eq!(
        def(&mut s, rel, at(text, "[[Yoneda", 3)),
        file("Yoneda lemma.md")
    );
}
