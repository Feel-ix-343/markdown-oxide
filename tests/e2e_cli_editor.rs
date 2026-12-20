//! End-to-end CLI tests: `markdown-oxide config` / `daily` open the file in `$EDITOR`
//! (issue #482). Each test runs the real binary against a scratch vault with a fake
//! editor script that records the argv it was started with.
//!
//! `E2E_SERVER_BIN` runs these against another build, as for the LSP tests.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    /// A scratch dir holding `my vault/` (with `.moxide.toml`), `home/` and
    /// `bin dir/fake-editor`. Both the vault and the editor's path contain a space.
    fn new(name: &str) -> Scratch {
        let root =
            std::env::temp_dir().join(format!("moxide-cli-editor-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("my vault")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("bin dir")).unwrap();
        fs::write(root.join("my vault/.moxide.toml"), "").unwrap();

        let editor = root.join("bin dir/fake-editor");
        fs::write(
            &editor,
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$FAKE_LOG\"\n",
        )
        .unwrap();
        fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
        Scratch { root }
    }

    fn vault(&self) -> PathBuf {
        self.root.join("my vault")
    }

    fn editor(&self) -> PathBuf {
        self.root.join("bin dir/fake-editor")
    }

    fn log(&self) -> PathBuf {
        self.root.join("argv.log")
    }

    /// Runs `markdown-oxide <args>` in the vault with the given EDITOR/VISUAL.
    fn run(&self, editor: &str, visual: Option<&str>, args: &[&str]) -> Output {
        let bin = std::env::var_os("E2E_SERVER_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_markdown-oxide")));
        let mut command = Command::new(bin);
        command
            .args(args)
            .current_dir(self.vault())
            .env("HOME", self.root.join("home"))
            .env("FAKE_LOG", self.log())
            .env("EDITOR", editor);
        match visual {
            Some(v) => command.env("VISUAL", v),
            None => command.env_remove("VISUAL"),
        };
        command.output().unwrap()
    }

    /// The argv the fake editor received (without argv[0]), one entry per line.
    fn editor_argv(&self, output: &Output) -> Vec<String> {
        assert!(
            output.status.success(),
            "markdown-oxide failed: {:?}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let log = fs::read_to_string(self.log()).expect("fake editor was not started");
        log.lines().map(str::to_string).collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

/// #482: `EDITOR="<editor> --flag 'a b'" markdown-oxide config` failed with
/// "No such file or directory (os error 2)".
#[test]
fn config_opens_editor_with_arguments() {
    let s = Scratch::new("config");
    let editor = format!("{} --flag 'a b'", quoted(&s.editor()));
    let output = s.run(&editor, None, &["config"]);

    assert_eq!(
        s.editor_argv(&output),
        [
            "--flag".to_string(),
            "a b".to_string(),
            s.vault().join(".moxide.toml").display().to_string(),
        ]
    );
}

/// #482: the same for `markdown-oxide daily`.
#[test]
fn daily_opens_editor_with_arguments() {
    let s = Scratch::new("daily");
    let editor = format!("{} --flag 'a b'", quoted(&s.editor()));
    let output = s.run(&editor, None, &["daily", "2025-01-06"]);

    assert_eq!(
        s.editor_argv(&output),
        [
            "--flag".to_string(),
            "a b".to_string(),
            s.vault().join("2025-01-06.md").display().to_string(),
        ]
    );
}

/// A blank EDITOR counts as unset and falls through to VISUAL, rather than running
/// the note file as a program.
#[test]
fn empty_editor_falls_back_to_visual() {
    let s = Scratch::new("empty");
    let visual = format!("{} --visual", quoted(&s.editor()));
    let output = s.run("", Some(&visual), &["config"]);

    assert_eq!(
        s.editor_argv(&output),
        [
            "--visual".to_string(),
            s.vault().join(".moxide.toml").display().to_string(),
        ]
    );
}
