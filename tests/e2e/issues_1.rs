//! Repro tests for reported issues/PRs 1..90 (Feel-ix-343/markdown-oxide).
//! Each test reproduces the scenario of one report and asserts the correct
//! behaviour. Issues already covered by another module are mapped in
//! tests/e2e/ISSUES.md instead of being duplicated here.

#![allow(dead_code)]

use crate::harness::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

/// A temp vault that contains exactly `files` (the fixture copy is emptied
/// first), so completion lists are not polluted by fixture tags or notes.
fn vault_with(name: &str, files: &[(&str, &str)]) -> TempVault {
    let vault = TempVault::from_fixture("patterns", name);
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

// ---------------------------------------------------------------------------
// Raw client: the harness always sends `rootUri`; the root-dir reports need an
// `initialize` without it (Neovim single-file mode / no root marker).
// ---------------------------------------------------------------------------

struct RawClient {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: i64,
}

impl RawClient {
    /// Start the server with its working directory at the vault root.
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
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut len = None;
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {}
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length: ") {
                        len = v.parse::<usize>().ok();
                    }
                }
                let Some(len) = len else { continue };
                let mut body = vec![0; len];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
                    continue;
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
        });
        RawClient {
            child,
            stdin,
            rx,
            next_id: 1,
        }
    }

    fn send(&mut self, msg: &Value) {
        let body = msg.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// Read messages until `pred` accepts one. Server-to-client requests are
    /// answered with a null result, as an editor would acknowledge them.
    fn wait_for<T>(&mut self, what: &str, mut pred: impl FnMut(&Value) -> Option<T>) -> T {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = match self.rx.recv_timeout(left) {
                Ok(m) => m,
                Err(_) => {
                    let alive = matches!(self.child.try_wait(), Ok(None));
                    panic!("no {what} (server alive: {alive})");
                }
            };
            if msg.get("method").is_some() && msg.get("id").is_some() {
                let id = msg["id"].clone();
                self.send(&json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
            if let Some(v) = pred(&msg) {
                return v;
            }
        }
    }

    fn response(&mut self, id: i64) -> Value {
        self.wait_for(&format!("response to request {id}"), |m| {
            (m.get("method").is_none() && m["id"] == json!(id)).then(|| m.clone())
        })
    }

    /// `initialize` with no `rootUri` and no `workspaceFolders` (what
    /// nvim-lspconfig sends in single-file mode), then `initialized`.
    fn initialize_without_root(&mut self) -> Value {
        let id = self.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": null,
                "capabilities": {
                    "textDocument": {
                        "completion": {"completionItem": {"snippetSupport": true}},
                        "hover": {"contentFormat": ["markdown", "plaintext"]},
                    },
                    "workspace": {
                        "applyEdit": true,
                        "workspaceEdit": {"documentChanges": true},
                        "didChangeWatchedFiles": {"dynamicRegistration": true},
                    },
                    "window": {"workDoneProgress": true},
                },
            }),
        );
        let resp = self.response(id);
        if resp.get("error").is_none() {
            self.notify("initialized", json!({}));
        }
        resp
    }
}

impl Drop for RawClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// #11 / #38 / #44: no root directory sent by the client
// ---------------------------------------------------------------------------

/// #11 "Failed to start in nvim nightly" (also #38 "Gives error in my
/// (larger) Obsidian vault", #44 "Using in Helix fails without Git
/// initialized"): without a `.git` root marker the client sends no `rootUri`
/// and `initialize` failed with `InvalidParams`. The server must start and
/// fall back to its working directory.
#[test]
fn issue_11_initialize_without_root_uri_succeeds() {
    let vault = vault_with(
        "issue_11",
        &[
            ("Home.md", "# Home\n\nSee [[Ideas]].\n"),
            ("Inbox/Ideas.md", "# Ideas\n"),
        ],
    );
    let mut c = RawClient::spawn(&vault);
    let resp = c.initialize_without_root();
    assert!(
        resp.get("error").is_none(),
        "initialize without rootUri/workspaceFolders must not fail: {resp}"
    );
    assert!(
        resp["result"]["capabilities"].is_object(),
        "initialize result has no capabilities: {resp}"
    );
}

/// #88 "Problems with cwd root-dir detection": Neovim in single-file mode (no
/// root marker, so no `rootUri`), started from the vault root. Links to notes
/// in other folders that are not open were reported as "Unresolved
/// reference". With the working directory as root, the whole vault is indexed
/// and none of the links is unresolved.
#[test]
fn issue_88_no_root_uri_indexes_vault_from_cwd() {
    let note = "journal/2024-05-17.md";
    let text = "# 2024-05-17\n\n- Yesterday: [[2024-05-16]]\n- Data: [[some-data]]\n- Task: [[projectA]]\n";
    let vault = vault_with(
        "issue_88",
        &[
            ("journal/2024-05-16.md", "# 2024-05-16\n"),
            (note, text),
            ("resources/some-data.md", "# Some data\n"),
            ("tasks/projectA.md", "# Project A\n"),
        ],
    );
    let uri = vault.uri(note);
    let mut c = RawClient::spawn(&vault);
    let resp = c.initialize_without_root();
    assert!(resp.get("error").is_none(), "initialize failed: {resp}");
    c.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "markdown", "version": 1, "text": text}}),
    );
    let diags = c.wait_for("diagnostics for the opened daily note", |m| {
        (m["method"] == json!("textDocument/publishDiagnostics")
            && m["params"]["uri"] == json!(uri))
        .then(|| m["params"]["diagnostics"].clone())
    });
    let unresolved: Vec<&Value> = diags
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| {
            d["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Unresolved")
        })
        .collect();
    assert!(
        unresolved.is_empty(),
        "links to notes in other folders are unresolved without rootUri: {unresolved:?}"
    );
}

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

/// #7 "Parse code blocks" (reproduction from the comments): with
/// `tags_in_codeblocks = false`, a tag-like line in a `sh` code block
/// (`#!/usr/bin/bash`) must not become a tag. Typing `#b` in another note
/// offers only the real tag `#bash`, with its single reference.
#[test]
fn issue_7_code_block_content_is_not_a_tag() {
    let vault = vault_with(
        "issue_7",
        &[
            (
                "code_block.md",
                "This file contains a shell code block and a tag.\n\n#bash\n\n``` sh\n#!/usr/bin/bash\n\ncd ~\n```\n",
            ),
            ("test.md", "# Header\n"),
        ],
    );
    vault.write(
        ".moxide.toml",
        "tags_in_codeblocks = false\nreferences_in_codeblocks = false\n",
    );
    let mut s = Server::spawn(vault, Options::default());
    s.open("test.md");
    s.change("test.md", "# Header\n#b\n");
    let items = s.completion("test.md", (1, 2));
    assert_eq!(
        labels(&items),
        vec!["bash"],
        "tag completion must offer only the tag outside the code block"
    );
    assert_eq!(items[0]["labelDetails"]["detail"], json!("1 reference"));
    assert_eq!(
        items[0]["textEdit"],
        json!({"newText": "#bash", "range": range(1, 0, 1, 2)})
    );
}

/// #17 "Fix tag completions when tags are preceded by text": a tag typed
/// after ordinary text on the same line (`Packing list for #tr`) completes
/// like one at the start of a line.
#[test]
fn issue_17_tag_completion_after_text() {
    let vault = vault_with(
        "issue_17",
        &[
            ("Trips.md", "# Trips\n\n#travel plans for the summer.\n"),
            ("Scratch.md", "# Scratch\n"),
        ],
    );
    let mut s = Server::spawn(vault, Options::default());
    s.open("Scratch.md");
    let text = "# Scratch\nPacking list for #tr\n";
    s.change("Scratch.md", text);
    let start = pos_of(text, "#tr");
    let cursor = (start.0, start.1 + 3);
    let items = s.completion("Scratch.md", cursor);
    assert_eq!(
        labels(&items),
        vec!["travel"],
        "a tag preceded by text must complete"
    );
    assert_eq!(
        items[0]["textEdit"],
        json!({"newText": "#travel", "range": range(start.0, start.1, cursor.0, cursor.1)})
    );
    assert_eq!(
        apply_completion(text, &items[0], cursor),
        "# Scratch\nPacking list for #travel\n"
    );
}

/// #50 "Tag definition": Obsidian tags consist of letters, digits, `_`, `-`
/// and `/` and need a non-digit. `#2024`, `#1984` and `#7` (in `[Issue
/// #7](https://...)`) are not tags, `#y1984` is, and no tag may run into a
/// link's `](https://...)`. Tag completion lists only valid tag names.
#[test]
fn issue_50_tags_follow_obsidian_tag_format() {
    let vault = vault_with(
        "issue_50",
        &[
            (
                "Changelog.md",
                "# Changelog\n\nReleased in #2024 after #y1984 planning; #1984 is not a tag.\n\n- Fixed tag parsing ([Issue #7](https://github.com/Feel-ix-343/markdown-oxide/issues/7))\n- Renamed [Issue #seven](https://github.com/Feel-ix-343/markdown-oxide/issues/seven)\n",
            ),
            ("Scratch.md", "Notes\n"),
        ],
    );
    let mut s = Server::spawn(vault, Options::default());
    s.open("Scratch.md");
    s.change("Scratch.md", "Notes\n#\n");
    let items = s.completion("Scratch.md", (1, 1));
    let names = labels(&items);
    assert!(
        names.contains(&"y1984".to_string()),
        "#y1984 is a tag: {names:?}"
    );
    for bad in ["2024", "1984", "7"] {
        assert!(
            !names.contains(&bad.to_string()),
            "#{bad} is not a tag (all digits): {names:?}"
        );
    }
    for name in &names {
        assert!(
            name.chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/')),
            "tag {name:?} contains characters outside the Obsidian tag format"
        );
        assert!(
            name.chars().any(|ch| !ch.is_ascii_digit()),
            "tag {name:?} has no non-digit character"
        );
    }
}
