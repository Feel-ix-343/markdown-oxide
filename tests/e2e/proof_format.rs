//! Proof tests for section K of the feature claims: document formatting
//! (`textDocument/formatting`) and range formatting
//! (`textDocument/rangeFormatting`), issue #509.
//!
//! Each test writes its own note into a study vault copy, opens it, asks the
//! server to format, applies the returned edits like an editor does
//! (`apply_text_edits`) and checks the exact resulting buffer. Then it
//! formats again and expects no edits.

use crate::harness::*;
use serde_json::{json, Value};

fn start_note(name: &str, config: Option<&'static str>, rel: &str, text: &str) -> Server {
    let vault = TempVault::new(name);
    vault.write(rel, text);
    if let Some(cfg) = config {
        vault.write(".moxide.toml", cfg);
    }
    Server::spawn(
        vault,
        Options {
            config,
            ..Options::default()
        },
    )
}

fn options() -> Value {
    json!({"tabSize": 4, "insertSpaces": true})
}

fn format(s: &mut Server, rel: &str) -> Value {
    let uri = s.uri(rel);
    s.call(
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": options()}),
    )
}

fn format_range(s: &mut Server, rel: &str, r: Value) -> Value {
    let uri = s.uri(rel);
    s.call(
        "textDocument/rangeFormatting",
        json!({"textDocument": {"uri": uri}, "range": r, "options": options()}),
    )
}

fn edits(v: &Value) -> Vec<Value> {
    v.as_array()
        .unwrap_or_else(|| panic!("expected edits, got {v}"))
        .clone()
}

/// Apply the edits to the open buffer, sync it, and check a second pass is a no-op.
fn apply_and_recheck(s: &mut Server, rel: &str, result: &Value) -> String {
    let before = s.text(rel);
    let after = apply_text_edits(&before, &edits(result)).unwrap();
    s.change(rel, &after);
    let again = format(s, rel);
    assert!(again.is_null(), "second format pass not a no-op: {again}");
    after
}

const NOTE: &str = concat!(
    "---\n",
    "tags: [garden]\n",
    "aliases:\n",
    "  - Fmt   \n",
    "---\n",
    "# Formatting note\n",
    "Links [[Quokka field guide]], [[Quokka field guide#Diet|diet]], ![[Quokka field guide#^abc]].   \n",
    "A block paragraph ^fmt-block\n",
    "#garden/veg tag line and ==mark==.\t\n",
    "\n",
    "\n",
    "\n",
    "> [!tip] Callout title\n",
    "> body with [[Basil]] and #tag\n",
    "\n",
    "%%\n",
    "hidden comment   \n",
    "\n",
    "\n",
    "%%\n",
    "## Section   \n",
    "* one\n",
    "+ two\n",
    "```js\n",
    "let x = 1;   \n",
    "\n",
    "\n",
    "# not a heading\n",
    "```\n",
    "end ",
);

const FORMATTED: &str = concat!(
    "---\n",
    "tags: [garden]\n",
    "aliases:\n",
    "  - Fmt   \n",
    "---\n",
    "# Formatting note\n",
    "\n",
    "Links [[Quokka field guide]], [[Quokka field guide#Diet|diet]], ![[Quokka field guide#^abc]].  \n",
    "A block paragraph ^fmt-block\n",
    "#garden/veg tag line and ==mark==.\n",
    "\n",
    "> [!tip] Callout title\n",
    "> body with [[Basil]] and #tag\n",
    "\n",
    "%%\n",
    "hidden comment   \n",
    "\n",
    "\n",
    "%%\n",
    "\n",
    "## Section\n",
    "\n",
    "* one\n",
    "+ two\n",
    "```js\n",
    "let x = 1;   \n",
    "\n",
    "\n",
    "# not a heading\n",
    "```\n",
    "end\n",
);

#[test]
fn k1_document_formatting_fixes_whitespace_and_keeps_obsidian_syntax() {
    let mut s = start_note("fmt-doc", None, "Fmt note.md", NOTE);
    s.open("Fmt note.md");
    let result = format(&mut s, "Fmt note.md");
    // One edit per changed hunk, not one whole-document replacement; nothing
    // touches the frontmatter, links, block id, tags, callout, comment or code.
    assert_eq!(
        edits(&result),
        vec![
            json!({"range": range(6, 0, 7, 0), "newText": "\nLinks [[Quokka field guide]], [[Quokka field guide#Diet|diet]], ![[Quokka field guide#^abc]].  \n"}),
            json!({"range": range(8, 0, 9, 0), "newText": "#garden/veg tag line and ==mark==.\n"}),
            json!({"range": range(10, 0, 12, 0), "newText": ""}),
            json!({"range": range(20, 0, 21, 0), "newText": "\n## Section\n\n"}),
            json!({"range": range(29, 0, 30, 0), "newText": "end\n"}),
        ]
    );
    let after = apply_and_recheck(&mut s, "Fmt note.md", &result);
    assert_eq!(after, FORMATTED);
}

#[test]
fn k2_end_of_file_edit_uses_next_line_start() {
    // The note has no final newline; the last edit must end at (line count, 0),
    // the LSP end-of-document convention editors clamp to EOF.
    let mut s = start_note("fmt-eof", None, "Fmt note.md", NOTE);
    s.open("Fmt note.md");
    let result = format(&mut s, "Fmt note.md");
    let last = edits(&result).last().unwrap().clone();
    let lines = NOTE.split('\n').count() as u32; // 30, the last one unterminated
    assert_eq!(last["range"]["end"], position(lines, 0), "{last}");
    assert_eq!(last["newText"], json!("end\n"));
}

#[test]
fn k3_range_formatting_changes_only_selected_lines() {
    let mut s = start_note("fmt-range", None, "Fmt note.md", NOTE);
    s.open("Fmt note.md");
    // Select line 6 (the Links line) through line 8 (the tag line).
    let result = format_range(&mut s, "Fmt note.md", range(6, 0, 8, 10));
    let before = s.text("Fmt note.md");
    let after = apply_text_edits(&before, &edits(&result)).unwrap();
    // The blank line after the heading belongs to the first line under it.
    let expected = before
        .replace("# Formatting note\n", "# Formatting note\n\n")
        .replace(
            "![[Quokka field guide#^abc]].   \n",
            "![[Quokka field guide#^abc]].  \n",
        )
        .replace("==mark==.\t\n", "==mark==.\n");
    assert_eq!(after, expected);
    // A range inside the fenced code block changes nothing.
    let code = format_range(&mut s, "Fmt note.md", range(24, 0, 26, 0));
    assert!(code.is_null(), "{code}");
}

#[test]
fn k4_list_marker_config_normalises_bullets() {
    let mut s = start_note(
        "fmt-list",
        Some("format_list_marker = \"-\"\n"),
        "Fmt note.md",
        NOTE,
    );
    s.open("Fmt note.md");
    let result = format(&mut s, "Fmt note.md");
    let after = apply_and_recheck(&mut s, "Fmt note.md", &result);
    assert_eq!(after, FORMATTED.replace("* one\n+ two\n", "- one\n- two\n"));
}

#[test]
fn k5_rules_and_formatting_can_be_switched_off() {
    let mut s = start_note(
        "fmt-rules",
        Some(concat!(
            "format_trim_trailing_whitespace = false\n",
            "format_heading_blank_lines = false\n",
            "format_max_blank_lines = 0\n",
            "format_final_newline = true\n",
        )),
        "Fmt note.md",
        NOTE,
    );
    s.open("Fmt note.md");
    let result = format(&mut s, "Fmt note.md");
    // Only the final newline rule is left.
    assert_eq!(
        edits(&result),
        vec![json!({"range": range(29, 0, 30, 0), "newText": "end \n"})]
    );

    let mut off = start_note("fmt-off", Some("formatting = false\n"), "Fmt note.md", NOTE);
    off.open("Fmt note.md");
    assert!(format(&mut off, "Fmt note.md").is_null());
    assert!(format_range(&mut off, "Fmt note.md", range(0, 0, 5, 0)).is_null());
}

#[test]
fn k6_formatting_uses_the_unsaved_buffer_after_a_vault_rebuild() {
    // Review of #624: a watched-file event rebuilds the vault from disk. The
    // edits must still come from the open buffer, or applying them would
    // restore the saved text over unsaved changes.
    let mut s = start_note("fmt-rebuild", None, "Draft.md", "Draft \nkeep\n");
    s.open("Draft.md");
    s.change("Draft.md", "Final draft \nkeep\n"); // not saved
                                                  // Another file appears on disk (e.g. a note created by a code action).
    s.vault.write("Other.md", "other\n");
    let uri = s.uri("Other.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);

    let result = format(&mut s, "Draft.md");
    assert_eq!(
        edits(&result),
        vec![json!({"range": range(0, 0, 1, 0), "newText": "Final draft\n"})]
    );
    let after = apply_and_recheck(&mut s, "Draft.md", &result);
    assert_eq!(after, "Final draft\nkeep\n");
}
