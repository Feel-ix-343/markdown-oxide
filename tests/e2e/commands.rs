//! workspace/executeCommand: daily-note jumps, code-lens findReferences,
//! apply_edits, unknown commands; and shutdown.

#[allow(unused_imports)]
use crate::harness::*;
use crate::navigation::rel_of;
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};
use std::time::Duration;

fn day(d: NaiveDate) -> String {
    format!("{}.md", d.format("%Y-%m-%d"))
}

/// Run a command and check it opened (and created, empty) `expected_rel`.
fn assert_jump(s: &mut Server, command: &str, args: Vec<Value>, expected_rel: &str) {
    assert!(
        !s.vault.path(expected_rel).exists(),
        "{expected_rel} exists before {command}"
    );
    let before = s.show_documents().len();
    let resp = s.execute_command(command, args);
    assert!(resp.get("error").is_none(), "{command}: {resp}");
    assert_eq!(resp["result"], json!(true), "{command}");
    let shown = s.show_documents();
    assert_eq!(
        shown.len(),
        before + 1,
        "{command}: one window/showDocument"
    );
    assert_eq!(
        shown.last().unwrap(),
        &json!({"uri": s.uri(expected_rel), "external": false, "takeFocus": true}),
        "{command}"
    );
    assert_eq!(
        rel_of(s, shown.last().unwrap()["uri"].as_str().unwrap()),
        expected_rel
    );
    assert_eq!(
        s.vault.read(expected_rel),
        "",
        "{command}: new daily note is empty"
    );
}

#[test]
fn today_tomorrow_yesterday_create_daily_notes() {
    let mut s = Server::start("cmd_days");
    let t = today();
    assert_jump(&mut s, "today", vec![], &day(t));
    assert_jump(&mut s, "tomorrow", vec![], &day(t + Days::new(1)));
    assert_jump(&mut s, "yesterday", vec![], &day(t - Days::new(1)));
}

#[test]
fn jump_relative_directives() {
    let mut s = Server::start("cmd_jump");
    let t = today();
    assert_jump(&mut s, "jump", vec![json!("+2")], &day(t + Days::new(2)));
    assert_jump(&mut s, "jump", vec![json!("-3")], &day(t - Days::new(3)));
    assert_jump(&mut s, "jump", vec![json!("next")], &day(t + Days::new(1)));
    assert_jump(&mut s, "jump", vec![json!("prev")], &day(t - Days::new(1)));
    // No argument: today.
    assert_jump(&mut s, "jump", vec![], &day(t));
    // +1 / -1 again now that the files exist: shown, not recreated.
    s.vault.write(&day(t + Days::new(1)), "# kept\n");
    let resp = s.execute_command("jump", vec![json!("+1")]);
    assert_eq!(resp["result"], json!(true));
    assert_eq!(
        s.show_documents().last().unwrap()["uri"],
        json!(s.uri(&day(t + Days::new(1))))
    );
    assert_eq!(s.vault.read(&day(t + Days::new(1))), "# kept\n");
    let resp = s.execute_command("jump", vec![json!("-1")]);
    assert_eq!(resp["result"], json!(true));
    assert_eq!(
        s.show_documents().last().unwrap()["uri"],
        json!(s.uri(&day(t - Days::new(1))))
    );
}

#[test]
fn jump_does_not_overwrite_existing_notes() {
    let mut s = Server::start("cmd_existing");
    let t = today();
    let rel = day(t);
    s.vault.write(&rel, "# Today\n\nAlready written.\n");
    let resp = s.execute_command("today", vec![]);
    assert_eq!(resp["result"], json!(true));
    assert_eq!(
        s.show_documents().last().unwrap()["uri"],
        json!(s.uri(&rel))
    );
    assert_eq!(s.vault.read(&rel), "# Today\n\nAlready written.\n");
}

#[test]
fn find_references_command_shows_first_location() {
    let mut s = Server::start("cmd_findrefs");
    let f = s.open("Functor.md");
    let lenses = s.code_lens("Functor.md");
    let lens = lenses
        .iter()
        .find(|l| l["range"] == range_of(&f, "## Examples"))
        .expect("lens on ## Examples");
    let cmd = &lens["command"];
    assert_eq!(cmd["command"], "moxide.findReferences");
    let args = cmd["arguments"].as_array().unwrap().clone();
    let first = args[0]["locations"][0].clone();
    let resp = s.execute_command("moxide.findReferences", args);
    assert_eq!(resp["result"], Value::Null);
    let shown = s.show_documents();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0],
        json!({"uri": first["uri"], "external": false, "takeFocus": true, "selection": first["range"]})
    );
    assert_eq!(rel_of(&s, first["uri"].as_str().unwrap()), "2025-01-20.md");
    assert_eq!(first["range"], range(11, 21, 11, 41));

    // Without usable arguments nothing is shown.
    let resp = s.execute_command("moxide.findReferences", vec![json!({"bogus": 1})]);
    assert_eq!(resp["result"], Value::Null);
    assert_eq!(s.show_documents().len(), 1);
}

#[test]
fn find_references_resolves_lens_locations_omitted_for_size() {
    // #490: a lens embeds at most 500 locations. A tag repeated 510 times in
    // one note gets lenses with the exact count but no locations; the
    // locations come from moxide.referenceLocations / moxide.findReferences.
    let mut s = Server::start("cmd_lens_big");
    let n = 510;
    let text = format!("# Busy note #rare\n{}#rare\n", "line #busy\n".repeat(n));
    s.open_with("Busy.md", &text);
    let lenses = s.code_lens("Busy.md");
    let lens_at = |line: u32, character: u32| {
        lenses
            .iter()
            .find(|l| l["range"]["start"] == json!({"line": line, "character": character}))
            .unwrap_or_else(|| panic!("lens at {line}:{character}"))
            .clone()
    };

    let busy = lens_at(1, 5);
    assert_eq!(busy["command"]["title"], format!("{n} references"));
    let args = busy["command"]["arguments"].as_array().unwrap().clone();
    assert_eq!(args[0]["locations"], json!([]));
    assert_eq!(args[0]["kind"], "tag");

    let resp = s.execute_command("moxide.referenceLocations", args.clone());
    let mut got: Vec<(String, Value)> = resp["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (rel_of(&s, l["uri"].as_str().unwrap()), l["range"].clone()))
        .collect();
    got.sort_by_key(|(_, r)| r["start"]["line"].as_u64());
    let want: Vec<(String, Value)> = (1..=n as u32)
        .map(|line| ("Busy.md".to_string(), range(line, 5, line, 10)))
        .collect();
    assert_eq!(got, want);

    let resp = s.execute_command("moxide.findReferences", args);
    assert_eq!(resp["result"], Value::Null);
    let shown = s.show_documents();
    assert_eq!(shown.len(), 1);
    assert_eq!(rel_of(&s, shown[0]["uri"].as_str().unwrap()), "Busy.md");
    assert!(
        want.iter().any(|(_, r)| *r == shown[0]["selection"]),
        "{shown:?}"
    );

    // A small lens still embeds its locations: "#rare" on the heading line
    // resolves to the tag (2 uses), not the heading.
    let rare = lens_at(0, 12);
    assert_eq!(rare["command"]["title"], "2 references");
    let args = rare["command"]["arguments"].as_array().unwrap().clone();
    assert_eq!(args[0]["locations"].as_array().unwrap().len(), 2);
    assert_eq!(args[0]["kind"], "tag");
}

#[test]
fn unknown_command_is_invalid_params() {
    let mut s = Server::start("cmd_unknown");
    let resp = s.execute_command("frobnicate", vec![]);
    assert_eq!(resp["error"]["code"], json!(-32602));
    assert_eq!(
        resp["error"]["message"],
        json!("Unknown command: frobnicate")
    );
    assert!(s.show_documents().is_empty());
    // The server is still fine afterwards.
    let f = s.open("Functor.md");
    assert_eq!(
        s.definition(
            "Functor.md",
            (pos_of(&f, "[[Monoid]]").0, pos_of(&f, "[[Monoid]]").1 + 2)
        )[0]["range"],
        range(0, 0, 0, 1)
    );
}

#[test]
fn apply_edits_sends_workspace_apply_edit() {
    let mut s = Server::start("cmd_apply");
    let text = s.open("Functor.md");
    let line = pos_of(&text, "## Related").0;
    let uri = s.uri("Functor.md");
    let edit = json!({"changes": {uri.clone(): [{"range": range(line, 0, line, 0), "newText": "Added by command.\n\n"}]}});
    let resp = s.execute_command("apply_edits", vec![edit.clone()]);
    assert_eq!(resp["result"], Value::Null);
    assert_eq!(s.applied_edits(), vec![edit]);
    let new = s.text("Functor.md");
    assert!(new.contains("Added by command.\n\n## Related"));
    assert_eq!(s.vault.read("Functor.md"), new);
    // The server saw the change: the heading moved down two lines.
    let syms = s.document_symbols("Functor.md");
    assert_eq!(
        syms[0]["children"][4]["range"],
        range(line + 2, 0, line + 2, 10)
    );

    // Several edits in one command: applied in order; a non-edit is skipped.
    let other = s.uri("Monad.md");
    let e1 = json!({"changes": {other.clone(): [{"range": range(0, 0, 0, 0), "newText": "<!-- one -->\n"}]}});
    let e2 = json!({"documentChanges": [{"textDocument": {"uri": other, "version": null},
        "edits": [{"range": range(0, 0, 0, 0), "newText": "<!-- two -->\n"}]}]});
    s.execute_command("apply_edits", vec![e1.clone(), json!(42), e2.clone()]);
    assert_eq!(s.applied_edits()[1..], [e1, e2]);
    assert!(s
        .vault
        .read("Monad.md")
        .starts_with("<!-- two -->\n<!-- one -->\n---\n"));
}

/// Minimal raw client for `shutdown`: the harness always sends a `params`
/// member, which tower-lsp rejects for `shutdown` ("Unexpected params"), so
/// this test talks to the binary directly with a param-less request.
struct RawServer {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<Value>,
}

impl RawServer {
    fn start(vault: &TempVault) -> RawServer {
        use std::io::{BufRead, BufReader, Read};
        use std::process::{Command, Stdio};
        let bin = std::env::var("E2E_SERVER_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_markdown-oxide").to_string());
        let mut child = Command::new(bin)
            .current_dir(&vault.root)
            .env("HOME", &vault.home)
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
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
                let _ = tx.send(serde_json::from_slice(&body).unwrap());
            }
        });
        RawServer { child, stdin, rx }
    }

    fn send(&mut self, msg: Value) {
        use std::io::Write;
        let body = msg.to_string();
        let _ = write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body);
        let _ = self.stdin.flush();
    }

    /// Wait for the response with `id`, answering server requests with null.
    fn response(&mut self, id: i64, timeout: Duration) -> Option<Value> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(std::time::Instant::now())?;
            let msg = self.rx.recv_timeout(left).ok()?;
            match (msg.get("method"), msg.get("id")) {
                (None, Some(i)) if i == &json!(id) => return Some(msg),
                (Some(_), Some(i)) => {
                    let i = i.clone();
                    self.send(json!({"jsonrpc": "2.0", "id": i, "result": null}));
                }
                _ => {}
            }
        }
    }

    fn exited_within(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            if let Ok(Some(st)) = self.child.try_wait() {
                return Some(st);
            }
            let _ = self.rx.recv_timeout(Duration::from_millis(20));
        }
        None
    }
}

impl Drop for RawServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn raw_initialized(name: &str) -> (TempVault, RawServer) {
    let vault = TempVault::new(name);
    let mut raw = RawServer::start(&vault);
    let root = tower_lsp::lsp_types::Url::from_directory_path(&vault.root)
        .unwrap()
        .to_string();
    raw.send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"processId": null, "rootUri": root, "capabilities": {}}}));
    let init = raw
        .response(1, Duration::from_secs(30))
        .expect("initialize response");
    assert!(init.get("result").is_some(), "{init}");
    raw.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
    (vault, raw)
}

#[test]
fn shutdown_exits_the_process() {
    // Current behaviour on main, which clients survive: the process ends
    // promptly after `shutdown` (with or without a reply, see the bug test).
    let (_vault, mut raw) = raw_initialized("cmd_shutdown_exit");
    raw.send(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}));
    let status = raw
        .exited_within(Duration::from_secs(5))
        .expect("server exits after shutdown");
    assert!(status.success());
}

#[test]
#[ignore = "BUG: shutdown calls process::exit(0) inside the handler: no response is sent and the process dies before `exit`"]
fn shutdown_replies_and_waits_for_exit() {
    let (_vault, mut raw) = raw_initialized("cmd_shutdown");
    raw.send(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}));
    let resp = raw.response(2, Duration::from_secs(5));
    assert_eq!(
        resp.map(|r| r["result"].clone()),
        Some(Value::Null),
        "shutdown must be answered"
    );
    assert!(
        raw.child.try_wait().unwrap().is_none(),
        "server must wait for the exit notification"
    );
    raw.send(json!({"jsonrpc": "2.0", "method": "exit"}));
    let status = raw
        .exited_within(Duration::from_secs(5))
        .expect("exits after `exit`");
    assert!(status.success());
}

/// Open an unnamed buffer the way editors do, then check the server still
/// answers a vault request correctly.
fn open_unnamed_then_query(uri: &str) {
    let mut s = Server::start("open_unnamed");
    s.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "markdown", "version": 1, "text": "[[Functor]]\n"}}),
    );
    // Handlers run concurrently, so a request alone can be answered before the
    // didOpen handler panics. A second didOpen of a real note is processed after
    // the first (vault updates take the same locks); wait until it has finished
    // updating the vault, or the server has exited.
    let rel = "Category.md";
    let text = s.vault.read(rel);
    let before = s.updates_done();
    s.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": s.vault.uri(rel), "languageId": "markdown", "version": 1, "text": text}}),
    );
    let exited = s.wait_update_or_exit(before, Duration::from_secs(10));
    assert!(!exited && s.alive(), "server exited after didOpen of {uri}");
    let id = s.send_request("workspace/symbol", json!({"query": "Functor#^fdef"}));
    let resp = s.try_response(id, Duration::from_secs(10));
    let resp = resp.unwrap_or_else(|| panic!("no response after didOpen of {uri}"));
    assert!(
        resp.get("error").is_none(),
        "error after didOpen of {uri}: {resp}"
    );
    let names: Vec<&str> = resp["result"]
        .as_array()
        .expect("symbol list")
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    assert!(names.contains(&"Functor#^fdef"), "{names:?}");
}

/// Neovim sends `file://` for an unnamed buffer (`:enew` + markdown filetype).
#[test]
#[ignore = "BUG: didOpen of file:// (unnamed Neovim buffer) panics 'file should have file stem' and the server exits; #536"]
fn did_open_unnamed_neovim_buffer_does_not_kill_server() {
    open_unnamed_then_query("file://");
}

/// VS Code uses `untitled:` URIs for unsaved new files.
#[test]
fn did_open_untitled_vscode_buffer_does_not_break_server() {
    open_unnamed_then_query("untitled:Untitled-1");
}
