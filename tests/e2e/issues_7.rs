//! Repro tests for reported issues and PRs #531..#620 (Feel-ix-343/markdown-oxide).
//!
//! Most problem reports in this range are already reproduced elsewhere in the
//! suite (see tests/e2e/ISSUES.md for the mapping); this module holds the ones
//! that were not. Tests that fail on main are `#[ignore]`d with the cause.

use crate::harness::*;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The binary under test, resolved the same way as `Server::spawn`.
fn server_bin() -> PathBuf {
    std::env::var_os("E2E_SERVER_BIN")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")))
}

/// PR #591 "Fix same-file heading links containing parens".
///
/// Scenario from the PR: a heading whose text contains parentheses, linked from
/// the same file with an angle-bracketed markdown destination:
///
/// ```markdown
/// ### original (golang)
///
/// [golang](<#original (golang)>)
/// ```
///
/// CommonMark allows `)` inside a `<...>` destination, so the link targets the
/// heading `original (golang)`: go-to-definition must land on the heading and
/// no "Unresolved Reference" diagnostic may be published.
#[test]
#[ignore = "BUG: MD_LINK_RE ends an angle-bracketed destination at the first ')' (lazy infileref, optional '>'), so the link targets 'original (golang' and is unresolved; #591"]
fn issue_591_same_file_heading_link_with_parens_resolves() {
    let vault = TempVault::from_fixture("patterns", "issue_591");
    let rel = "Golang notes.md";
    let text = "# Golang notes\n\n### original (golang)\n\n[golang](<#original (golang)>)\n";
    vault.write(rel, text);
    let mut s = Server::spawn(
        vault,
        Options {
            fixture: "patterns",
            ..Options::default()
        },
    );
    let opened = s.open(rel);
    assert_eq!(opened, text);
    let diags = s.wait_diagnostics(rel, "first publication", |_| true);
    let (l, c) = pos_of(text, "[golang](");
    let v = s.definition(rel, (l, c + 2));
    let got = locations(&s, &v);
    assert_eq!(
        got,
        vec![loc(rel, range_of(text, "### original (golang)"))],
        "go-to-definition on [golang](<#original (golang)>) must land on the heading"
    );
    assert_eq!(
        diags,
        Vec::<Value>::new(),
        "[golang](<#original (golang)>) must not be an Unresolved Reference"
    );
}

/// Issue #610 "BUG: Dots in `dailynote` format" (also PRs #605, #612).
///
/// Scenario from the issue: `dailynote = "%d.%m.%Y"` in the config, then run
/// `markdown-oxide daily` from the vault. Expected: today's note
/// `<daily_notes_folder>/DD.MM.YYYY.md` is created and opened in `$EDITOR`.
/// Reported: the file is created as `DD.MM.md` (everything after the last dot
/// is treated as the extension). Uses the `obsidian_dots` fixture
/// (`dailynote = "%d.%m.%Y"`, `daily_notes_folder = "Daily"`) and `EDITOR=true`
/// so the CLI does not block. The LSP `jump` path is covered by
/// `layouts::dots_jump_today`.
#[test]
#[ignore = "BUG: cli::date_to_path uses with_extension(\"md\"), so `markdown-oxide daily` with dailynote %d.%m.%Y creates Daily/DD.MM.md; #610"]
fn issue_610_cli_daily_keeps_dots_in_dailynote_format() {
    let vault = TempVault::from_fixture("obsidian_dots", "issue_610_cli");
    let before = today();
    let out = Command::new(server_bin())
        .arg("daily")
        .current_dir(&vault.root)
        .env("HOME", &vault.home)
        .env_remove("XDG_CONFIG_HOME")
        .env("EDITOR", "true")
        .env_remove("VISUAL")
        .stdin(Stdio::null())
        .output()
        .expect("run markdown-oxide daily");
    let after = today();
    let created: Vec<String> = walk(&vault.path("Daily"))
        .iter()
        .map(|p| {
            p.strip_prefix(&vault.root)
                .unwrap()
                .to_string_lossy()
                .to_string()
        })
        .collect();
    assert!(
        out.status.success(),
        "markdown-oxide daily failed: {}\nfiles in Daily/: {created:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let expected: Vec<String> = [before, after]
        .iter()
        .map(|d| format!("Daily/{}.md", d.format("%d.%m.%Y")))
        .collect();
    assert!(
        expected.iter().any(|e| created.contains(e)),
        "expected today's note {} to be created; files in Daily/: {created:?}",
        expected[1]
    );
    let truncated: Vec<String> = [before, after]
        .iter()
        .map(|d| format!("Daily/{}.md", d.format("%d.%m")))
        .collect();
    assert!(
        !truncated.iter().any(|t| created.contains(t)),
        "a truncated daily note was created; files in Daily/: {created:?}"
    );
}
