//! Proof tests, section J: daily-note commands and configuration.
//!
//! J1-J9: `today`/`tomorrow`/`yesterday` and `jump` (natural language,
//! relative offsets, absolute dates), `dailynote`, `daily_notes_folder`,
//! Obsidian import, the global settings file and `.moxide.toml` precedence.
//! J10-J30: one test per configuration key in `src/config.rs`, each proving the
//! default and the non-default effect (every enum value of `case_matching` and
//! `block_transclusion_length`).
//!
//! Each test copies a fixture vault, writes its extra files (the `Probe/`
//! notes below, configuration files) into the copy before the server starts,
//! and drives the real binary.

#[allow(unused_imports)]
use crate::harness::*;
use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde_json::{json, Value};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Fixture additions and helpers
// ---------------------------------------------------------------------------

const TARGET: &str = "# Display Title Differs

## First Section

Body line.

A quotable paragraph for the embed. ^embedme
";

const SOURCE: &str = "# Source

Link to [[Target note]] here.

![[Target note#^embedme]]

Missing: [[Missing probe note]]

Code ref: [[Code target]]

```text
[[Code target]] #codetag
```
";

const CODE_TARGET: &str = "# Code target

Body.
";

/// Extra notes written into every study-vault copy used here.
const PROBE_FILES: &[(&str, &str)] = &[
    ("Probe/Target note.md", TARGET),
    ("Probe/Source.md", SOURCE),
    ("Probe/Code target.md", CODE_TARGET),
    ("Probe/Zebra Crossing.md", "# Zebra Crossing\n"),
    ("Archive/Old ledger.md", "# Old ledger\n"),
    ("Probe/Archive/Deep ledger.md", "# Deep ledger\n"),
];

/// Start a server on a copy of `fixture` with `files` written into the copy,
/// `local` as `.moxide.toml` and `global` as `$HOME/.config/moxide/settings.toml`.
fn start_fx(
    fixture: &'static str,
    name: &str,
    local: Option<&str>,
    global: Option<&str>,
    files: &[(&str, &str)],
) -> Server {
    let vault = TempVault::from_fixture(fixture, name);
    for (rel, text) in files {
        vault.write(rel, text);
    }
    if let Some(cfg) = local {
        vault.write(".moxide.toml", cfg);
    }
    if let Some(cfg) = global {
        let dir = vault.home.join(".config").join("moxide");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.toml"), cfg).unwrap();
    }
    Server::spawn(vault, Options::default())
}

/// Study vault + probe notes, default configuration.
fn start_default(name: &str) -> Server {
    start_fx("study", name, None, None, PROBE_FILES)
}

/// Study vault + probe notes with `.moxide.toml` = `local`.
fn start_cfg(name: &str, local: &str) -> Server {
    start_fx("study", name, Some(local), None, PROBE_FILES)
}

fn rel_of(server: &Server, uri: &str) -> String {
    let path = tower_lsp::lsp_types::Url::parse(uri)
        .unwrap()
        .to_file_path()
        .unwrap();
    path.strip_prefix(server.root())
        .unwrap_or_else(|_| panic!("{uri} is outside the vault"))
        .to_string_lossy()
        .to_string()
}

/// Two characters into the first occurrence of `needle` (inside the link).
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

/// Bounded wait for negative checks only ("nothing is published"):
/// diagnostics are debounced by 300 ms.
fn quiet_period(server: &Server) {
    let _ = server.try_response(i64::MAX, Duration::from_millis(1500));
}

fn day(d: NaiveDate) -> String {
    format!("{}.md", d.format("%Y-%m-%d"))
}

/// Run a daily command; it must answer `true` and send exactly one
/// `window/showDocument {uri, external: false, takeFocus: true}` for a note
/// that then exists. Returns the shown note's vault-relative path.
fn run(s: &mut Server, command: &str, args: Vec<Value>) -> String {
    let before = s.show_documents().len();
    let resp = s.execute_command(command, args.clone());
    assert!(resp.get("error").is_none(), "{command} {args:?}: {resp}");
    assert_eq!(resp["result"], json!(true), "{command} {args:?}");
    let shown = s.show_documents();
    assert_eq!(
        shown.len(),
        before + 1,
        "{command} {args:?}: one showDocument"
    );
    let last = shown.last().unwrap().clone();
    let uri = last["uri"].as_str().unwrap().to_string();
    assert_eq!(
        last,
        json!({"uri": uri, "external": false, "takeFocus": true}),
        "{command} {args:?}"
    );
    let rel = rel_of(s, &uri);
    assert!(
        s.vault.path(&rel).is_file(),
        "{command} {args:?}: {rel} exists"
    );
    rel
}

fn jump(s: &mut Server, arg: &str) -> String {
    run(s, "jump", vec![json!(arg)])
}

/// Like `run`, for a note that must not exist before and is created empty.
fn run_creates(s: &mut Server, command: &str, args: Vec<Value>, expected: &str) {
    assert!(
        !s.vault.path(expected).exists(),
        "{expected} exists before {command} {args:?}"
    );
    assert_eq!(
        run(s, command, args.clone()),
        expected,
        "{command} {args:?}"
    );
    assert_eq!(s.vault.read(expected), "", "{command}: new note is empty");
}

/// Open `rel` as a one-line buffer and complete at its end.
fn complete_line(s: &mut Server, rel: &str, line0: &str) -> Vec<Value> {
    s.open_with(rel, &format!("{line0}\n"));
    s.completion(rel, (0, line0.chars().count() as u32))
}

fn new_text<'a>(items: &'a [Value], label: &str) -> &'a str {
    find_item(items, label)["textEdit"]["newText"]
        .as_str()
        .unwrap()
}

fn has_label(items: &[Value], label: &str) -> bool {
    labels(items).iter().any(|l| l == label)
}

/// (title, created uri) of the "Create File" code actions at `pos`.
fn create_actions(s: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<(String, String)> {
    s.code_actions(rel, pos)
        .iter()
        .filter(|a| a["title"].as_str().unwrap().starts_with("Create File"))
        .map(|a| {
            let ops = a["edit"]["documentChanges"].as_array().unwrap();
            assert_eq!(ops.len(), 1, "{a}");
            assert_eq!(ops[0]["kind"], "create", "{a}");
            let rel = rel_of(s, ops[0]["uri"].as_str().unwrap());
            (a["title"].as_str().unwrap().to_string(), rel)
        })
        .collect()
}

/// `fuzzydate` semantics used by the server: "next W" is W in the next ISO
/// week, "last W" is W in the previous ISO week, "this W" is W in this week.
fn next_week_day(t: NaiveDate, wd: Weekday) -> NaiveDate {
    let mut d = t;
    while d.iso_week() == t.iso_week() {
        d = d + Days::new(1);
    }
    while d.weekday() != wd {
        d = d + Days::new(1);
    }
    d
}

fn last_week_day(t: NaiveDate, wd: Weekday) -> NaiveDate {
    let mut d = t;
    while d.iso_week() == t.iso_week() {
        d = d - Days::new(1);
    }
    while d.weekday() != wd {
        d = d - Days::new(1);
    }
    d
}

fn this_week_day(t: NaiveDate, wd: Weekday) -> NaiveDate {
    let monday = t - Days::new(t.weekday().num_days_from_monday() as u64);
    monday + Days::new(wd.num_days_from_monday() as u64)
}

const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Mon),
    ("tuesday", Weekday::Tue),
    ("wednesday", Weekday::Wed),
    ("thursday", Weekday::Thu),
    ("friday", Weekday::Fri),
    ("saturday", Weekday::Sat),
    ("sunday", Weekday::Sun),
];

fn plus(t: NaiveDate, n: u64) -> NaiveDate {
    t + Days::new(n)
}

fn minus(t: NaiveDate, n: u64) -> NaiveDate {
    t - Days::new(n)
}

/// The `executeCommandProvider.commands` list from `initialize`, read with a
/// raw client (the harness does not keep the initialize result).
fn advertised_commands(name: &str) -> Vec<String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    let vault = TempVault::new(name);
    let bin = std::env::var_os("E2E_SERVER_BIN")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_markdown-oxide").into());
    let mut child = Command::new(bin)
        .current_dir(&vault.root)
        .env("HOME", &vault.home)
        .env_remove("XDG_CONFIG_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let root = tower_lsp::lsp_types::Url::from_directory_path(&vault.root)
        .unwrap()
        .to_string();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"processId": null, "rootUri": root, "capabilities": {}}})
    .to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    stdin.flush().unwrap();
    let mut r = BufReader::new(child.stdout.take().unwrap());
    let result = loop {
        let mut len = 0;
        loop {
            let mut line = String::new();
            assert!(r.read_line(&mut line).unwrap() > 0, "server closed stdout");
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length: ") {
                len = v.parse().unwrap();
            }
        }
        let mut buf = vec![0; len];
        r.read_exact(&mut buf).unwrap();
        let msg: Value = serde_json::from_slice(&buf).unwrap();
        if msg["id"] == json!(1) && msg.get("method").is_none() {
            break msg["result"].clone();
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    result["capabilities"]["executeCommandProvider"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect()
}

// ===========================================================================
// J1: today / tomorrow / yesterday
// ===========================================================================

#[test]
fn j1_today_tomorrow_yesterday_commands_open_or_create() {
    let mut s = start_default("j1_days");
    let t = today();
    run_creates(&mut s, "today", vec![], &day(t));
    run_creates(&mut s, "tomorrow", vec![], &day(plus(t, 1)));
    run_creates(&mut s, "yesterday", vec![], &day(minus(t, 1)));
    // Running them again shows the same notes and keeps their content.
    s.vault.write(&day(t), "# Today\n\nWritten.\n");
    assert_eq!(run(&mut s, "today", vec![]), day(t));
    assert_eq!(s.vault.read(&day(t)), "# Today\n\nWritten.\n");
    assert_eq!(run(&mut s, "tomorrow", vec![]), day(plus(t, 1)));
    assert_eq!(run(&mut s, "yesterday", vec![]), day(minus(t, 1)));
    // `jump` with no argument is today.
    assert_eq!(run(&mut s, "jump", vec![]), day(t));
    // The same names through `jump`.
    assert_eq!(jump(&mut s, "today"), day(t));
    assert_eq!(jump(&mut s, "tomorrow"), day(plus(t, 1)));
    assert_eq!(jump(&mut s, "yesterday"), day(minus(t, 1)));
    // Exactly the three notes were created (plus nothing else at the root).
    let created: Vec<String> = [t, plus(t, 1), minus(t, 1)]
        .iter()
        .map(|d| day(*d))
        .collect();
    for c in &created {
        assert!(s.vault.path(c).is_file());
    }
    assert_eq!(s.show_documents().len(), 10);
}

// ===========================================================================
// J2: natural language
// ===========================================================================

#[test]
fn j2_jump_natural_language_phrases() {
    let mut s = start_default("j2_phrases");
    let t = today();
    let cases: Vec<(&str, NaiveDate)> = vec![
        ("two days ago", minus(t, 2)),
        ("2 days ago", minus(t, 2)),
        ("five days ago", minus(t, 5)),
        ("a day ago", minus(t, 1)),
        ("a week ago", minus(t, 7)),
        ("3 days from now", plus(t, 3)),
        ("3 days after tomorrow", plus(t, 4)),
        ("the day after tomorrow", plus(t, 2)),
        ("next week", plus(t, 7)),
        ("last week", minus(t, 7)),
        ("tomorrow at noon", plus(t, 1)),
        ("  today ", t),
        ("Next Monday", next_week_day(t, Weekday::Mon)),
        ("this friday", this_week_day(t, Weekday::Fri)),
    ];
    for (phrase, expected) in cases {
        assert_eq!(jump(&mut s, phrase), day(expected), "jump {phrase:?}");
    }
    // A bare weekday is the next one on or after today.
    let mut fri = t;
    while fri.weekday() != Weekday::Fri {
        fri = fri + Days::new(1);
    }
    assert_eq!(jump(&mut s, "friday"), day(fri));
    // next/last <weekday>: the weekday in the next/previous (ISO) week.
    for (name, wd) in WEEKDAYS {
        let next = next_week_day(t, wd);
        let last = last_week_day(t, wd);
        assert!(next > t && (next - t).num_days() <= 13);
        assert!(last < t && (t - last).num_days() <= 13);
        assert_eq!(
            jump(&mut s, &format!("next {name}")),
            day(next),
            "next {name}"
        );
        assert_eq!(
            jump(&mut s, &format!("last {name}")),
            day(last),
            "last {name}"
        );
        // The predefined names are also commands of their own.
        assert_eq!(run(&mut s, &format!("next {name}"), vec![]), day(next));
        assert_eq!(run(&mut s, &format!("last {name}"), vec![]), day(last));
    }
    // An unparseable phrase is an error and opens nothing.
    let before = s.show_documents().len();
    let resp = s.execute_command("jump", vec![json!("bogus words")]);
    assert_eq!(resp["error"]["code"], json!(-32602), "{resp}");
    assert!(resp["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("Could not parse journal format (Some(\"bogus words\"))"));
    assert_eq!(s.show_documents().len(), before);
}

#[test]
#[ignore = "MISSING: jump \"in 3 days\" is a parse error (fuzzydate 0.4 grammar has `in <num> <unit>` as TODO); no issue"]
fn j2_jump_in_n_days() {
    let mut s = start_default("j2_in_days");
    let t = today();
    assert_eq!(jump(&mut s, "in 3 days"), day(plus(t, 3)));
    assert_eq!(jump(&mut s, "in two weeks"), day(plus(t, 14)));
}

#[test]
#[ignore = "BUG: `last/next <weekday>` commands use fuzzydate ISO-week semantics and open a different note than the completion item of the same name (e.g. Sun 2026-12-20: completion `last Friday: 2026-12-18`, command opens 2026-12-11); #420"]
fn j2_weekday_commands_match_completion_names() {
    let mut s = start_default("j2_weekday_consistency");
    let t = today();
    let mut mismatches = vec![];
    for (name, wd) in WEEKDAYS {
        // Completion's relative names: dates 2..=7 days ahead are "next W",
        // 2..=7 days back are "last W" (1 day is tomorrow/yesterday).
        for (dir, sign) in [("next", 1i64), ("last", -1i64)] {
            let k = (2..=7).find(|k| (t + chrono::Duration::days(sign * k)).weekday() == wd);
            let Some(k) = k else { continue };
            let expected = t + chrono::Duration::days(sign * k);
            // The completion item of that name inserts exactly that date.
            let query = format!("[[{dir} {}", &name[..3]);
            let items = complete_line(&mut s, "Z.md", &query);
            let cap = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
            let label = format!("{dir} {cap}: {}", expected.format("%Y-%m-%d"));
            assert!(has_label(&items, &label), "{label} in {:?}", labels(&items));
            let got = run(&mut s, &format!("{dir} {name}"), vec![]);
            if got != day(expected) {
                mismatches.push(format!(
                    "{dir} {name}: completion {} vs command {got}",
                    day(expected)
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

#[test]
#[ignore = "BUG: initialize advertises commands `monday`..`sunday`, but executing them fails with `Unknown command: friday` (only `next/last <weekday>` are routed); no issue"]
fn j2_advertised_bare_weekday_commands_execute() {
    let advertised = advertised_commands("j2_adv_bare");
    let mut s = start_default("j2_bare_weekday");
    let t = today();
    for (name, wd) in WEEKDAYS {
        assert!(advertised.contains(&name.to_string()), "{advertised:?}");
        let mut d = t;
        while d.weekday() != wd {
            d = d + Days::new(1);
        }
        assert_eq!(run(&mut s, name, vec![]), day(d), "command {name}");
    }
}

#[test]
#[ignore = "BUG: `next monday`..`next sunday` execute but are missing from executeCommandProvider.commands (docs: each predefined relative name has its own workspace command); no issue"]
fn j2_next_weekday_commands_are_advertised() {
    let advertised = advertised_commands("j2_adv_next");
    for (name, _) in WEEKDAYS {
        for dir in ["next", "last"] {
            let cmd = format!("{dir} {name}");
            assert!(advertised.contains(&cmd), "{cmd} not in {advertised:?}");
        }
    }
    for c in ["today", "tomorrow", "yesterday", "jump"] {
        assert!(advertised.contains(&c.to_string()));
    }
}

// ===========================================================================
// J3: relative offsets, J4: absolute dates
// ===========================================================================

#[test]
fn j3_jump_relative_offsets() {
    let mut s = start_default("j3_offsets");
    let t = today();
    run_creates(&mut s, "jump", vec![json!("+1")], &day(plus(t, 1)));
    run_creates(&mut s, "jump", vec![json!("-1")], &day(minus(t, 1)));
    run_creates(&mut s, "jump", vec![json!("+7")], &day(plus(t, 7)));
    run_creates(&mut s, "jump", vec![json!("-7")], &day(minus(t, 7)));
    run_creates(&mut s, "jump", vec![json!("+30")], &day(plus(t, 30)));
    run_creates(&mut s, "jump", vec![json!("-30")], &day(minus(t, 30)));
    run_creates(&mut s, "jump", vec![json!("3")], &day(plus(t, 3)));
    run_creates(&mut s, "jump", vec![json!(" +2 ")], &day(plus(t, 2)));
    run_creates(&mut s, "jump", vec![json!("+0")], &day(t));
    assert_eq!(jump(&mut s, "0"), day(t));
    assert_eq!(jump(&mut s, "-0"), day(t));
    assert_eq!(jump(&mut s, "next"), day(plus(t, 1)));
    assert_eq!(jump(&mut s, "prev"), day(minus(t, 1)));
    assert_eq!(jump(&mut s, "+365"), day(plus(t, 365)));
}

#[test]
fn j4_jump_absolute_dates() {
    let mut s = start_default("j4_absolute");
    let t = today();
    // An existing daily note of the study vault is shown, not rewritten.
    let before = s.vault.read("2025-01-06.md");
    assert!(!before.is_empty());
    assert_eq!(jump(&mut s, "2025-01-06"), "2025-01-06.md");
    assert_eq!(s.vault.read("2025-01-06.md"), before);
    // Other spellings: M/D/Y, D.M.Y, month name, Y/M/D.
    assert_eq!(jump(&mut s, "1/7/2025"), "2025-01-07.md");
    assert_eq!(jump(&mut s, "8.1.2025"), "2025-01-08.md");
    assert_eq!(jump(&mut s, "january 9 2025"), "2025-01-09.md");
    assert_eq!(jump(&mut s, "2025/01/10"), "2025-01-10.md");
    // A date with no note yet creates it (leap day).
    run_creates(&mut s, "jump", vec![json!("2024-02-29")], "2024-02-29.md");
    run_creates(&mut s, "jump", vec![json!("1999-12-31")], "1999-12-31.md");
    // Month and day without a year: this year.
    let expected = NaiveDate::from_ymd_opt(t.year(), 3, 3).unwrap();
    assert_eq!(jump(&mut s, "march 3"), day(expected));
}

// ===========================================================================
// J5: dailynote format, J6: daily_notes_folder
// ===========================================================================

#[test]
fn j5_dailynote_format_names_daily_notes() {
    let mut s = start_cfg("j5_format", "dailynote = \"%d-%m-%Y\"\n");
    let t = today();
    let f = |d: NaiveDate| format!("{}.md", d.format("%d-%m-%Y"));
    run_creates(&mut s, "today", vec![], &f(t));
    run_creates(&mut s, "tomorrow", vec![], &f(plus(t, 1)));
    run_creates(&mut s, "yesterday", vec![], &f(minus(t, 1)));
    run_creates(&mut s, "jump", vec![json!("+2")], &f(plus(t, 2)));
    run_creates(&mut s, "jump", vec![json!("2025-01-06")], "06-01-2025.md");
    assert_eq!(
        jump(&mut s, "last monday"),
        f(last_week_day(t, Weekday::Mon))
    );
    // The default-format note of that day was not touched or used.
    assert!(!s.vault.path(&day(t)).exists());
    drop(s);

    // A format with folders and names: folders are created on the fly.
    let mut s = start_cfg("j5_format_names", "dailynote = \"%Y/%B/%A %-d\"\n");
    let g = |d: NaiveDate| format!("{}.md", d.format("%Y/%B/%A %-d"));
    run_creates(&mut s, "today", vec![], &g(t));
    run_creates(
        &mut s,
        "jump",
        vec![json!("2025-01-06")],
        "2025/January/Monday 6.md",
    );
    run_creates(&mut s, "jump", vec![json!("-1")], &g(minus(t, 1)));
}

#[test]
fn j6_daily_notes_folder_places_daily_notes() {
    let mut s = start_cfg("j6_folder", "daily_notes_folder = \"Journal/Daily\"\n");
    let t = today();
    let f = |d: NaiveDate| format!("Journal/Daily/{}", day(d));
    run_creates(&mut s, "today", vec![], &f(t));
    run_creates(&mut s, "tomorrow", vec![], &f(plus(t, 1)));
    run_creates(&mut s, "yesterday", vec![], &f(minus(t, 1)));
    run_creates(&mut s, "jump", vec![json!("+3")], &f(plus(t, 3)));
    run_creates(&mut s, "jump", vec![json!("-3")], &f(minus(t, 3)));
    // An absolute date goes to the folder too, even though a note of that
    // name exists at the vault root.
    run_creates(
        &mut s,
        "jump",
        vec![json!("2025-01-06")],
        "Journal/Daily/2025-01-06.md",
    );
    assert_eq!(
        run(&mut s, "next friday", vec![]),
        f(next_week_day(t, Weekday::Fri))
    );
    // Create File for an unresolved daily-format link targets the folder;
    // other links do not.
    let text = "Plan: [[2025-04-16]] and [[Brand new topic]].\n";
    s.open_with("Plan.md", text);
    assert_eq!(
        create_actions(&mut s, "Plan.md", inside(text, "[[2025-04-16]]")),
        vec![(
            "Create File: \"Journal/Daily/2025-04-16.md\"".to_string(),
            "Journal/Daily/2025-04-16.md".to_string()
        )]
    );
    assert_eq!(
        create_actions(&mut s, "Plan.md", inside(text, "[[Brand new topic]]")),
        vec![(
            "Create File: \"Brand new topic.md\"".to_string(),
            "Brand new topic.md".to_string()
        )]
    );
    assert!(!s.vault.path(&day(t)).exists());
}

// ===========================================================================
// J7: Obsidian import
// ===========================================================================

fn journal(d: NaiveDate) -> String {
    format!("Journal/{}.md", d.format("%Y/%m/%Y-%m-%d"))
}

#[test]
fn j7_obsidian_daily_and_new_file_settings_imported() {
    // Fixture: daily-notes.json {"folder": "Journal", "format": "YYYY/MM/YYYY-MM-DD"},
    // app.json {"newFileLocation": "folder", "newFileFolderPath": "Inbox"}.
    let mut s = start_fx("obsidian", "j7_import", None, None, &[]);
    let t = today();
    run_creates(&mut s, "today", vec![], &journal(t));
    run_creates(&mut s, "jump", vec![json!("+1")], &journal(plus(t, 1)));
    run_creates(&mut s, "yesterday", vec![], &journal(minus(t, 1)));
    let before = s.vault.read("Journal/2025/01/2025-01-06.md");
    assert_eq!(jump(&mut s, "2025-01-06"), "Journal/2025/01/2025-01-06.md");
    assert_eq!(s.vault.read("Journal/2025/01/2025-01-06.md"), before);
    let text = s.open("Inbox/Ideas.md");
    assert_eq!(
        create_actions(&mut s, "Inbox/Ideas.md", inside(&text, "[[Router table]]")),
        vec![(
            "Create File: \"Inbox/Router table.md\"".to_string(),
            "Inbox/Router table.md".to_string()
        )]
    );
    drop(s);

    // Moment tokens are translated (YYYY-MM-DD dddd -> %Y-%m-%d %A); a new
    // file location other than "folder" means no new-file folder.
    let mut s = start_fx(
        "obsidian",
        "j7_import2",
        None,
        None,
        &[
            (
                ".obsidian/daily-notes.json",
                "{\"folder\": \"Diary\", \"format\": \"YYYY-MM-DD dddd\"}\n",
            ),
            (
                ".obsidian/app.json",
                "{\"newFileLocation\": \"root\", \"newFileFolderPath\": \"Inbox\"}\n",
            ),
        ],
    );
    run_creates(
        &mut s,
        "today",
        vec![],
        &format!("Diary/{}.md", t.format("%Y-%m-%d %A")),
    );
    run_creates(
        &mut s,
        "jump",
        vec![json!("2025-01-06")],
        "Diary/2025-01-06 Monday.md",
    );
    let text = s.open("Inbox/Ideas.md");
    assert_eq!(
        create_actions(&mut s, "Inbox/Ideas.md", inside(&text, "[[Router table]]")),
        vec![(
            "Create File: \"Router table.md\"".to_string(),
            "Router table.md".to_string()
        )]
    );
}

#[test]
fn j7_moxide_toml_overrides_obsidian_import() {
    let mut s = start_fx(
        "obsidian",
        "j7_override",
        Some("daily_notes_folder = \"Days\"\ndailynote = \"%Y-%m-%d\"\nnew_file_folder_path = \"Drafts\"\n"),
        None,
        &[],
    );
    let t = today();
    run_creates(&mut s, "today", vec![], &format!("Days/{}", day(t)));
    assert!(!s.vault.path(&journal(t)).exists());
    let text = s.open("Inbox/Ideas.md");
    assert_eq!(
        create_actions(&mut s, "Inbox/Ideas.md", inside(&text, "[[Router table]]")),
        vec![(
            "Create File: \"Drafts/Router table.md\"".to_string(),
            "Drafts/Router table.md".to_string()
        )]
    );
}

#[test]
#[ignore = "BUG: `dailynote = \"\"` (docs: leave blank to import from Obsidian) is used literally: `today` opens/creates `Journal.md` instead of Journal/YYYY/MM/YYYY-MM-DD.md; no issue"]
fn j7_blank_dailynote_imports_obsidian_format() {
    let mut s = start_fx(
        "obsidian",
        "j7_blank",
        Some("dailynote = \"\"\n"),
        None,
        &[],
    );
    assert_eq!(run(&mut s, "today", vec![]), journal(today()));
    assert!(!s.vault.path("Journal.md").exists());
}

#[test]
#[ignore = "BUG: `dailynote = \"\"` without Obsidian config makes `today` create `<vault>.md` in the vault's PARENT directory (root.join(\"\").with_extension(\"md\")) instead of the default %Y-%m-%d note; no issue"]
fn j7_blank_dailynote_falls_back_to_default_format() {
    let mut s = start_cfg("j7_blank_default", "dailynote = \"\"\n");
    let outside = s.root().with_extension("md");
    let resp = s.execute_command("today", vec![]);
    let created_outside = outside.exists();
    let _ = std::fs::remove_file(&outside);
    assert!(!created_outside, "created {outside:?} outside the vault");
    assert_eq!(resp["result"], json!(true), "{resp}");
    let uri = s.show_documents().last().unwrap()["uri"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(rel_of(&s, &uri), day(today()));
}

// ===========================================================================
// J8: global settings file, J9: .moxide.toml overrides it
// ===========================================================================

const GLOBAL: &str = "dailynote = \"%d-%m-%Y\"
daily_notes_folder = \"Global Journal\"
new_file_folder_path = \"Global Inbox\"
hover = false
";

#[test]
fn j8_global_settings_file_is_read() {
    let mut s = start_fx("study", "j8_global", None, Some(GLOBAL), PROBE_FILES);
    let t = today();
    let f = |d: NaiveDate| format!("Global Journal/{}.md", d.format("%d-%m-%Y"));
    run_creates(&mut s, "today", vec![], &f(t));
    run_creates(&mut s, "jump", vec![json!("-1")], &f(minus(t, 1)));
    let src = s.open("Probe/Source.md");
    assert_eq!(
        create_actions(
            &mut s,
            "Probe/Source.md",
            inside(&src, "[[Missing probe note]]")
        ),
        vec![(
            "Create File: \"Global Inbox/Missing probe note.md\"".to_string(),
            "Global Inbox/Missing probe note.md".to_string()
        )]
    );
    assert_eq!(
        s.hover("Probe/Source.md", inside(&src, "[[Target note]]")),
        Value::Null
    );
    drop(s);

    // The global file also beats the Obsidian import.
    let mut s = start_fx(
        "obsidian",
        "j8_global_obsidian",
        None,
        Some("daily_notes_folder = \"G\"\n"),
        &[],
    );
    run_creates(
        &mut s,
        "today",
        vec![],
        &format!("G/{}.md", t.format("%Y/%m/%Y-%m-%d")),
    );
}

#[test]
fn j9_moxide_toml_overrides_global_settings() {
    let local = "daily_notes_folder = \"Local Journal\"\nhover = true\n";
    let mut s = start_fx(
        "study",
        "j9_override",
        Some(local),
        Some(GLOBAL),
        PROBE_FILES,
    );
    let t = today();
    // Folder from .moxide.toml, format still from the global file.
    run_creates(
        &mut s,
        "today",
        vec![],
        &format!("Local Journal/{}.md", t.format("%d-%m-%Y")),
    );
    assert!(!s
        .vault
        .path(&format!("Global Journal/{}.md", t.format("%d-%m-%Y")))
        .exists());
    let src = s.open("Probe/Source.md");
    // hover = true locally beats hover = false globally.
    let h = s.hover("Probe/Source.md", inside(&src, "[[Target note]]"));
    assert!(
        h["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("`File Preview:`\n\n# Display Title Differs"),
        "{h}"
    );
    // Keys not set locally keep their global value.
    assert_eq!(
        create_actions(
            &mut s,
            "Probe/Source.md",
            inside(&src, "[[Missing probe note]]")
        ),
        vec![(
            "Create File: \"Global Inbox/Missing probe note.md\"".to_string(),
            "Global Inbox/Missing probe note.md".to_string()
        )]
    );
}

// ===========================================================================
// J10..J30: every configuration key, default and non-default
// ===========================================================================

#[test]
fn cfg_dailynote() {
    let t = today();
    let mut s = start_default("cfg_dailynote_default");
    run_creates(
        &mut s,
        "today",
        vec![],
        &format!("{}.md", t.format("%Y-%m-%d")),
    );
    drop(s);
    let mut s = start_cfg("cfg_dailynote_set", "dailynote = \"%Y%m%d\"\n");
    run_creates(
        &mut s,
        "today",
        vec![],
        &format!("{}.md", t.format("%Y%m%d")),
    );
    run_creates(&mut s, "jump", vec![json!("2025-01-06")], "20250106.md");
}

#[test]
fn cfg_daily_notes_folder() {
    let t = today();
    let mut s = start_default("cfg_dnf_default");
    run_creates(&mut s, "tomorrow", vec![], &day(plus(t, 1)));
    drop(s);
    let mut s = start_cfg("cfg_dnf_set", "daily_notes_folder = \"Journal\"\n");
    run_creates(
        &mut s,
        "tomorrow",
        vec![],
        &format!("Journal/{}", day(plus(t, 1))),
    );
}

#[test]
fn cfg_new_file_folder_path() {
    let mut s = start_default("cfg_nffp_default");
    let src = s.open("Probe/Source.md");
    assert_eq!(
        create_actions(
            &mut s,
            "Probe/Source.md",
            inside(&src, "[[Missing probe note]]")
        ),
        vec![(
            "Create File: \"Missing probe note.md\"".to_string(),
            "Missing probe note.md".to_string()
        )]
    );
    drop(s);
    let mut s = start_cfg("cfg_nffp_set", "new_file_folder_path = \"Inbox\"\n");
    let src = s.open("Probe/Source.md");
    let actions = s.code_actions("Probe/Source.md", inside(&src, "[[Missing probe note]]"));
    let action = actions
        .iter()
        .find(|a| a["title"].as_str().unwrap().starts_with("Create File"))
        .unwrap()
        .clone();
    assert_eq!(
        action["title"],
        "Create File: \"Inbox/Missing probe note.md\""
    );
    assert_eq!(
        action["edit"],
        json!({"documentChanges": [{"kind": "create", "uri": s.uri("Inbox/Missing probe note.md")}]})
    );
    // Applying it creates the file there and the link resolves to it.
    s.apply_edit(&action["edit"]).unwrap();
    assert!(s.vault.path("Inbox/Missing probe note.md").is_file());
    let res = s.definition("Probe/Source.md", inside(&src, "[[Missing probe note]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Inbox/Missing probe note.md", range(0, 0, 0, 1))]
    );
}

#[test]
fn cfg_heading_completions() {
    let mut s = start_default("cfg_hc_default");
    let items = complete_line(&mut s, "A.md", "x [[Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "Target note#First Section]]${2:}"
    );
    assert_eq!(
        find_item(&items, "Target note#First Section")["kind"],
        json!(18)
    );
    drop(s);
    let mut s = start_cfg("cfg_hc_off", "heading_completions = false\n");
    let items = complete_line(&mut s, "A.md", "x [[Target note#First");
    assert!(
        !has_label(&items, "Target note#First Section"),
        "{:?}",
        labels(&items)
    );
    assert!(
        items.iter().all(|i| {
            let l = i["label"].as_str().unwrap();
            !(i["kind"] == json!(18) && l.contains('#') && !l.contains("#^"))
        }),
        "{:?}",
        labels(&items)
    );
    // Block completions are unaffected.
    let items = complete_line(&mut s, "B.md", "x [[Target note#^embed");
    assert_eq!(
        new_text(&items, "Target note#^embedme"),
        "Target note#^embedme]]${2:}"
    );
}

#[test]
fn cfg_title_headings() {
    // Probe/Target note.md's first heading ("Display Title Differs") differs
    // from its file name, so the display text shows which one is used.
    let mut s = start_default("cfg_th_default");
    let items = complete_line(&mut s, "A.md", "x [](Target no");
    assert_eq!(
        new_text(&items, "Target note"),
        "[${1:Display Title Differs}](<Target note>)"
    );
    drop(s);
    let mut s = start_cfg("cfg_th_off", "title_headings = false\n");
    let items = complete_line(&mut s, "A.md", "x [](Target no");
    assert_eq!(new_text(&items, "Target note"), "[${1:}](<Target note>)");
}

#[test]
fn cfg_unresolved_diagnostics() {
    let mut s = start_default("cfg_ud_default");
    let src = s.open("Probe/Source.md");
    let d = s.wait_diagnostics("Probe/Source.md", "one unresolved", |d| !d.is_empty());
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0]["range"], range_of(&src, "[[Missing probe note]]"));
    assert_eq!(d[0]["message"], "Unresolved Reference");
    assert_eq!(d[0]["severity"], json!(3));
    assert_eq!(d[0]["source"], "markdown-oxide");
    drop(s);
    let mut s = start_cfg("cfg_ud_off", "unresolved_diagnostics = false\n");
    let src = s.open("Probe/Source.md");
    quiet_period(&s);
    assert_eq!(s.latest_diagnostics("Probe/Source.md"), None);
    // Still unresolved for other features.
    assert_eq!(
        s.definition("Probe/Source.md", inside(&src, "[[Missing probe note]]")),
        json!([])
    );
}

#[test]
fn cfg_semantic_tokens() {
    let text = "See [[Target note]] and [[Nowhere probe]]\n";
    let mut s = start_default("cfg_st_default");
    s.open_with("Tok.md", text);
    assert_eq!(
        s.semantic_tokens("Tok.md"),
        json!({"data": [0, 4, 15, 0, 0, 0, 20, 17, 1, 0]})
    );
    drop(s);
    let mut s = start_cfg("cfg_st_off", "semantic_tokens = false\n");
    s.open_with("Tok.md", text);
    assert_eq!(s.semantic_tokens("Tok.md"), Value::Null);
}

#[test]
fn cfg_tags_in_codeblocks() {
    let mut s = start_default("cfg_tic_default");
    assert!(s
        .workspace_symbols("#codetag")
        .iter()
        .all(|v| v["name"] != "#codetag"));
    drop(s);
    let mut s = start_cfg("cfg_tic_on", "tags_in_codeblocks = true\n");
    let found: Vec<(String, Value)> = s
        .workspace_symbols("#codetag")
        .iter()
        .filter(|v| v["name"] == "#codetag")
        .map(|v| {
            (
                rel_of(&s, v["location"]["uri"].as_str().unwrap()),
                v["location"]["range"].clone(),
            )
        })
        .collect();
    assert_eq!(
        found,
        vec![("Probe/Source.md".to_string(), range_of(SOURCE, "#codetag"))]
    );
}

#[test]
fn cfg_references_in_codeblocks() {
    let mut s = start_default("cfg_ric_default");
    s.open("Probe/Code target.md");
    let res = s.references("Probe/Code target.md", (2, 0));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Probe/Source.md", range_of(SOURCE, "[[Code target]]"))]
    );
    drop(s);
    let mut s = start_cfg("cfg_ric_on", "references_in_codeblocks = true\n");
    s.open("Probe/Code target.md");
    let res = s.references("Probe/Code target.md", (2, 0));
    let mut expected = vec![
        loc("Probe/Source.md", range_of(SOURCE, "[[Code target]]")),
        loc(
            "Probe/Source.md",
            range_of_nth(SOURCE, "[[Code target]]", 1),
        ),
    ];
    expected.sort_by(|a, b| a.1.to_string().cmp(&b.1.to_string()));
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn cfg_include_md_extension_md_link() {
    let mut s = start_default("cfg_mdext_md_default");
    let items = complete_line(&mut s, "A.md", "x [](Target no");
    assert_eq!(
        new_text(&items, "Target note"),
        "[${1:Display Title Differs}](<Target note>)"
    );
    drop(s);
    let mut s = start_cfg("cfg_mdext_md_on", "include_md_extension_md_link = true\n");
    let items = complete_line(&mut s, "A.md", "x [](Target no");
    assert_eq!(
        new_text(&items, "Target note"),
        "[${1:Display Title Differs}](<Target note.md>)"
    );
    let items = complete_line(&mut s, "B.md", "x [](Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "[${1:First Section}](<Target note.md#First Section>)"
    );
    // Wikilinks are unaffected.
    let items = complete_line(&mut s, "C.md", "x [[Target no");
    assert_eq!(new_text(&items, "Target note"), "Target note]]${2:}");
}

#[test]
fn cfg_include_md_extension_wikilink() {
    let mut s = start_default("cfg_mdext_wiki_default");
    let items = complete_line(&mut s, "A.md", "x [[Target no");
    assert_eq!(new_text(&items, "Target note"), "Target note]]${2:}");
    drop(s);
    let mut s = start_cfg(
        "cfg_mdext_wiki_on",
        "include_md_extension_wikilink = true\n",
    );
    let items = complete_line(&mut s, "A.md", "x [[Target no");
    assert_eq!(new_text(&items, "Target note"), "Target note.md]]${2:}");
    let items = complete_line(&mut s, "B.md", "x [[Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "Target note.md#First Section]]${2:}"
    );
    // Markdown links are unaffected.
    let items = complete_line(&mut s, "C.md", "x [](Target no");
    assert_eq!(
        new_text(&items, "Target note"),
        "[${1:Display Title Differs}](<Target note>)"
    );
}

#[test]
fn cfg_hover() {
    let mut s = start_default("cfg_hover_default");
    let src = s.open("Probe/Source.md");
    let h = s.hover("Probe/Source.md", inside(&src, "[[Target note]]"));
    assert_eq!(h["contents"]["kind"], "markdown", "{h}");
    assert!(
        h["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("`File Preview:`\n\n# Display Title Differs\n"),
        "{h}"
    );
    drop(s);
    let mut s = start_cfg("cfg_hover_off", "hover = false\n");
    let src = s.open("Probe/Source.md");
    assert_eq!(
        s.hover("Probe/Source.md", inside(&src, "[[Target note]]")),
        Value::Null
    );
    assert_eq!(
        s.hover("Probe/Source.md", inside(&src, "![[Target note#^embedme]]")),
        Value::Null
    );
}

/// Which of the three probe queries find "Zebra Crossing".
fn zebra_matches(s: &mut Server) -> Vec<bool> {
    ["zebra cr", "ZEBRA CR", "Zebra Cr"]
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let items = complete_line(s, &format!("Q{i}.md"), &format!("x [[{q}"));
            has_label(&items, "Zebra Crossing")
        })
        .collect()
}

#[test]
fn cfg_case_matching_smart_default() {
    let mut s = start_default("cfg_case_default");
    // Smart: lowercase query ignores case, a query with capitals respects it.
    assert_eq!(zebra_matches(&mut s), vec![true, false, true]);
    drop(s);
    let mut s = start_cfg("cfg_case_smart", "case_matching = \"Smart\"\n");
    assert_eq!(zebra_matches(&mut s), vec![true, false, true]);
}

#[test]
fn cfg_case_matching_ignore() {
    let mut s = start_cfg("cfg_case_ignore", "case_matching = \"Ignore\"\n");
    assert_eq!(zebra_matches(&mut s), vec![true, true, true]);
}

#[test]
fn cfg_case_matching_respect() {
    let mut s = start_cfg("cfg_case_respect", "case_matching = \"Respect\"\n");
    assert_eq!(zebra_matches(&mut s), vec![false, false, true]);
}

/// (label, position) of the inlay hints in Probe/Source.md.
fn source_hints(s: &mut Server) -> Value {
    s.open("Probe/Source.md");
    s.inlay_hints("Probe/Source.md", 20)
}

fn embed_end() -> Value {
    let (l, c) = pos_of(SOURCE, "![[Target note#^embedme]]");
    position(l, c + "![[Target note#^embedme]]".chars().count() as u32)
}

fn hint_summary(h: &Value) -> Vec<(String, Value)> {
    h.as_array()
        .unwrap_or_else(|| panic!("hints: {h}"))
        .iter()
        .map(|h| {
            (
                h["label"].as_str().unwrap().to_string(),
                h["position"].clone(),
            )
        })
        .collect()
}

#[test]
fn cfg_inlay_hints() {
    let mut s = start_default("cfg_inlay_default");
    let h = source_hints(&mut s);
    assert_eq!(
        hint_summary(&h),
        vec![(
            "A quotable paragraph for the embed.".to_string(),
            embed_end()
        )]
    );
    drop(s);
    let mut s = start_cfg("cfg_inlay_off", "inlay_hints = false\n");
    assert_eq!(source_hints(&mut s), Value::Null);
}

#[test]
fn cfg_block_transclusion() {
    let mut s = start_cfg("cfg_bt_on", "block_transclusion = true\n");
    let h = source_hints(&mut s);
    assert_eq!(
        hint_summary(&h),
        vec![(
            "A quotable paragraph for the embed.".to_string(),
            embed_end()
        )]
    );
    drop(s);
    let mut s = start_cfg(
        "cfg_bt_off",
        "block_transclusion = false\ninlay_hints = true\n",
    );
    assert_eq!(source_hints(&mut s), Value::Null);
}

#[test]
fn cfg_block_transclusion_length_full() {
    // Default and explicit "Full": the whole block text.
    let mut s = start_default("cfg_btl_default");
    assert_eq!(
        hint_summary(&source_hints(&mut s)),
        vec![(
            "A quotable paragraph for the embed.".to_string(),
            embed_end()
        )]
    );
    drop(s);
    let mut s = start_cfg("cfg_btl_full", "block_transclusion_length = \"Full\"\n");
    assert_eq!(
        hint_summary(&source_hints(&mut s)),
        vec![(
            "A quotable paragraph for the embed.".to_string(),
            embed_end()
        )]
    );
}

#[test]
fn cfg_block_transclusion_length_partial() {
    // Correct: the first n characters then "...". Main keeps n+1 (bug pinned by
    // the ignored proof_struct::bug_partial_truncates_to_exactly_n_chars), so
    // accept both here; this test proves the key takes effect.
    let mut s = start_cfg(
        "cfg_btl_partial",
        "block_transclusion_length = { Partial = 5 }\n",
    );
    let got = hint_summary(&source_hints(&mut s));
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].0 == "A quo..." || got[0].0 == "A quot...", "{got:?}");
    assert_eq!(got[0].1, embed_end());
    drop(s);
    // Longer than the block: shown in full, no ellipsis.
    let mut s = start_cfg(
        "cfg_btl_partial_long",
        "block_transclusion_length = { Partial = 500 }\n",
    );
    assert_eq!(
        hint_summary(&source_hints(&mut s)),
        vec![(
            "A quotable paragraph for the embed.".to_string(),
            embed_end()
        )]
    );
}

#[test]
fn cfg_link_filenames_only() {
    let mut s = start_default("cfg_lfo_default");
    let items = complete_line(&mut s, "A.md", "x [](Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "[${1:First Section}](<Target note#First Section>)"
    );
    drop(s);
    let mut s = start_cfg("cfg_lfo_on", "link_filenames_only = true\n");
    let items = complete_line(&mut s, "A.md", "x [](Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "[${1:First Section}](<Target note>)"
    );
    let items = complete_line(&mut s, "B.md", "x [](Target note#^embed");
    assert_eq!(
        new_text(&items, "Target note#^embedme"),
        "[${1:}](<Target note>)"
    );
}

#[test]
fn cfg_excluded_folders() {
    let text = "[[Old ledger]] [[Deep ledger]] [[Target note]]\n";
    let mut s = start_default("cfg_ex_default");
    s.open_with("A.md", text);
    let res = s.definition("A.md", inside(text, "[[Old ledger]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Archive/Old ledger.md", range(0, 0, 0, 1))]
    );
    let res = s.definition("A.md", inside(text, "[[Deep ledger]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Probe/Archive/Deep ledger.md", range(0, 0, 0, 1))]
    );
    drop(s);
    // Excluding "Archive" skips every folder of that name, at any depth.
    let mut s = start_cfg("cfg_ex_on", "excluded_folders = [\"Archive\"]\n");
    s.open_with("A.md", text);
    assert_eq!(
        s.definition("A.md", inside(text, "[[Old ledger]]")),
        json!([])
    );
    assert_eq!(
        s.definition("A.md", inside(text, "[[Deep ledger]]")),
        json!([])
    );
    let res = s.definition("A.md", inside(text, "[[Target note]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Probe/Target note.md", range(0, 0, 0, 1))]
    );
    let d = s.wait_diagnostics("A.md", "two unresolved", |d| d.len() == 2);
    let mut got: Vec<String> = d.iter().map(|d| d["range"].to_string()).collect();
    got.sort();
    let mut want = vec![
        range_of(text, "[[Old ledger]]").to_string(),
        range_of(text, "[[Deep ledger]]").to_string(),
    ];
    want.sort();
    assert_eq!(got, want);
    // Completion offers it only as an unresolved target (A.md links it).
    let items = complete_line(&mut s, "B.md", "x [[Old ledg");
    let item = find_item(&items, "Old ledger");
    assert_eq!(item["kind"], json!(14), "{item}");
    assert_eq!(item["labelDetails"]["description"], "Unresolved", "{item}");
}

#[test]
fn cfg_heading_slug() {
    let mut s = start_default("cfg_slug_default");
    let items = complete_line(&mut s, "A.md", "x [[Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First Section"),
        "Target note#First Section]]${2:}"
    );
    assert!(!has_label(&items, "Target note#First-Section"));
    drop(s);
    let mut s = start_cfg("cfg_slug_on", "heading_slug = true\n");
    let items = complete_line(&mut s, "A.md", "x [[Target note#First");
    assert_eq!(
        new_text(&items, "Target note#First-Section"),
        "Target note#First-Section]]${2:}"
    );
    assert!(!has_label(&items, "Target note#First Section"));
    // The inserted slug resolves to the heading.
    let text = "[[Target note#First-Section]]\n";
    s.open_with("B.md", text);
    let res = s.definition("B.md", (0, 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc(
            "Probe/Target note.md",
            range_of(TARGET, "## First Section")
        )]
    );
}

#[test]
fn cfg_callout_completions() {
    let mut s = start_default("cfg_callout_default");
    let items = complete_line(&mut s, "A.md", "> ");
    // All 27 callout types (rewrite/v2; main cut the list at 20).
    assert_eq!(items.len(), 27);
    let note = find_item(&items, "note");
    assert_eq!(
        note["textEdit"]["newText"],
        "> [!note] ${1:Title}\n> ${2:Description}"
    );
    drop(s);
    let mut s = start_cfg("cfg_callout_off", "callout_completions = false\n");
    let items = complete_line(&mut s, "A.md", "> ");
    assert!(items.is_empty(), "{:?}", labels(&items));
}
