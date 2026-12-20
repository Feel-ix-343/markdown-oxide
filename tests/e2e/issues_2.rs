//! Repro tests for upstream issues and PRs #91..#180 (Feel-ix-343/markdown-oxide).
//! One test per reported problem, named after the issue; each builds the
//! reported notes in a scratch vault. Tests that fail on main are `#[ignore]`d
//! with the cause, per the suite convention (see README.md).

#![allow(dead_code)]

use crate::harness::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower_lsp::lsp_types::Url;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A scratch vault holding exactly `files` (relative path, text): a fixture
/// copy with all of its contents (dotfiles included) removed first.
fn vault_with(name: &str, files: &[(&str, &str)]) -> TempVault {
    let vault = TempVault::from_fixture("obsidian_dots", name);
    for entry in std::fs::read_dir(&vault.root).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            std::fs::remove_dir_all(&p).unwrap();
        } else {
            std::fs::remove_file(&p).unwrap();
        }
    }
    for (rel, text) in files {
        vault.write(rel, text);
    }
    vault
}

/// Server on a scratch vault holding exactly `files`.
fn start_vault(name: &str, files: &[(&str, &str)]) -> Server {
    Server::spawn(vault_with(name, files), Options::default())
}

fn rel_of(s: &Server, uri: &str) -> String {
    let path = Url::parse(uri).unwrap().to_file_path().unwrap();
    path.strip_prefix(s.root())
        .unwrap()
        .to_string_lossy()
        .to_string()
}

/// `pos_of(text, needle)` moved right by `k` chars.
fn at(text: &str, needle: &str, k: u32) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + k)
}

/// The (rel path, newText, range) of every text edit of a rename result,
/// sorted, and the (old, new) rel paths of its rename operations.
fn split_rename(s: &Server, edit: &Value) -> (Vec<(String, String, Value)>, Vec<(String, String)>) {
    let mut edits = vec![];
    let mut renames = vec![];
    for op in edit["documentChanges"]
        .as_array()
        .unwrap_or_else(|| panic!("rename result without documentChanges: {edit}"))
    {
        if op["kind"] == json!("rename") {
            renames.push((
                rel_of(s, op["oldUri"].as_str().unwrap()),
                rel_of(s, op["newUri"].as_str().unwrap()),
            ));
        } else {
            let rel = rel_of(s, op["textDocument"]["uri"].as_str().unwrap());
            for e in op["edits"].as_array().unwrap() {
                edits.push((
                    rel.clone(),
                    e["newText"].as_str().unwrap().to_string(),
                    e["range"].clone(),
                ));
            }
        }
    }
    edits.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.to_string().cmp(&b.2.to_string())));
    (edits, renames)
}

/// Diagnostics for an open file, waiting until `pred` holds.
fn diags_where(s: &Server, rel: &str, what: &str, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    s.wait_diagnostics(rel, what, pred)
}

// ---------------------------------------------------------------------------
// #119: unindexed block completion inserts the full path
// ---------------------------------------------------------------------------

/// #119 "Unindented block completion completes the full file path".
/// Typing `[[ Sear` offers the (unindexed) block "Search engines ..." of
/// `01 first folder/05 fifth note.md`; accepting it should insert the
/// wikilink-style file name `05 fifth note#^<id>|Sear`, not the vault path
/// `01 first folder/05 fifth note#^<id>|Sear`.
#[test]
#[ignore = "BUG: unindexed block completion inserts the vault-relative path (01 first folder/05 fifth note#^id) instead of the file name (get_obsidian_ref_path in UnindexedBlock::partial_completion); #119"]
fn issue_119_unindexed_block_completion_inserts_file_name_only() {
    let index = "# Index\n\n[[ Sear\n";
    let mut s = start_vault(
        "issue_119",
        &[
            (
                "01 first folder/05 fifth note.md",
                "Search engines rank pages by relevance.\n",
            ),
            ("Index.md", index),
        ],
    );
    s.open("Index.md");
    let items = s.completion("Index.md", (2, 7));
    let item = find_item(&items, "Search engines rank pages by relevance.");
    // The block has no id yet: the item carries the edit that appends one.
    let changes = item["command"]["arguments"][0]["changes"]
        .as_object()
        .unwrap_or_else(|| panic!("no apply_edits command on {item}"));
    assert_eq!(changes.len(), 1, "{item}");
    let (uri, edits) = changes.iter().next().unwrap();
    assert_eq!(rel_of(&s, uri), "01 first folder/05 fifth note.md");
    let appended = edits[0]["newText"].as_str().unwrap();
    let id = appended
        .trim_start()
        .strip_prefix('^')
        .unwrap_or_else(|| panic!("appended text is not a block id: {appended:?}"));
    assert_eq!(
        item["textEdit"]["newText"].as_str().unwrap(),
        format!("05 fifth note#^{id}|${{1:Sear}}]]${{2:}}"),
        "block completion should insert the file name, not its folder path"
    );
}

// ---------------------------------------------------------------------------
// Rename invoked on a link (#124, #162, #176)
// ---------------------------------------------------------------------------

/// #124 "[[filename]] link renaming error" (also #176 first proposal).
/// In file1.md, renaming with the cursor on `[[file2]]` to `aaa` should
/// rename file2.md to aaa.md and the link to `[[aaa]]`; on main the file the
/// cursor is in (file1.md) is renamed instead.
#[test]
#[ignore = "BUG: rename with the cursor on a link renames the file the cursor is in (select_referenceable_at_position falls back to the current file), not the link target; #124 #176"]
fn issue_124_rename_on_file_link_renames_link_target() {
    let file1 = "# title1\n\n[[file2]]\n";
    let mut s = start_vault(
        "issue_124",
        &[("file1.md", file1), ("file2.md", "# title1\n")],
    );
    s.open("file1.md");
    let edit = s.rename("file1.md", at(file1, "[[file2]]", 4), "aaa");
    let (edits, renames) = split_rename(&s, &edit);
    assert_eq!(
        renames,
        vec![("file2.md".to_string(), "aaa.md".to_string())],
        "renaming on [[file2]] must rename file2.md, not file1.md"
    );
    assert_eq!(
        edits,
        vec![(
            "file1.md".to_string(),
            "[[aaa]]".to_string(),
            range_of(file1, "[[file2]]")
        )]
    );
}

/// #162 "lsp rename of heading changes file name instead" (also #176 second
/// proposal). With the cursor on the heading part of `[[foo#bar]]`, renaming
/// to `baz` should rename the heading `## bar` in foo.md and the link to
/// `[[foo#baz]]`, as renaming on the heading itself does; on main the file
/// holding the link is renamed to baz.md.
#[test]
#[ignore = "BUG: rename with the cursor on a heading link renames the file the cursor is in (select_referenceable_at_position falls back to the current file), not the linked heading; #162 #176"]
fn issue_162_rename_on_heading_link_renames_heading() {
    let foo = "# foo\n\n## bar\n\nSome text.\n";
    let note = "See [[foo#bar]].\n";
    let mut s = start_vault("issue_162", &[("foo.md", foo), ("note.md", note)]);
    s.open("note.md");
    let edit = s.rename("note.md", at(note, "bar]]", 1), "baz");
    let (edits, renames) = split_rename(&s, &edit);
    assert_eq!(
        renames,
        vec![],
        "renaming on the heading of [[foo#bar]] must not rename any file"
    );
    let mut expected = vec![
        (
            "foo.md".to_string(),
            "## baz".to_string(),
            range_of(foo, "## bar"),
        ),
        (
            "note.md".to_string(),
            "[[foo#baz]]".to_string(),
            range_of(note, "[[foo#bar]]"),
        ),
    ];
    expected.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.to_string().cmp(&b.2.to_string())));
    assert_eq!(edits, expected);
}

// ---------------------------------------------------------------------------
// #132: features follow unsaved buffers
// ---------------------------------------------------------------------------

/// #132 "Rely only on text editor not file-system state": it should not be
/// necessary to `:wall`. A heading typed into A.md (not saved) resolves the
/// link `[[A#Fresh idea]]` in B.md at once: its Unresolved Reference
/// diagnostic clears and go-to-definition lands on the unsaved heading.
#[test]
fn issue_132_unsaved_buffer_edits_resolve_links_without_saving() {
    let a_disk = "# A\n\nOld text.\n";
    let b = "Idea: [[A#Fresh idea]]\n";
    let mut s = start_vault("issue_132", &[("A.md", a_disk), ("B.md", b)]);
    s.open("A.md");
    s.open("B.md");
    let d = diags_where(&s, "B.md", "one unresolved link", |d| d.len() == 1);
    assert_eq!(d[0]["range"], range_of(b, "[[A#Fresh idea]]"));

    let a_buffer = "# A\n\n## Fresh idea\n\nOld text.\n";
    s.change("A.md", a_buffer);
    assert_eq!(s.vault.read("A.md"), a_disk, "A.md is not saved");
    diags_where(&s, "B.md", "no unresolved links", |d| d.is_empty());
    let res = s.definition("B.md", at(b, "[[A#Fresh", 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("A.md", range_of(a_buffer, "## Fresh idea"))]
    );
}

// ---------------------------------------------------------------------------
// #144: wikilinks are case-insensitive
// ---------------------------------------------------------------------------

/// #144 "References are case sensitive": as in Obsidian, `[[example]]` in the
/// middle of a sentence links to Example.md: it resolves, is not reported as
/// unresolved, and is listed in Example.md's references.
#[test]
fn issue_144_lowercase_wikilink_resolves_to_capitalised_file() {
    let example = "# Example\n\nAn example note.\n";
    let wiki = "This project is about [[example]] in the middle of a sentence.\n";
    let mut s = start_vault("issue_144", &[("Example.md", example), ("Wiki.md", wiki)]);
    s.open("Wiki.md");
    let res = s.definition("Wiki.md", at(wiki, "[[example]]", 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Example.md", range(0, 0, 0, 1))]
    );
    let d = diags_where(&s, "Wiki.md", "first publication", |_| true);
    assert_eq!(d, Vec::<Value>::new(), "[[example]] is not unresolved");
    s.open("Example.md");
    let refs = s.references("Example.md", at(example, "An example", 1));
    assert_eq!(
        locations(&s, &refs),
        vec![loc("Wiki.md", range_of(wiki, "[[example]]"))]
    );
}

// ---------------------------------------------------------------------------
// #147: markdown link followed by a closing parenthesis
// ---------------------------------------------------------------------------

/// #147 "Fix MDLink parsing": in `(as specified in the setup
/// [here](Setup#^nvimconfigsetup))` the link target must not swallow the
/// outer `)`: the link resolves to the block `^nvimconfigsetup` in Setup.md
/// and is not reported as unresolved.
#[test]
fn issue_147_markdown_link_inside_parentheses_resolves() {
    let setup = "# Setup\n\nPut the daily note commands in your init.lua. ^nvimconfigsetup\n";
    let text = "Here are some examples for neovim daily note commands (as specified in the setup [here](Setup#^nvimconfigsetup))\n";
    let mut s = start_vault("issue_147", &[("Setup.md", setup), ("Guide.md", text)]);
    s.open("Guide.md");
    let res = s.definition("Guide.md", at(text, "[here]", 2));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Setup.md", range_of(setup, "^nvimconfigsetup"))]
    );
    let d = diags_where(&s, "Guide.md", "first publication", |_| true);
    assert_eq!(d, Vec::<Value>::new(), "the link is not unresolved");
}

// ---------------------------------------------------------------------------
// #153: block id equal to a heading's text
// ---------------------------------------------------------------------------

/// #153 "Block Index and Heading with same content do not link properly".
/// file.md has `# 12345` and `> this is some text ^12345`; the link
/// `[[file#^12345]]` from another note must go to the block only, not to the
/// heading.
#[test]
#[ignore = "BUG: a block link [[file#^12345]] also matches the heading '# 12345' (Reference::references compares block index and heading text alike); #153"]
fn issue_153_block_link_goes_to_block_not_same_named_heading() {
    let file = "# 12345\n\n> this is some text ^12345\n";
    let note = "See [[file#^12345]].\n";
    let mut s = start_vault("issue_153", &[("file.md", file), ("note.md", note)]);
    s.open("note.md");
    let res = s.definition("note.md", at(note, "[[file#^12345]]", 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("file.md", range_of(file, "^12345"))],
        "[[file#^12345]] must resolve to the block, not the heading '# 12345'"
    );
}

// ---------------------------------------------------------------------------
// #156: invalid UTF-8 in a message stops the server
// ---------------------------------------------------------------------------

fn write_frame(stdin: &Mutex<ChildStdin>, body: &[u8]) {
    let mut w = stdin.lock().unwrap();
    let _ = write!(w, "Content-Length: {}\r\n\r\n", body.len());
    let _ = w.write_all(body);
    let _ = w.flush();
}

/// A bare stdio client that can send raw (even invalid) message bodies,
/// which the harness cannot. It answers server-to-client requests with a
/// null result and forwards every other message.
struct RawClient {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    rx: Receiver<Option<Value>>,
}

impl RawClient {
    fn spawn(vault: &TempVault) -> RawClient {
        let bin = std::env::var_os("E2E_SERVER_BIN")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")));
        let mut child = Command::new(bin)
            .current_dir(&vault.root)
            .env("HOME", &vault.home)
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn markdown-oxide");
        let stdin = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let writer = stdin.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut len: Option<usize> = None;
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => {
                            let _ = tx.send(None);
                            return;
                        }
                        Ok(_) => {}
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length:") {
                        len = v.trim().parse().ok();
                    }
                }
                let Some(len) = len else { continue };
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    let _ = tx.send(None);
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
                    continue;
                };
                if msg.get("method").is_some() && msg.get("id").is_some() {
                    let reply = json!({"jsonrpc": "2.0", "id": msg["id"], "result": null});
                    write_frame(&writer, serde_json::to_string(&reply).unwrap().as_bytes());
                    continue;
                }
                if tx.send(Some(msg)).is_err() {
                    return;
                }
            }
        });
        RawClient { child, stdin, rx }
    }

    fn send(&self, msg: &Value) {
        write_frame(&self.stdin, serde_json::to_string(msg).unwrap().as_bytes());
    }

    fn send_raw(&self, body: &[u8]) {
        write_frame(&self.stdin, body);
    }

    /// The response to request `id`, or why none came.
    fn response(&self, id: i64, timeout: Duration) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(Some(msg)) => {
                    if msg.get("method").is_none() && msg.get("id") == Some(&json!(id)) {
                        return Ok(msg);
                    }
                }
                Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the server closed its stdout (it stopped)".to_string())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(format!("no response within {timeout:?}"))
                }
            }
        }
    }
}

impl Drop for RawClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// #156 "LSP[markdown_oxide]: Error INVALID_SERVER_MESSAGE: -32700 Parse
/// error". Pasting Cyrillic text into a new note made Neovim send a
/// `didChange` whose text ends inside a multi-byte character (invalid UTF-8).
/// The server answered "Parse error" and stopped working. A malformed message
/// should get an error reply at most; the server must keep serving the
/// requests that follow.
#[test]
#[ignore = "BUG: a message body that is not valid UTF-8 makes tower-lsp's codec fail and FramedRead then ends the input stream, so the server stops serving; #156"]
fn issue_156_invalid_utf8_did_change_does_not_stop_server() {
    let vault = vault_with("issue_156", &[("Home.md", "# Home\n")]);
    let c = RawClient::spawn(&vault);
    let root = Url::from_directory_path(&vault.root).unwrap().to_string();
    c.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"processId": null, "rootUri": root, "capabilities": {}}}));
    let init = c.response(1, TIMEOUT).expect("initialize");
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    c.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));

    // `vi test.md` (a new file), then paste.
    let uri = Url::from_file_path(vault.path("test.md"))
        .unwrap()
        .to_string();
    c.send(&json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": uri, "languageId": "markdown", "version": 1, "text": ""}}}));
    let symbols = json!({"jsonrpc": "2.0", "id": 2, "method": "workspace/symbol", "params": {"query": "Home"}});
    c.send(&symbols);
    let control = c
        .response(2, TIMEOUT)
        .expect("workspace/symbol before the paste");
    assert!(control.get("error").is_none(), "{control}");

    let template = serde_json::to_string(&json!({"jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {"textDocument": {"uri": uri, "version": 2},
                   "contentChanges": [{"text": "\n\n  - добавить PostgreSQL\n  - добавить HSTS, CSP @@CUT@@"}]}}))
    .unwrap();
    let (head, tail) = template.split_once("@@CUT@@").unwrap();
    let mut body = head.as_bytes().to_vec();
    // The first byte of the two-byte 'п': the text is cut inside a character.
    body.push("п".as_bytes()[0]);
    body.extend_from_slice(tail.as_bytes());
    assert!(std::str::from_utf8(&body).is_err());
    c.send_raw(&body);

    let mut again = symbols.clone();
    again["id"] = json!(3);
    c.send(&again);
    match c.response(3, TIMEOUT) {
        Ok(resp) => assert!(resp.get("error").is_none(), "{resp}"),
        Err(e) => panic!(
            "after a didChange whose body is not valid UTF-8 the server no longer answers requests: {e}"
        ),
    }
}

// ---------------------------------------------------------------------------
// #163: rename must not add new_file_folder_path to links
// ---------------------------------------------------------------------------

/// #163 "Rename command adds new_file_folder_path to links", with the
/// reporter's exact steps: `new_file_folder_path = "notes"`, an empty
/// notes/file1.md, index.md containing `a [[file1]]`; renaming file1 to file2
/// from notes/file1.md must give `a [[file2]]` (not `a [[notes/file2]]`) and
/// keep the file in notes/.
#[test]
fn issue_163_rename_does_not_add_new_file_folder_path_to_links() {
    let index = "a [[file1]]\n";
    let mut s = start_vault(
        "issue_163",
        &[
            (".moxide.toml", "new_file_folder_path = \"notes\"\n"),
            ("notes/file1.md", ""),
            ("index.md", index),
        ],
    );
    s.open("notes/file1.md");
    let edit = s.rename("notes/file1.md", (0, 0), "file2");
    let (edits, renames) = split_rename(&s, &edit);
    assert_eq!(
        renames,
        vec![("notes/file1.md".to_string(), "notes/file2.md".to_string())]
    );
    assert_eq!(
        edits,
        vec![(
            "index.md".to_string(),
            "[[file2]]".to_string(),
            range_of(index, "[[file1]]")
        )]
    );
    s.apply_edit(&edit).unwrap();
    assert_eq!(s.vault.read("index.md"), "a [[file2]]\n");
    assert!(s.vault.path("notes/file2.md").exists());
}

// ---------------------------------------------------------------------------
// #179: daily-notes.json with non-string values
// ---------------------------------------------------------------------------

/// PR #179 "Daily files config": Obsidian's daily-notes.json also holds
/// non-string values (`"autorun": true`), and deserialising it as a map of
/// strings failed, so the daily notes folder was ignored. With such a file the
/// `today` command must open (and create) Journal/<today>.md.
#[test]
fn issue_179_daily_notes_json_with_non_string_values_is_imported() {
    let mut s = start_vault(
        "issue_179",
        &[
            (
                ".obsidian/daily-notes.json",
                "{\n  \"folder\": \"Journal\",\n  \"format\": \"YYYY-MM-DD\",\n  \"template\": \"\",\n  \"autorun\": true\n}\n",
            ),
            ("Home.md", "# Home\n"),
        ],
    );
    let expected = format!("Journal/{}.md", today().format("%Y-%m-%d"));
    let resp = s.execute_command("today", vec![]);
    assert!(resp.get("error").is_none(), "{resp}");
    let shown = s.show_documents();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(rel_of(&s, shown[0]["uri"].as_str().unwrap()), expected);
    assert!(s.vault.path(&expected).exists());
}
