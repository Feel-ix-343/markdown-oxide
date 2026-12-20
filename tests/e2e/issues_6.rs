//! Repro tests for reported issues/PRs 451..530 (Feel-ix-343/markdown-oxide).
//! One test per problem report not already covered elsewhere in the suite;
//! the full mapping (including reports covered by patterns.rs / layouts.rs /
//! code_actions.rs) is in tests/e2e/ISSUES.md.

#![allow(dead_code)]

use crate::harness::*;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// The server binary (or `E2E_SERVER_BIN`), as `Server::spawn` picks it.
fn server_bin() -> std::path::PathBuf {
    std::env::var_os("E2E_SERVER_BIN")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")))
}

/// Run a `markdown-oxide` CLI subcommand in `vault` (cwd = vault root, isolated
/// HOME) with `$EDITOR` set to `editor`. stdin is closed so nothing can block.
fn run_cli(vault: &TempVault, args: &[&str], editor: &str) -> Output {
    Command::new(server_bin())
        .args(args)
        .current_dir(&vault.root)
        .env("HOME", &vault.home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("VISUAL")
        .env("EDITOR", editor)
        .stdin(Stdio::null())
        .output()
        .expect("run markdown-oxide CLI")
}

/// #482 "markdown-oxide config returns `Error: No such file or directory (os
/// error 2)`". The reporter's `$EDITOR` is `zed -w` (an editor command with an
/// argument, the usual form for GUI editors). `markdown-oxide config` must
/// launch that editor on the settings file instead of failing. Here the
/// editor is `true -w` (exists everywhere, exits 0, ignores its arguments).
#[test]
#[ignore = "BUG: $EDITOR is passed whole to Command::new (src/cli.rs run_config), so an editor with arguments like `zed -w` fails with os error 2; #482"]
fn issue_482_config_with_editor_arguments_launches_editor() {
    let vault = TempVault::from_fixture("flat", "issue482_config");
    let out = run_cli(&vault, &["config"], "true -w");
    assert!(
        out.status.success(),
        "`markdown-oxide config` with EDITOR=\"true -w\" failed: {:?}, stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// #482, second scenario: "Same error with daily command". `markdown-oxide
/// daily` with `$EDITOR` = an editor command plus an argument must create
/// today's note and launch the editor, not fail with os error 2.
#[test]
#[ignore = "BUG: $EDITOR is passed whole to Command::new (src/cli.rs run_daily), so an editor with arguments like `zed -w` fails with os error 2; #482"]
fn issue_482_daily_with_editor_arguments_launches_editor() {
    let vault = TempVault::from_fixture("flat", "issue482_daily");
    let out = run_cli(&vault, &["daily"], "true -w");
    assert!(
        out.status.success(),
        "`markdown-oxide daily` with EDITOR=\"true -w\" failed: {:?}, stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Control for #482: a bare editor command (no arguments) works today; keeps
/// the CLI path itself guarded so the two tests above fail only on the bug.
#[test]
fn issue_482_config_with_bare_editor_succeeds() {
    let vault = TempVault::from_fixture("flat", "issue482_bare");
    let out = run_cli(&vault, &["config"], "true");
    assert!(
        out.status.success(),
        "`markdown-oxide config` with EDITOR=true failed: {:?}, stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    // The vault has a .moxide.toml, which `config` opens; nothing else is created.
    assert!(vault.path(".moxide.toml").exists());
}

/// PR #522 "fix: follow directory symlinks when building the vault". Notes
/// inside a symlinked directory (`vault/shared -> ../shared`) are not indexed,
/// so links to them do not resolve. A wikilink to a note under the linked
/// directory must go to that note.
#[cfg(unix)]
#[test]
#[ignore = "BUG: construct_vault walks the vault with WalkDir without follow_links(true), so notes under a symlinked directory are never indexed; PR #522"]
fn issue_522_notes_in_symlinked_directory_are_indexed() {
    let vault = TempVault::from_fixture("flat", "issue522_symlink");
    // The shared folder lives outside the vault (next to it), as in the report.
    let outside = vault.root.parent().unwrap().join("shared");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(
        outside.join("Shared idea.md"),
        "# Shared idea\n\nKept in a folder shared between vaults.\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(Path::new("../shared"), vault.path("shared")).unwrap();
    assert!(vault.path("shared/Shared idea.md").exists());
    vault.write(
        "Linker.md",
        "# Linker\n\nSee [[Shared idea]] for details.\n",
    );

    let mut s = Server::spawn(
        vault,
        Options {
            fixture: "flat",
            ..Options::default()
        },
    );
    let text = s.open("Linker.md");
    let (l, c) = pos_of(&text, "[[Shared idea]]");
    let res = s.definition("Linker.md", (l, c + 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("shared/Shared idea.md", range(0, 0, 0, 1))],
        "[[Shared idea]] must resolve to the note in the symlinked folder"
    );
}
