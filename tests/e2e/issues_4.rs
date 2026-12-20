//! Repro tests for reported issues and PRs #271..#360 (one test per problem
//! report that the LSP can show). See tests/e2e/ISSUES.md for the inventory,
//! including the reports already covered by other modules.

#![allow(dead_code)]

use crate::harness::*;
use serde_json::{json, Value};
use std::time::Instant;
use tower_lsp::lsp_types::Url;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A writable temp vault with no notes in it (a copy of `flat`, emptied), so
/// each test can lay out exactly the files of its issue.
fn empty_vault(name: &str) -> TempVault {
    let v = TempVault::from_fixture("flat", name);
    for entry in std::fs::read_dir(&v.root).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            std::fs::remove_dir_all(&p).unwrap();
        } else {
            std::fs::remove_file(&p).unwrap();
        }
    }
    v
}

fn vault_with(name: &str, files: &[(&str, &str)]) -> TempVault {
    let v = empty_vault(name);
    for (rel, text) in files {
        v.write(rel, text);
    }
    v
}

fn start_with_files(name: &str, files: &[(&str, &str)]) -> Server {
    Server::spawn(vault_with(name, files), Options::default())
}

/// Position two characters into the first occurrence of `needle`.
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

fn def_locs(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, Value)> {
    let res = s.definition(rel, pos);
    locations(s, &res)
}

fn file_loc(rel: &str) -> (String, Value) {
    loc(rel, range(0, 0, 0, 1))
}

fn ws_names(s: &mut Server, query: &str) -> Vec<String> {
    let mut names: Vec<String> = s
        .workspace_symbols(query)
        .iter()
        .map(|v| v["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// Minimal raw stdio client, for what the harness cannot express: a custom
/// `initialize` (no `rootUri`) and the `type` of `window/logMessage`.
struct Raw {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<Value>,
    seen: Vec<Value>,
    next_id: i64,
}

impl Raw {
    fn start(cwd: &std::path::Path, home: &std::path::Path) -> Raw {
        use std::io::{BufRead, BufReader, Read};
        use std::process::{Command, Stdio};
        let bin = std::env::var_os("E2E_SERVER_BIN")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")));
        let mut child = Command::new(bin)
            .current_dir(cwd)
            .env("HOME", home)
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn markdown-oxide");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            loop {
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length: ") {
                        len = v.parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                if r.read_exact(&mut body).is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Raw {
            child,
            stdin,
            rx,
            seen: vec![],
            next_id: 1,
        }
    }

    fn send(&mut self, msg: Value) {
        use std::io::Write;
        let body = msg.to_string();
        let _ = write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body);
        let _ = self.stdin.flush();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Read messages (answering server-to-client requests with null) until
    /// `pred(seen)` holds; panics with the recent logs on timeout.
    fn wait_until(&mut self, what: &str, pred: impl Fn(&[Value]) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !pred(&self.seen) {
            let left = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!("timed out waiting for {what}; logs: {:#?}", self.logs())
                });
            let Ok(msg) = self.rx.recv_timeout(left) else {
                panic!(
                    "timed out (or server exited) waiting for {what}; logs: {:#?}",
                    self.logs()
                );
            };
            if let (Some(_), Some(id)) = (msg.get("method"), msg.get("id")) {
                let id = id.clone();
                self.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
            self.seen.push(msg);
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.wait_until(&format!("response to {method}"), |seen| {
            seen.iter()
                .any(|m| m.get("method").is_none() && m["id"] == json!(id))
        });
        self.seen
            .iter()
            .find(|m| m.get("method").is_none() && m["id"] == json!(id))
            .unwrap()
            .clone()
    }

    fn logs(&self) -> Vec<String> {
        self.seen
            .iter()
            .filter(|m| m["method"] == json!("window/logMessage"))
            .map(|m| format!("[{}] {}", m["params"]["type"], m["params"]["message"]))
            .collect()
    }

    fn count_log(&self, text: &str) -> usize {
        self.seen
            .iter()
            .filter(|m| m["method"] == json!("window/logMessage"))
            .filter(|m| m["params"]["message"] == json!(text))
            .count()
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// #274 "Unresolved Reference" on .md files in subfolders
// ---------------------------------------------------------------------------

/// #274 "Unresolved Reference" on .md files in subfolders (Helix comment):
/// from `current_dir/note.md`, the wikilink `[[./sub_dir/file]]` does not
/// resolve; only `[[./current_dir/sub_dir/file]]` does, i.e. `./` is taken
/// relative to the vault root instead of the linking note's folder. A `./`
/// link must resolve relative to the note that contains it (as Obsidian's
/// relative links do). Root-to-subfolder shortest links are covered by
/// `layouts::nested_shortest_path_links_resolve_into_subfolders`, markdown
/// `./` links by `layouts::nested_relative_markdown_links_from_subfolder`.
#[test]
fn issue_274_dot_slash_wikilink_resolves_relative_to_note_folder() {
    let rel = "current_dir/note.md";
    let text = "# Note\n\nSee [[./sub_dir/file]] for details.\n";
    let mut s = start_with_files(
        "i274_rel_wiki",
        &[
            (rel, text),
            ("current_dir/sub_dir/file.md", "# File\n\nTarget.\n"),
        ],
    );
    s.open(rel);
    assert_eq!(
        def_locs(&mut s, rel, inside(text, "[[./sub_dir")),
        vec![file_loc("current_dir/sub_dir/file.md")],
        "[[./sub_dir/file]] in current_dir/note.md should resolve to current_dir/sub_dir/file.md"
    );
}

// ---------------------------------------------------------------------------
// #281 Workspace symbols gives wrong results
// ---------------------------------------------------------------------------

/// #281 Workspace symbols gives wrong results: in a vault with `foo.md`,
/// `bar.md` and `baz.md`, typing a query in the workspace-symbol picker did
/// not filter the notes (same results in a random order for every query).
/// The query must filter: `foo` gives only foo, `baz` only baz, `ba` bar and
/// baz.
#[test]
fn issue_281_workspace_symbols_are_filtered_by_query() {
    let mut s = start_with_files(
        "i281_wssym",
        &[
            ("foo.md", "Foo note.\n"),
            ("bar.md", "Bar note.\n"),
            ("baz.md", "Baz note.\n"),
        ],
    );
    assert_eq!(ws_names(&mut s, "foo"), vec!["foo"]);
    assert_eq!(ws_names(&mut s, "baz"), vec!["baz"]);
    assert_eq!(ws_names(&mut s, "ba"), vec!["bar", "baz"]);
    assert!(ws_names(&mut s, "qux").is_empty());
}

// ---------------------------------------------------------------------------
// PR #289 / #356 md link should not contain parentheses
// ---------------------------------------------------------------------------

/// PR #289 (re-created as #356) "fix: md link should not contain parentheses":
/// a `)` after an empty markdown link `[]()` is swallowed into the link, so
/// the link's destination becomes `)` plus the following text (spanning to a
/// `)` on the next line, or `[]())` inside parentheses) and is reported as an
/// Unresolved Reference. `[]()` is a complete link (empty destination: the
/// note itself), so the note has no unresolved references.
#[test]
fn issue_289_empty_markdown_link_does_not_swallow_following_paren() {
    let rel = "Paren notes.md";
    let text = "# Paren notes\n\nAn empty link: []()\nand a closing paren on the next line)\n\nInside parentheses ([]()) too.\n";
    let mut s = start_with_files("i289_paren", &[(rel, text)]);
    s.open(rel);
    let diags = s.wait_diagnostics(rel, "first publication", |_| true);
    let got: Vec<(String, Value)> = diags
        .iter()
        .map(|d| {
            (
                d["message"].as_str().unwrap().to_string(),
                d["range"].clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![],
        "`[]()` followed by a ')' must stay an empty link, not an unresolved link swallowing the ')'"
    );
}

// ---------------------------------------------------------------------------
// PR #303 / #352 rename into a subfolder
// ---------------------------------------------------------------------------

/// PR #303 (re-created as #352) "Add support for lsp moving files; fix
/// rename": `ref.md` links `[[dir1/note.md]]`; renaming `dir1/note.md` with
/// the new name `subdir/note` moves it to `dir1/subdir/note.md`, but the link
/// is rewritten to `[[subdir/note]]`, which no longer resolves. After the
/// rename the link must still point at the moved note (the PR rewrites it to
/// `[[dir1/subdir/note.md]]`).
#[test]
fn issue_303_rename_into_subfolder_keeps_path_links_resolving() {
    let mut s = start_with_files(
        "i303_move",
        &[
            ("dir1/note.md", "# Note\n\nBody.\n"),
            ("ref.md", "See [[dir1/note.md]] here.\n"),
        ],
    );
    let before = s.open("ref.md");
    assert_eq!(
        def_locs(&mut s, "ref.md", inside(&before, "[[dir1")),
        vec![file_loc("dir1/note.md")]
    );
    let edit = s.rename("dir1/note.md", (1, 0), "subdir/note");
    s.apply_edit(&edit).unwrap();
    assert!(s.vault.path("dir1/subdir/note.md").exists(), "{edit}");
    let after = s.text("ref.md");
    let at = after.find("[[").expect("link still present");
    let pos = byte_to_pos(&after, at);
    assert_eq!(
        def_locs(&mut s, "ref.md", (pos.0, pos.1 + 2)),
        vec![file_loc("dir1/subdir/note.md")],
        "rewritten ref.md {after:?} must link the moved note"
    );
}

// ---------------------------------------------------------------------------
// PR #328 hidden root directory / workspaceFolders (and #299)
// ---------------------------------------------------------------------------

/// PR #328 "Fix vault indexing for hidden root directories" (its
/// hidden-root half is issues_3::issue_194_links_resolve_when_vault_root_is_hidden_dir),
/// and the likely cause of #299 "Using vim.lsp.config / enable in
/// neovim >= 0.11" (no references found): the new Neovim API may send only
/// `workspaceFolders`, no `rootUri`; the server then indexed its current
/// directory. With `rootUri: null` and one workspace folder, the vault is that
/// folder (the server is started in an unrelated directory).
#[test]
fn issue_328_workspace_folders_without_root_uri() {
    let vault = vault_with(
        "i328_ws_folders",
        &[
            ("Home.md", "# Home\n\nSee [[Garden]].\n"),
            ("Garden.md", "# Garden\n\nBeds.\n"),
        ],
    );
    let folder = Url::from_directory_path(&vault.root).unwrap().to_string();
    let mut raw = Raw::start(&vault.home, &vault.home);
    let init = raw.request(
        "initialize",
        json!({"processId": null, "rootUri": null,
               "workspaceFolders": [{"uri": folder, "name": "vault"}],
               "capabilities": {"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}}}}),
    );
    assert!(init.get("result").is_some(), "initialize failed: {init}");
    raw.notify("initialized", json!({}));
    let res = raw.request("workspace/symbol", json!({"query": "Garden"}));
    let garden = Url::from_file_path(vault.root.join("Garden.md"))
        .unwrap()
        .to_string();
    let hits: Vec<&Value> = res["result"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    assert!(
        hits.iter()
            .any(|h| h["name"] == json!("Garden") && h["location"]["uri"] == json!(garden)),
        "workspace folder not indexed: {res}"
    );
}

// ---------------------------------------------------------------------------
// #204 / #335 next Monday shall be next week (mocked date)
// ---------------------------------------------------------------------------

/// Runs the `command` workspace command on a server whose date is mocked to
/// `today` and returns the file name of the daily note it opened.
fn daily_command_opens(name: &str, today: &'static str, command: &str) -> String {
    let opts = Options {
        today: Some(today),
        ..Options::default()
    };
    let mut s = Server::spawn(empty_vault(name), opts);
    let resp = s.execute_command(command, vec![]);
    assert!(resp.get("error").is_none(), "{command}: {resp}");
    let shown = s.show_documents();
    let uri = shown
        .last()
        .and_then(|d| d["uri"].as_str())
        .unwrap_or_else(|| panic!("{command} showed no document"))
        .to_string();
    uri.rsplit('/').next().unwrap().to_string()
}

/// #204 "bug: next Monday shall be next week": on Sunday 2025-01-12 the `next
/// Monday` command opened 2025-01-20, but the reporter expects tomorrow,
/// 2025-01-13 ("next Wednesday shall mean closest Wednesday after today").
/// The date is mocked, so the result does not depend on the day CI runs.
#[test]
fn issue_204_next_monday_on_sunday_opens_tomorrow() {
    assert_eq!(
        daily_command_opens("i204_next_monday", "2025-01-12", "next monday"),
        "2025-01-13.md",
        "Sunday 2025-01-12: next monday"
    );
    assert_eq!(
        daily_command_opens("i204_next_wednesday", "2025-01-12", "next wednesday"),
        "2025-01-15.md",
        "Sunday 2025-01-12: next wednesday"
    );
}

/// #335 "bug: next Monday shall be next week, part 2": on Saturday 2026-01-10
/// the `next monday` command opened 2026-01-19 instead of 2026-01-12, the
/// first Monday after today. The date is mocked.
#[test]
fn issue_335_next_monday_opens_the_first_monday_after_today() {
    assert_eq!(
        daily_command_opens("i335_next_monday", "2026-01-10", "next monday"),
        "2026-01-12.md",
        "Saturday 2026-01-10: next monday"
    );
}

// ---------------------------------------------------------------------------
// PR #337 fix log levels
// ---------------------------------------------------------------------------

/// PR #337 "fix log levels": every keystroke (and file load) made the server
/// send several `window/logMessage` warnings/errors, which editors that show
/// LSP messages turn into a flood of popups. Opening a note and typing must
/// produce no Error (1) or Warning (2) log or show messages. Each edit waits
/// for its debounced diagnostics pass, so no lock contention is involved.
#[test]
fn issue_337_typing_sends_no_warning_or_error_messages() {
    let vault = vault_with("i337_log_levels", &[("Garden.md", "# Garden\n\nBeds.\n")]);
    let root = Url::from_directory_path(&vault.root).unwrap().to_string();
    let mut raw = Raw::start(&vault.root, &vault.home);
    let init = raw.request(
        "initialize",
        json!({"processId": null, "rootUri": root,
               "capabilities": {"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}}}}),
    );
    assert!(init.get("result").is_some(), "initialize failed: {init}");
    raw.notify("initialized", json!({}));
    let start = raw.seen.len();
    let uri = Url::from_file_path(vault.root.join("Scratch.md"))
        .unwrap()
        .to_string();
    let mut text = String::from("Notes on [[Garden]].\n");
    raw.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "markdown", "version": 1, "text": text}}),
    );
    let mut n = 1;
    loop {
        raw.wait_until("vault update and diagnostics", |seen| {
            let count = |t: &str| {
                seen.iter()
                    .filter(|m| m["method"] == json!("window/logMessage"))
                    .filter(|m| m["params"]["message"] == json!(t))
                    .count()
            };
            count("Update Vault Done") >= n && count("Diagnostics Done") >= n
        });
        if n == 4 {
            break;
        }
        text.insert(text.len() - 1, 'a');
        n += 1;
        raw.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": n}, "contentChanges": [{"text": text}]}),
        );
    }
    let loud: Vec<String> = raw.seen[start..]
        .iter()
        .filter(|m| {
            m["method"] == json!("window/logMessage") || m["method"] == json!("window/showMessage")
        })
        .filter(|m| m["params"]["type"].as_u64().is_some_and(|t| t <= 2))
        .map(|m| format!("[{}] {}", m["params"]["type"], m["params"]["message"]))
        .collect();
    assert!(
        loud.is_empty(),
        "warnings/errors sent while typing: {loud:#?}"
    );
}

// ---------------------------------------------------------------------------
// PR #339 tags with dashes, underscores
// ---------------------------------------------------------------------------

/// PR #339 "Support completion of tags with dashes, underscores": `#some-tag`
/// was indexed but only completed while the dash was not typed (`#somet`
/// worked, `#some-` offered nothing). Typing the dash or underscore must still
/// offer the tag.
#[test]
fn issue_339_tag_completion_after_typing_dash_or_underscore() {
    let mut s = start_with_files(
        "i339_tag_dash",
        &[("Tags.md", "#some-tag #snake_case_tag\n"), ("Main.md", "")],
    );
    let text = "Notes.\n\n#some-\n";
    s.open_with("Main.md", text);
    let items = s.completion("Main.md", (2, 6));
    let item = find_item(&items, "some-tag");
    assert_eq!(
        apply_completion(text, item, (2, 6)),
        "Notes.\n\n#some-tag\n"
    );
    let text = "Notes.\n\n#snake_\n";
    s.change("Main.md", text);
    let items = s.completion("Main.md", (2, 7));
    let item = find_item(&items, "snake_case_tag");
    assert_eq!(
        apply_completion(text, item, (2, 7)),
        "Notes.\n\n#snake_case_tag\n"
    );
}

// ---------------------------------------------------------------------------
// #347 Tags in frontmatter (follow-up)
// ---------------------------------------------------------------------------

/// #347 "Tags in frontmatter", follow-up comment: tags written as a YAML block
/// list (`tags:\n  - foo`) are not offered when typing an inline `#tag`, nor
/// found by workspace-symbol tag search. (Their references are covered by
/// `patterns::frontmatter_tags_are_references`.) Both must include them.
#[test]
fn issue_347_frontmatter_list_tags_in_tag_completion_and_symbols() {
    let mut s = start_with_files(
        "i347_fm_tags",
        &[
            (
                "Tagged.md",
                "---\ntags:\n  - foo\n  - bar-baz\n---\n# Tagged\n\nBody.\n",
            ),
            ("New.md", ""),
        ],
    );
    s.open_with("New.md", "#fo\n");
    let items = s.completion("New.md", (0, 3));
    assert!(
        labels(&items).contains(&"foo".to_string()),
        "{:?}",
        labels(&items)
    );
    s.change("New.md", "#bar\n");
    let items = s.completion("New.md", (0, 4));
    assert!(
        labels(&items).contains(&"bar-baz".to_string()),
        "{:?}",
        labels(&items)
    );
    let tagged = s.uri("Tagged.md");
    let syms = s.workspace_symbols("#foo");
    assert!(
        syms.iter()
            .any(|v| v["name"] == json!("#foo") && v["location"]["uri"] == json!(tagged)),
        "{syms:?}"
    );
}
