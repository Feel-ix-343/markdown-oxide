use chrono::Local;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

// `markdown-oxide daily` with a dotted dailynote format (Obsidian "DD.MM.YYYY")
// must create "<DD.MM.YYYY>.md" in the daily notes folder, not "<DD.MM>.md".
#[test]
fn daily_keeps_dots_in_format_name() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let vault: PathBuf = std::env::temp_dir().join(format!(
        "moxide-daily-dots-{}-{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(vault.join(".obsidian")).unwrap();
    fs::write(
        vault.join(".obsidian").join("daily-notes.json"),
        r#"{"folder": "Daily", "format": "DD.MM.YYYY"}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_markdown-oxide"))
        .arg("daily")
        .arg("today")
        .current_dir(&vault)
        .env("EDITOR", "true")
        .status()
        .unwrap();
    assert!(status.success(), "daily command failed: {status:?}");

    let today = Local::now().date_naive();
    let expected = vault
        .join("Daily")
        .join(format!("{}.md", today.format("%d.%m.%Y")));
    let wrong = vault
        .join("Daily")
        .join(format!("{}.md", today.format("%d.%m")));

    let expected_exists = expected.exists();
    let wrong_exists = wrong.exists();
    let _ = fs::remove_dir_all(&vault);

    assert!(expected_exists, "expected note at {}", expected.display());
    assert!(!wrong_exists, "dotted name was truncated to {}", wrong.display());
}
