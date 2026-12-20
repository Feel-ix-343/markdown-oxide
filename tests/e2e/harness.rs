//! A minimal LSP client that drives the real `markdown-oxide` binary over
//! stdio JSON-RPC, plays the editor's part (open buffers, applying
//! `WorkspaceEdit`s, answering server-to-client requests) and exposes
//! synchronous helpers for the tests.
//!
//! Positions are in Unicode scalar values (chars). The server counts chars, not
//! UTF-16 code units; the fixture avoids astral-plane characters on tested
//! lines, where the two would differ.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tower_lsp::lsp_types::Url;

pub const TIMEOUT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// Fixture vault
// ---------------------------------------------------------------------------

/// A committed fixture vault under `tests/e2e/vaults/<name>`.
pub fn fixture_vault(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/e2e/vaults")
        .join(name)
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A private, writable copy of the fixture vault (tests mutate files).
pub struct TempVault {
    pub root: PathBuf,
    pub home: PathBuf,
    base: PathBuf,
}

impl TempVault {
    /// Copy of the study vault.
    pub fn new(name: &str) -> TempVault {
        TempVault::from_fixture("study", name)
    }

    /// Copy of `tests/e2e/vaults/<fixture>`; `name` labels the temp dir.
    pub fn from_fixture(fixture: &str, name: &str) -> TempVault {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "e2e-{}-{}-{}-{}",
            fixture,
            name,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("vault");
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        copy_dir(&fixture_vault(fixture), &root);
        let root = root.canonicalize().unwrap();
        let home = home.canonicalize().unwrap();
        TempVault { root, home, base }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap_or_else(|e| panic!("reading {rel}: {e}"))
    }

    pub fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    pub fn uri(&self, rel: &str) -> String {
        Url::from_file_path(self.path(rel)).unwrap().to_string()
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        if std::env::var_os("E2E_KEEP").is_none() && !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// Text utilities
// ---------------------------------------------------------------------------

/// (line, character) of the first occurrence of `needle`, in chars.
pub fn pos_of(text: &str, needle: &str) -> (u32, u32) {
    let byte = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not found in text"));
    byte_to_pos(text, byte)
}

/// (line, character) of the n-th (0-based) occurrence of `needle`.
pub fn pos_of_nth(text: &str, needle: &str, n: usize) -> (u32, u32) {
    let (byte, _) = text
        .match_indices(needle)
        .nth(n)
        .unwrap_or_else(|| panic!("occurrence {n} of {needle:?} not found"));
    byte_to_pos(text, byte)
}

pub fn byte_to_pos(text: &str, byte: usize) -> (u32, u32) {
    let before = &text[..byte];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let character = text[line_start..byte].chars().count() as u32;
    (line, character)
}

/// LSP range JSON covering the first occurrence of `needle`.
pub fn range_of(text: &str, needle: &str) -> Value {
    range_of_nth(text, needle, 0)
}

pub fn range_of_nth(text: &str, needle: &str, n: usize) -> Value {
    let (l, c) = pos_of_nth(text, needle, n);
    assert!(!needle.contains('\n'));
    range(l, c, l, c + needle.chars().count() as u32)
}

pub fn range(sl: u32, sc: u32, el: u32, ec: u32) -> Value {
    json!({"start": {"line": sl, "character": sc}, "end": {"line": el, "character": ec}})
}

pub fn position(l: u32, c: u32) -> Value {
    json!({"line": l, "character": c})
}

fn pos_to_offset(lines: &[Vec<char>], line: usize, ch: usize) -> usize {
    // Clamp like editors do: past-the-end lines go to EOF, past-the-end
    // characters go to the end of the line (before its newline).
    if line >= lines.len() {
        return lines.iter().map(|l| l.len()).sum();
    }
    let before: usize = lines[..line].iter().map(|l| l.len()).sum();
    let l = &lines[line];
    let content_len = if l.last() == Some(&'\n') {
        l.len() - 1
    } else {
        l.len()
    };
    before + ch.min(content_len)
}

fn split_lines_keep(text: &str) -> Vec<Vec<char>> {
    let mut lines = vec![];
    let mut cur = vec![];
    for c in text.chars() {
        cur.push(c);
        if c == '\n' {
            lines.push(std::mem::take(&mut cur));
        }
    }
    lines.push(cur);
    lines
}

/// Apply LSP `TextEdit`s. Rejects inverted ranges (start after end), which the
/// LSP spec does not allow.
pub fn apply_text_edits(text: &str, edits: &[Value]) -> Result<String, String> {
    let lines = split_lines_keep(text);
    let mut spans = vec![];
    for e in edits {
        let r = &e["range"];
        let (sl, sc) = (
            r["start"]["line"].as_u64().unwrap(),
            r["start"]["character"].as_u64().unwrap(),
        );
        let (el, ec) = (
            r["end"]["line"].as_u64().unwrap(),
            r["end"]["character"].as_u64().unwrap(),
        );
        if (sl, sc) > (el, ec) {
            return Err(format!("inverted range in edit {e}"));
        }
        let s = pos_to_offset(&lines, sl as usize, sc as usize);
        let t = pos_to_offset(&lines, el as usize, ec as usize);
        spans.push((s, t, e["newText"].as_str().unwrap().to_string()));
    }
    spans.sort_by(|a, b| b.0.cmp(&a.0));
    let mut chars: Vec<char> = text.chars().collect();
    for (s, t, new) in spans {
        chars.splice(s..t, new.chars());
    }
    Ok(chars.into_iter().collect())
}

/// Expand an LSP snippet to plain text the way an editor would on accept
/// (placeholders keep their default text, tabstops vanish).
pub fn expand_snippet(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                out.push(chars[i + 1]);
                i += 2;
            }
            '$' if i + 1 < chars.len() && chars[i + 1] == '{' => {
                // ${n:default} or ${n}
                let mut j = i + 2;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ':' {
                    let mut depth = 1;
                    let mut k = j + 1;
                    let start = k;
                    while k < chars.len() {
                        if chars[k] == '{' {
                            depth += 1
                        }
                        if chars[k] == '}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        k += 1;
                    }
                    out.push_str(&expand_snippet(&chars[start..k].iter().collect::<String>()));
                    i = k + 1;
                } else {
                    // ${n}
                    while j < chars.len() && chars[j] != '}' {
                        j += 1;
                    }
                    i = j + 1;
                }
            }
            '$' if i + 1 < chars.len() && chars[i + 1].is_ascii_digit() => {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Apply a completion item the way an editor does: its `textEdit` (snippet
/// expanded) or, failing that, insert its `insertText`/`label` at `cursor`.
pub fn apply_completion(text: &str, item: &Value, cursor: (u32, u32)) -> String {
    let snippet = item["insertTextFormat"] == json!(2);
    if let Some(edit) = item.get("textEdit").filter(|e| !e.is_null()) {
        let mut edit = edit.clone();
        let new_text = edit["newText"].as_str().unwrap().to_string();
        edit["newText"] = json!(if snippet {
            expand_snippet(&new_text)
        } else {
            new_text
        });
        apply_text_edits(text, &[edit]).unwrap()
    } else {
        let insert = item["insertText"]
            .as_str()
            .or(item["label"].as_str())
            .unwrap();
        let e = json!({"range": range(cursor.0, cursor.1, cursor.0, cursor.1), "newText": insert});
        apply_text_edits(text, &[e]).unwrap()
    }
}

// ---------------------------------------------------------------------------
// Server process + JSON-RPC
// ---------------------------------------------------------------------------

#[derive(Default)]
struct State {
    responses: HashMap<i64, Value>,
    /// uri -> latest published diagnostics
    diagnostics: HashMap<String, Value>,
    diag_seq: u64,
    logs: Vec<String>,
    /// "Update Vault Done" log messages seen (one per didOpen/didChange).
    updates_done: usize,
    /// didOpen/didChange notifications sent that will produce one.
    updates_expected: usize,
    /// `$/progress` end notifications (one per vault reconstruction).
    rebuilds_done: usize,
    rebuilds_expected: usize,
    show_documents: Vec<Value>,
    apply_edits: Vec<Value>,
    semantic_refreshes: usize,
    registrations: Vec<Value>,
    /// Open buffers: uri -> (text, version)
    docs: HashMap<String, (String, i64)>,
    exited: bool,
}

struct Inner {
    stdin: Mutex<ChildStdin>,
    state: Mutex<State>,
    cv: Condvar,
}

impl Inner {
    fn send(&self, msg: &Value) {
        let body = serde_json::to_string(msg).unwrap();
        let mut stdin = self.stdin.lock().unwrap();
        // A dead server shows up as a timeout in the waiting helpers.
        let _ = write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body);
        let _ = stdin.flush();
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn wait<T>(
        &self,
        what: &str,
        timeout: Duration,
        mut f: impl FnMut(&mut State) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock().unwrap();
        loop {
            if let Some(v) = f(&mut st) {
                return v;
            }
            let now = Instant::now();
            if now >= deadline {
                let tail = st.logs.iter().rev().take(15).cloned().collect::<Vec<_>>();
                panic!(
                    "timed out waiting for {what} (server exited: {}); last logs: {tail:#?}",
                    st.exited
                );
            }
            st = self.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }

    /// The editor applies a `WorkspaceEdit`: open buffers are edited (and
    /// saved), other files are edited on disk; resource operations hit the
    /// disk. Returns file-system events for `didChangeWatchedFiles`.
    fn apply_workspace_edit(&self, root: &Path, edit: &Value) -> Result<Vec<Value>, String> {
        let mut fs_events = vec![];
        let mut changed_docs = vec![];
        let text_edit = |uri: &str,
                         edits: &[Value],
                         fs_events: &mut Vec<Value>,
                         changed: &mut Vec<String>|
         -> Result<(), String> {
            let path = Url::parse(uri).unwrap().to_file_path().unwrap();
            let open = self.state.lock().unwrap().docs.get(uri).cloned();
            match open {
                Some((text, version)) => {
                    let new = apply_text_edits(&text, edits)?;
                    std::fs::write(&path, &new).unwrap();
                    self.state
                        .lock()
                        .unwrap()
                        .docs
                        .insert(uri.to_string(), (new, version + 1));
                    changed.push(uri.to_string());
                }
                None => {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    let new = apply_text_edits(&text, edits)?;
                    std::fs::write(&path, &new).unwrap();
                    fs_events.push(json!({"uri": uri, "type": 2}));
                }
            }
            Ok(())
        };
        if let Some(changes) = edit.get("changes").and_then(|c| c.as_object()) {
            for (uri, edits) in changes {
                text_edit(
                    uri,
                    edits.as_array().unwrap(),
                    &mut fs_events,
                    &mut changed_docs,
                )?;
            }
        }
        if let Some(ops) = edit.get("documentChanges").and_then(|c| c.as_array()) {
            for op in ops {
                match op.get("kind").and_then(|k| k.as_str()) {
                    Some("create") => {
                        let uri = op["uri"].as_str().unwrap();
                        let path = Url::parse(uri).unwrap().to_file_path().unwrap();
                        let overwrite = op["options"]["overwrite"].as_bool().unwrap_or(false);
                        let ignore = op["options"]["ignoreIfExists"].as_bool().unwrap_or(false);
                        if path.exists() && !overwrite {
                            if !ignore {
                                return Err(format!("create: {uri} already exists"));
                            }
                        } else {
                            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                            std::fs::write(&path, "").unwrap();
                            fs_events.push(json!({"uri": uri, "type": 1}));
                        }
                    }
                    Some("rename") => {
                        let old = op["oldUri"].as_str().unwrap();
                        let new = op["newUri"].as_str().unwrap();
                        let op_ = Url::parse(old).unwrap().to_file_path().unwrap();
                        let np = Url::parse(new).unwrap().to_file_path().unwrap();
                        std::fs::create_dir_all(np.parent().unwrap()).unwrap();
                        std::fs::rename(&op_, &np).map_err(|e| format!("rename {old}: {e}"))?;
                        let mut st = self.state.lock().unwrap();
                        if let Some(doc) = st.docs.remove(old) {
                            st.docs.insert(new.to_string(), doc);
                        }
                        fs_events.push(json!({"uri": old, "type": 3}));
                        fs_events.push(json!({"uri": new, "type": 1}));
                    }
                    Some("delete") => {
                        let uri = op["uri"].as_str().unwrap();
                        let path = Url::parse(uri).unwrap().to_file_path().unwrap();
                        std::fs::remove_file(&path).map_err(|e| format!("delete {uri}: {e}"))?;
                        fs_events.push(json!({"uri": uri, "type": 3}));
                    }
                    _ => {
                        let uri = op["textDocument"]["uri"].as_str().unwrap();
                        text_edit(
                            uri,
                            op["edits"].as_array().unwrap(),
                            &mut fs_events,
                            &mut changed_docs,
                        )?;
                    }
                }
            }
        }
        let _ = root;
        // Tell the server about edited open buffers.
        for uri in changed_docs {
            let (text, version) = self.state.lock().unwrap().docs[&uri].clone();
            self.state.lock().unwrap().updates_expected += 1;
            self.notify(
                "textDocument/didChange",
                json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
            );
        }
        Ok(fs_events)
    }
}

pub struct Server {
    inner: Arc<Inner>,
    child: Child,
    next_id: i64,
    pub vault: TempVault,
}

pub struct Options {
    pub semantic_tokens: bool,
    /// Written to `.moxide.toml` in the vault root before start.
    pub config: Option<&'static str>,
    /// Fixture vault name under tests/e2e/vaults (default "study").
    pub fixture: &'static str,
    /// Written to the isolated `$HOME/.config/moxide/settings.toml` (the
    /// global settings file) before start.
    pub global_config: Option<&'static str>,
    /// Advertise `window.showDocument` support (default true).
    pub show_document: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            semantic_tokens: true,
            config: None,
            fixture: "study",
            global_config: None,
            show_document: true,
        }
    }
}

/// The workspace edit a code action applies: its `edit`, or, for a
/// note-creating action that opens the note (#491), the edit carried as the
/// second argument of its `moxide.openNote` command.
pub fn action_edit(action: &Value) -> Value {
    match action.get("edit") {
        Some(edit) if !edit.is_null() => edit.clone(),
        _ => action["command"]["arguments"][1].clone(),
    }
}

impl Server {
    /// Server on a fresh copy of the study vault.
    pub fn start(name: &str) -> Server {
        Server::start_with(name, Options::default())
    }

    /// Server on a fresh copy of `tests/e2e/vaults/<fixture>`.
    pub fn start_fixture(fixture: &'static str, name: &str) -> Server {
        Server::start_with(
            name,
            Options {
                fixture,
                ..Options::default()
            },
        )
    }

    pub fn start_with(name: &str, opts: Options) -> Server {
        let vault = TempVault::from_fixture(opts.fixture, name);
        if let Some(cfg) = opts.config {
            vault.write(".moxide.toml", cfg);
        }
        if let Some(cfg) = opts.global_config {
            let dir = vault.home.join(".config").join("moxide");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("settings.toml"), cfg).unwrap();
        }
        Server::spawn(vault, opts)
    }

    pub fn spawn(vault: TempVault, opts: Options) -> Server {
        // E2E_SERVER_BIN runs the suite against another build (e.g. an
        // unmerged fix branch) instead of this crate's binary.
        let bin = std::env::var_os("E2E_SERVER_BIN")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")));
        let mut child = Command::new(bin)
            .current_dir(&vault.root)
            // Isolate from the developer's ~/.config/moxide/settings.
            .env("HOME", &vault.home)
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn markdown-oxide");

        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let inner = Arc::new(Inner {
            stdin: Mutex::new(stdin),
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
        });

        let reader_inner = inner.clone();
        let root = vault.root.clone();
        std::thread::spawn(move || reader_loop(reader_inner, stdout, root));

        let mut server = Server {
            inner,
            child,
            next_id: 1,
            vault,
        };

        let mut text_document = json!({
            "completion": {"completionItem": {"snippetSupport": true}},
            "hover": {"contentFormat": ["markdown", "plaintext"]},
        });
        if opts.semantic_tokens {
            text_document["semanticTokens"] = json!({
                "requests": {"full": true},
                "tokenTypes": ["decorator", "comment"],
                "tokenModifiers": ["declaration", "deprecated"],
                "formats": ["relative"],
            });
        }
        let root_uri = Url::from_directory_path(&server.vault.root)
            .unwrap()
            .to_string();
        let init = server.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "capabilities": {
                    "textDocument": text_document,
                    "workspace": {
                        "applyEdit": true,
                        "workspaceEdit": {"documentChanges": true, "resourceOperations": ["create", "rename", "delete"]},
                        "didChangeWatchedFiles": {"dynamicRegistration": true},
                        "semanticTokens": {"refreshSupport": true},
                    },
                    "window": {"showDocument": {"support": opts.show_document}, "workDoneProgress": true},
                },
            }),
        );
        assert!(init.get("error").is_none(), "initialize failed: {init}");
        server.inner.notify("initialized", json!({}));
        server
    }

    pub fn root(&self) -> &Path {
        &self.vault.root
    }

    pub fn uri(&self, rel: &str) -> String {
        self.vault.uri(rel)
    }

    /// Raw request; returns the whole response object (with `result` or `error`).
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.inner
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.inner
            .wait(&format!("response to {method}"), TIMEOUT, |st| {
                st.responses.remove(&id)
            })
    }

    /// Request that must succeed; returns `result`.
    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let resp = self.request(method, params);
        assert!(resp.get("error").is_none(), "{method} failed: {resp}");
        resp["result"].clone()
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.inner.notify(method, params);
    }

    // -- documents ---------------------------------------------------------

    /// Open a file with its on-disk text (or `text`, for new buffers).
    pub fn open(&mut self, rel: &str) -> String {
        let text = std::fs::read_to_string(self.vault.path(rel)).unwrap_or_default();
        self.open_with(rel, &text);
        text
    }

    pub fn open_with(&mut self, rel: &str, text: &str) {
        let uri = self.uri(rel);
        {
            let mut st = self.inner.state.lock().unwrap();
            st.docs.insert(uri.clone(), (text.to_string(), 1));
            st.updates_expected += 1;
        }
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "markdown", "version": 1, "text": text}}),
        );
        self.settle();
    }

    pub fn close(&mut self, rel: &str) {
        let uri = self.uri(rel);
        self.inner.state.lock().unwrap().docs.remove(&uri);
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    pub fn text(&self, rel: &str) -> String {
        self.inner.state.lock().unwrap().docs[&self.uri(rel)]
            .0
            .clone()
    }

    /// Replace the whole buffer (full sync, which the server advertises).
    pub fn change(&mut self, rel: &str, text: &str) {
        let uri = self.uri(rel);
        let version = {
            let mut st = self.inner.state.lock().unwrap();
            st.updates_expected += 1;
            let doc = st.docs.get_mut(&uri).expect("document not open");
            doc.0 = text.to_string();
            doc.1 += 1;
            doc.1
        };
        self.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
        );
        self.settle();
    }

    /// Write the buffer to disk (`:w`). The server has no didSave handler;
    /// this only matters for features that read the disk (file mtimes).
    pub fn save(&self, rel: &str) {
        std::fs::write(self.vault.path(rel), self.text(rel)).unwrap();
    }

    /// Type `s` one character at a time at `at` (line, char). After each
    /// keystroke the buffer is synced and `on_key(server, text_so_far, cursor)`
    /// runs, like an editor requesting completions as you type.
    pub fn type_text(
        &mut self,
        rel: &str,
        at: (u32, u32),
        s: &str,
        mut on_key: impl FnMut(&mut Server, &str, (u32, u32)),
    ) -> (u32, u32) {
        let mut cursor = at;
        for ch in s.chars() {
            let text = self.text(rel);
            let edit = json!({"range": range(cursor.0, cursor.1, cursor.0, cursor.1), "newText": ch.to_string()});
            let new = apply_text_edits(&text, &[edit]).unwrap();
            cursor = if ch == '\n' {
                (cursor.0 + 1, 0)
            } else {
                (cursor.0, cursor.1 + 1)
            };
            self.change(rel, &new);
            on_key(self, &new, cursor);
        }
        cursor
    }

    /// Wait until the server has processed every didOpen/didChange we sent
    /// and every vault rebuild we triggered.
    pub fn settle(&self) {
        self.inner.wait("vault update", TIMEOUT, |st| {
            (st.updates_done >= st.updates_expected && st.rebuilds_done >= st.rebuilds_expected)
                .then_some(())
        });
    }

    /// Editor-side file watcher: report file-system changes.
    pub fn watched_files_changed(&mut self, changes: Vec<Value>) {
        if changes.is_empty() {
            return;
        }
        self.inner.state.lock().unwrap().rebuilds_expected += 1;
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": changes}),
        );
        self.settle();
    }

    /// Apply a `WorkspaceEdit` as the editor would, then notify the server
    /// (didChange for open buffers, didChangeWatchedFiles for disk changes).
    pub fn apply_edit(&mut self, edit: &Value) -> Result<(), String> {
        let events = self
            .inner
            .apply_workspace_edit(&self.vault.root.clone(), edit)?;
        self.settle();
        self.watched_files_changed(events);
        Ok(())
    }

    // -- LSP requests ------------------------------------------------------

    fn tdp(&self, rel: &str, pos: (u32, u32)) -> Value {
        json!({"textDocument": {"uri": self.uri(rel)}, "position": position(pos.0, pos.1)})
    }

    /// textDocument/completion; returns the item list (asserting `isIncomplete`).
    /// Apply a code action as an editor does: its `edit` first, then its
    /// `command` via `workspace/executeCommand` (for `moxide.openNote` the
    /// server then sends `workspace/applyEdit`, answered by the reader thread).
    pub fn apply_action(&mut self, action: &Value) -> Result<(), String> {
        if let Some(edit) = action.get("edit").filter(|e| !e.is_null()) {
            self.apply_edit(edit)?;
        }
        if let Some(cmd) = action.get("command").filter(|c| !c.is_null()) {
            let args = cmd["arguments"].as_array().cloned().unwrap_or_default();
            let resp = self.execute_command(cmd["command"].as_str().unwrap(), args);
            if let Some(err) = resp.get("error") {
                return Err(err.to_string());
            }
        }
        Ok(())
    }

    pub fn completion(&mut self, rel: &str, pos: (u32, u32)) -> Vec<Value> {
        let res = self.call("textDocument/completion", self.tdp(rel, pos));
        match res {
            Value::Null => vec![],
            Value::Array(items) => items,
            obj => obj["items"].as_array().cloned().unwrap_or_default(),
        }
    }

    pub fn hover(&mut self, rel: &str, pos: (u32, u32)) -> Value {
        self.call("textDocument/hover", self.tdp(rel, pos))
    }

    pub fn definition(&mut self, rel: &str, pos: (u32, u32)) -> Value {
        self.call("textDocument/definition", self.tdp(rel, pos))
    }

    pub fn references(&mut self, rel: &str, pos: (u32, u32)) -> Value {
        let mut p = self.tdp(rel, pos);
        p["context"] = json!({"includeDeclaration": true});
        self.call("textDocument/references", p)
    }

    pub fn rename(&mut self, rel: &str, pos: (u32, u32), new_name: &str) -> Value {
        let mut p = self.tdp(rel, pos);
        p["newName"] = json!(new_name);
        self.call("textDocument/rename", p)
    }

    pub fn code_actions(&mut self, rel: &str, pos: (u32, u32)) -> Vec<Value> {
        let r = range(pos.0, pos.1, pos.0, pos.1);
        let res = self.call(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": self.uri(rel)}, "range": r, "context": {"diagnostics": []}}),
        );
        res.as_array().cloned().unwrap_or_default()
    }

    pub fn code_lens(&mut self, rel: &str) -> Vec<Value> {
        let res = self.call(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": self.uri(rel)}}),
        );
        res.as_array().cloned().unwrap_or_default()
    }

    pub fn document_symbols(&mut self, rel: &str) -> Value {
        self.call(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": self.uri(rel)}}),
        )
    }

    pub fn workspace_symbols(&mut self, query: &str) -> Vec<Value> {
        let res = self.call("workspace/symbol", json!({"query": query}));
        res.as_array().cloned().unwrap_or_default()
    }

    pub fn semantic_tokens(&mut self, rel: &str) -> Value {
        self.call(
            "textDocument/semanticTokens/full",
            json!({"textDocument": {"uri": self.uri(rel)}}),
        )
    }

    pub fn inlay_hints(&mut self, rel: &str, lines: u32) -> Value {
        self.call(
            "textDocument/inlayHint",
            json!({"textDocument": {"uri": self.uri(rel)}, "range": range(0, 0, lines, 0)}),
        )
    }

    pub fn execute_command(&mut self, command: &str, args: Vec<Value>) -> Value {
        let resp = self.request(
            "workspace/executeCommand",
            json!({"command": command, "arguments": args}),
        );
        self.settle();
        resp
    }

    // -- observed server-to-client traffic --------------------------------

    /// Wait until the latest diagnostics published for `rel` satisfy `pred`.
    pub fn wait_diagnostics(
        &self,
        rel: &str,
        what: &str,
        pred: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let uri = self.uri(rel);
        self.inner
            .wait(&format!("diagnostics for {rel}: {what}"), TIMEOUT, |st| {
                let d = st.diagnostics.get(&uri)?.as_array()?.clone();
                pred(&d).then_some(d)
            })
    }

    pub fn latest_diagnostics(&self, rel: &str) -> Option<Vec<Value>> {
        let uri = self.uri(rel);
        self.inner
            .state
            .lock()
            .unwrap()
            .diagnostics
            .get(&uri)
            .and_then(|d| d.as_array().cloned())
    }

    pub fn diagnostics_seq(&self) -> u64 {
        self.inner.state.lock().unwrap().diag_seq
    }

    /// Wait for at least one diagnostics publication after `seq`.
    pub fn wait_diagnostics_after(&self, seq: u64) {
        self.inner.wait("a diagnostics publication", TIMEOUT, |st| {
            (st.diag_seq > seq).then_some(())
        });
    }

    pub fn show_documents(&self) -> Vec<Value> {
        self.inner.state.lock().unwrap().show_documents.clone()
    }

    pub fn applied_edits(&self) -> Vec<Value> {
        self.inner.state.lock().unwrap().apply_edits.clone()
    }

    pub fn semantic_refreshes(&self) -> usize {
        self.inner.state.lock().unwrap().semantic_refreshes
    }

    pub fn registrations(&self) -> Vec<Value> {
        self.inner.state.lock().unwrap().registrations.clone()
    }

    /// Is the server process still running?
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Number of completed vault updates ("Update Vault Done" logs) so far.
    pub fn updates_done(&self) -> usize {
        self.inner.state.lock().unwrap().updates_done
    }

    /// Wait until more than `before` vault updates have completed or the server
    /// exits (stdout closed). Returns true if it exited.
    pub fn wait_update_or_exit(&self, before: usize, timeout: Duration) -> bool {
        self.inner
            .wait("a vault update or server exit", timeout, |st| {
                if st.updates_done > before {
                    Some(false)
                } else if st.exited {
                    Some(true)
                } else {
                    None
                }
            })
    }

    pub fn wait_exit(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// Send a request without waiting; returns its id.
    pub fn send_request(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.inner
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    pub fn try_response(&self, id: i64, timeout: Duration) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        let mut st = self.inner.state.lock().unwrap();
        loop {
            if let Some(v) = st.responses.remove(&id) {
                return Some(v);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            st = self.inner.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // markdown-oxide exits inside its shutdown handler without replying,
        // so don't wait for the response; just give it a moment to exit.
        if self.alive() {
            let id = self.next_id;
            self.inner
                .send(&json!({"jsonrpc": "2.0", "id": id, "method": "shutdown"}));
            self.inner.notify("exit", json!(null));
            if self.wait_exit(Duration::from_secs(3)).is_none() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

fn reader_loop(inner: Arc<Inner>, stdout: std::process::ChildStdout, root: PathBuf) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    inner.state.lock().unwrap().exited = true;
                    inner.cv.notify_all();
                    return;
                }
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
            inner.state.lock().unwrap().exited = true;
            inner.cv.notify_all();
            return;
        }
        let msg: Value = serde_json::from_slice(&body).unwrap();
        handle_message(&inner, &root, msg);
        inner.cv.notify_all();
    }
}

fn handle_message(inner: &Arc<Inner>, root: &Path, msg: Value) {
    let method = msg.get("method").and_then(|m| m.as_str()).map(String::from);
    let id = msg.get("id").cloned();
    match (method.as_deref(), id) {
        // Response to one of our requests.
        (None, Some(id)) => {
            if let Some(id) = id.as_i64() {
                inner.state.lock().unwrap().responses.insert(id, msg);
            }
        }
        // Server-to-client request: answer it like an editor would.
        (Some(method), Some(id)) => {
            let result = match method {
                "workspace/applyEdit" => {
                    let edit = msg["params"]["edit"].clone();
                    inner.state.lock().unwrap().apply_edits.push(edit.clone());
                    match inner.apply_workspace_edit(root, &edit) {
                        Ok(events) => {
                            if !events.is_empty() {
                                inner.state.lock().unwrap().rebuilds_expected += 1;
                                inner.notify(
                                    "workspace/didChangeWatchedFiles",
                                    json!({"changes": events}),
                                );
                            }
                            json!({"applied": true})
                        }
                        Err(e) => json!({"applied": false, "failureReason": e}),
                    }
                }
                "window/showDocument" => {
                    inner
                        .state
                        .lock()
                        .unwrap()
                        .show_documents
                        .push(msg["params"].clone());
                    json!({"success": true})
                }
                "workspace/semanticTokens/refresh" => {
                    inner.state.lock().unwrap().semantic_refreshes += 1;
                    Value::Null
                }
                "client/registerCapability" => {
                    inner
                        .state
                        .lock()
                        .unwrap()
                        .registrations
                        .push(msg["params"].clone());
                    Value::Null
                }
                _ => Value::Null, // window/workDoneProgress/create etc.
            };
            inner.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
        (Some("textDocument/publishDiagnostics"), None) => {
            let mut st = inner.state.lock().unwrap();
            st.diag_seq += 1;
            let uri = msg["params"]["uri"].as_str().unwrap().to_string();
            st.diagnostics
                .insert(uri, msg["params"]["diagnostics"].clone());
        }
        (Some("window/logMessage"), None) => {
            let text = msg["params"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let mut st = inner.state.lock().unwrap();
            if text == "Update Vault Done" {
                st.updates_done += 1;
            }
            st.logs.push(text);
        }
        (Some("$/progress"), None) => {
            if msg["params"]["value"]["kind"] == json!("end") {
                inner.state.lock().unwrap().rebuilds_done += 1;
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Result helpers
// ---------------------------------------------------------------------------

pub fn labels(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|i| i["label"].as_str().unwrap().to_string())
        .collect()
}

pub fn find_item<'a>(items: &'a [Value], label: &str) -> &'a Value {
    items
        .iter()
        .find(|i| i["label"] == json!(label))
        .unwrap_or_else(|| panic!("no completion item {label:?} in {:?}", labels(items)))
}

/// Locations as sorted (relative path, range) pairs, for order-insensitive
/// comparison (the server orders references by file mtime).
pub fn locations(server: &Server, v: &Value) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = v
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|l| {
            let path = Url::parse(l["uri"].as_str().unwrap())
                .unwrap()
                .to_file_path()
                .unwrap();
            let rel = path
                .strip_prefix(server.root())
                .unwrap()
                .to_string_lossy()
                .to_string();
            (rel, l["range"].clone())
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    out
}

pub fn loc(rel: &str, range: Value) -> (String, Value) {
    (rel.to_string(), range)
}

/// Every occurrence of each needle in every vault file, as sorted locations:
/// the expected answer for reference queries.
pub fn occurrences(server: &Server, needles: &[&str]) -> Vec<(String, Value)> {
    let mut out = vec![];
    for entry in walk(server.root()) {
        let rel = entry
            .strip_prefix(server.root())
            .unwrap()
            .to_string_lossy()
            .to_string();
        let text = std::fs::read_to_string(&entry).unwrap();
        for needle in needles {
            for (i, _) in text.match_indices(needle).enumerate() {
                out.push((rel.clone(), range_of_nth(&text, needle, i)));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    out
}

pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            out.extend(walk(&p));
        } else if p.extension().is_some_and(|e| e == "md") {
            out.push(p);
        }
    }
    out.sort();
    out
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

// ---------------------------------------------------------------------------
// Backlinks section (hover contents and completion documentation)
// ---------------------------------------------------------------------------
//
// rewrite/v2 changed this section on purpose (REWRITE.md "Behaviour
// differences", Hover): backlinks are grouped by note, notes oldest first
// (daily-note date from the file name when it parses with the daily format,
// else the file mtime), lines in file order, at most the 20 newest lines.
// Each line is the source line trimmed, a leading list marker (`- `, `* `,
// `+ `) stripped, rendered as `- {line}`; each group is
// `### {note rel path without .md}\n\n{items}`, groups joined by a blank line.
// Hover on a reference leaves the hovered link out. `main` printed flat
// "- `note`: `line\n`" rows, newest note first, including the hovered link.

/// Separator between the preview and the backlinks section.
pub const BACKLINKS_SEP: &str = "\n\n`...`\n\n---\n\n# Backlinks\n\n";

/// Maximum number of backlink lines the server shows.
pub const MAX_BACKLINKS: usize = 20;

/// One backlink item as v2 renders it from a source line (newline optional).
pub fn backlink_line(line: &str) -> String {
    let line = line.trim();
    let line = ["- ", "* ", "+ "]
        .iter()
        .find_map(|m| line.strip_prefix(m))
        .unwrap_or(line);
    format!("- {line}")
}

/// The backlinks section for groups already in display order: each group is
/// (note rel path without `.md`, its source lines in file order). Empty:
/// "No Backlinks".
pub fn backlink_groups<N: AsRef<str>, L: AsRef<str>>(groups: &[(N, Vec<L>)]) -> String {
    if groups.is_empty() {
        return "No Backlinks".to_string();
    }
    groups
        .iter()
        .map(|(note, lines)| {
            assert!(!lines.is_empty(), "empty backlink group {}", note.as_ref());
            let items: Vec<String> = lines.iter().map(|l| backlink_line(l.as_ref())).collect();
            format!("### {}\n\n{}", note.as_ref(), items.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Parse a backlinks section back into (note, items) groups; items keep their
/// `- ` prefix. "No Backlinks" gives no groups. Panics on any other layout.
pub fn parse_backlinks(section: &str) -> Vec<(String, Vec<String>)> {
    if section == "No Backlinks" {
        return vec![];
    }
    section
        .split("\n\n### ")
        .enumerate()
        .map(|(i, group)| {
            let group = if i == 0 {
                group
                    .strip_prefix("### ")
                    .unwrap_or_else(|| panic!("backlinks section layout: {section:?}"))
            } else {
                group
            };
            let (note, items) = group
                .split_once("\n\n")
                .unwrap_or_else(|| panic!("backlink group layout: {group:?}"));
            let items: Vec<String> = items.split('\n').map(str::to_string).collect();
            for item in &items {
                assert!(item.starts_with("- "), "backlink item layout: {item:?}");
            }
            (note.to_string(), items)
        })
        .collect()
}

/// Age key of a note as v2 orders backlinks: midnight UTC of the daily-note
/// date in the file stem if it parses with `dailynote`, else the file's mtime
/// on disk in seconds (a file not on disk counts as newest).
pub fn note_age(root: &Path, rel: &str, dailynote: &str) -> i64 {
    let stem = Path::new(rel).file_stem().unwrap().to_string_lossy();
    if let Ok(date) = chrono::NaiveDate::parse_from_str(&stem, dailynote) {
        return date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
    }
    std::fs::metadata(root.join(rel))
        .and_then(|m| m.modified())
        .map(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(i64::MAX)
        })
        .unwrap_or(i64::MAX)
}

/// The expected backlinks section for references at `locs` (rel path with
/// `.md`, 0-based line of the reference; one entry per reference, so two links
/// on one line give two items), with the default daily format `%Y-%m-%d`:
/// the 20 newest lines, notes oldest first, file order within a note. Line
/// text is read from disk.
pub fn expected_backlinks(root: &Path, locs: &[(String, u32)]) -> String {
    expected_backlinks_with(root, locs, "%Y-%m-%d")
}

/// `expected_backlinks` with an explicit daily-note format.
pub fn expected_backlinks_with(root: &Path, locs: &[(String, u32)], dailynote: &str) -> String {
    let lines: Vec<(String, u32, String)> = locs
        .iter()
        .map(|(rel, line)| {
            let text = std::fs::read_to_string(root.join(rel)).unwrap();
            let l = text.split_inclusive('\n').nth(*line as usize).unwrap();
            (rel.clone(), *line, l.to_string())
        })
        .collect();
    order_backlinks(root, &lines, dailynote)
}

/// The backlinks section for explicit (rel path with `.md`, 0-based line,
/// line text) entries, e.g. lines of unsaved buffers: ordered by note age
/// (see `note_age`, mtime read from disk), then path, then line; the 20
/// newest kept; grouped by note.
pub fn order_backlinks(root: &Path, lines: &[(String, u32, String)], dailynote: &str) -> String {
    let mut keyed: Vec<(i64, &str, u32, &str)> = lines
        .iter()
        .map(|(rel, line, text)| {
            (
                note_age(root, rel, dailynote),
                rel.as_str(),
                *line,
                text.as_str(),
            )
        })
        .collect();
    keyed.sort();
    let skip = keyed.len().saturating_sub(MAX_BACKLINKS);
    let mut groups: Vec<(String, Vec<&str>)> = vec![];
    for (_, rel, _, text) in keyed.into_iter().skip(skip) {
        let note = rel.trim_end_matches(".md").to_string();
        match groups.last_mut() {
            Some((n, texts)) if *n == note => texts.push(text),
            _ => groups.push((note, vec![text])),
        }
    }
    backlink_groups(&groups)
}
