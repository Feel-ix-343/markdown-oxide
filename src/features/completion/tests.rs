//! Completion tests on in-memory vaults. They need the parser and index (other workers),
//! so they fail with `todo!()` until those land.

use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, Position,
};

use super::completion;
use crate::config::{Case, EmbeddedBlockTransclusionLength, Settings};
use crate::features::Ctx;
use crate::index::Vault;
use crate::model::ParseOptions;

const ROOT: &str = "/tmp/moxide-completion-test-vault";

fn settings() -> Settings {
    Settings {
        dailynote: "%Y-%m-%d".into(),
        new_file_folder_path: String::new(),
        daily_notes_folder: String::new(),
        heading_completions: true,
        title_headings: true,
        unresolved_diagnostics: true,
        semantic_tokens: true,
        tags_in_codeblocks: false,
        references_in_codeblocks: false,
        include_md_extension_md_link: false,
        include_md_extension_wikilink: false,
        hover: true,
        case_matching: Case::Smart,
        inlay_hints: true,
        block_transclusion: true,
        block_transclusion_length: EmbeddedBlockTransclusionLength::Full,
        link_filenames_only: false,
        excluded_folders: vec![],
        heading_slug: false,
        callout_completions: true,
    }
}

fn path(name: &str) -> PathBuf {
    Path::new(ROOT).join(name)
}

fn vault(files: &[(&str, &str)]) -> Vault {
    let mut v = Vault::new(Path::new(ROOT), ParseOptions::default());
    for (name, text) in files {
        v.upsert(&path(name), text);
    }
    v
}

/// Complete in `file` at the position of the `|` marker in its text (the marker is removed).
fn complete_with(
    files: &[(&str, &str)],
    file: &str,
    settings: &Settings,
    open: &[PathBuf],
) -> Vec<CompletionItem> {
    let mut pos = None;
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(name, text)| {
            if *name == file {
                let off = text.find('|').expect("cursor marker");
                let before = &text[..off];
                let line = before.matches('\n').count() as u32;
                let col = before.rsplit('\n').next().unwrap().chars().count() as u32;
                pos = Some(Position::new(line, col));
                (*name, text.replacen('|', "", 1))
            } else {
                (*name, text.to_string())
            }
        })
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
    let v = vault(&refs);
    let ctx = Ctx {
        vault: &v,
        settings,
        open_files: open,
    };
    match completion(&ctx, &path(file), pos.expect("file present")) {
        Some(CompletionResponse::List(list)) => {
            assert!(list.is_incomplete);
            list.items
        }
        Some(CompletionResponse::Array(items)) => items,
        None => vec![],
    }
}

fn complete(files: &[(&str, &str)], file: &str) -> Vec<CompletionItem> {
    complete_with(files, file, &settings(), &[])
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|i| i.label.as_str()).collect()
}

fn edit(item: &CompletionItem) -> (u32, u32, &str) {
    match item.text_edit.as_ref().unwrap() {
        CompletionTextEdit::Edit(e) => {
            (e.range.start.character, e.range.end.character, &e.new_text)
        }
        CompletionTextEdit::InsertAndReplace(_) => panic!("unexpected edit kind"),
    }
}

fn best(items: &[CompletionItem]) -> &CompletionItem {
    items
        .iter()
        .min_by_key(|i| i.sort_text.clone().unwrap_or_default())
        .unwrap()
}

#[test]
fn wikilink_file_completion() {
    let items = complete(
        &[("a.md", "see [[othe|\n"), ("other.md", "# Title\nbody\n")],
        "a.md",
    );
    let item = items
        .iter()
        .find(|i| i.label == "other")
        .expect("file item");
    assert_eq!(item.kind, Some(CompletionItemKind::FILE));
    // `[[` at 4..6, cursor 10; range 6..min(len-1, 12) = 6..10 (line "see [[othe\n" has 11 chars)
    assert_eq!(edit(item), (6, 10, "other]]${2:}"));
    assert_eq!(item.filter_text.as_deref(), Some("other"));
    assert_eq!(best(&items).label, "other");
    assert!(items.len() <= 20);
    // headings are offered too
    assert!(labels(&items).contains(&"other#Title"));
}

#[test]
fn wikilink_heading_setting_and_md_extension() {
    let mut s = settings();
    s.heading_completions = false;
    s.include_md_extension_wikilink = true;
    let items = complete_with(
        &[("a.md", "[[other|\n"), ("other.md", "# Title\nbody\n")],
        "a.md",
        &s,
        &[],
    );
    assert!(!labels(&items).iter().any(|l| l.contains('#')));
    let item = items.iter().find(|i| i.label == "other").unwrap();
    assert!(edit(item).2.starts_with("other.md]]"));
}

#[test]
fn wikilink_alias() {
    let items = complete(
        &[
            ("a.md", "[[nick|\n"),
            ("person.md", "---\naliases: [Nickname]\n---\ntext\n"),
        ],
        "a.md",
    );
    let item = items.iter().find(|i| i.label == "Nickname").expect("alias");
    assert_eq!(item.kind, Some(CompletionItemKind::ENUM));
    assert_eq!(
        item.label_details.as_ref().unwrap().description.as_deref(),
        Some("Alias: person")
    );
    assert_eq!(edit(item).2, "person|${1:Nickname}]]${2:}");
}

#[test]
fn wikilink_unresolved_and_single_unresolved_under_cursor() {
    // `missing` is linked once elsewhere: offered as unresolved.
    let items = complete(&[("a.md", "[[miss|\n"), ("b.md", "[[missing]]\n")], "a.md");
    let item = items
        .iter()
        .find(|i| i.label == "missing")
        .expect("unresolved");
    assert_eq!(item.kind, Some(CompletionItemKind::KEYWORD));
    assert_eq!(
        item.label_details.as_ref().unwrap().description.as_deref(),
        Some("Unresolved")
    );

    // The only use of `typo` is the link being edited: not offered.
    let items = complete(&[("a.md", "[[typo|]]\n"), ("b.md", "x\n")], "a.md");
    assert!(!labels(&items).contains(&"typo"));
}

#[test]
fn empty_wikilink_offers_open_files() {
    let open = vec![path("b.md")];
    let items = complete_with(
        &[("a.md", "[[|\n"), ("b.md", "# H\n"), ("c.md", "x\n")],
        "a.md",
        &settings(),
        &open,
    );
    assert_eq!(labels(&items), vec!["b", "b#H"]);
    assert!(items[0]
        .sort_text
        .as_deref()
        .unwrap()
        .parse::<u64>()
        .is_ok());
}

#[test]
fn markdown_link_completion() {
    let items = complete(
        &[("a.md", "see [](oth|\n"), ("other.md", "# Title\nbody\n")],
        "a.md",
    );
    let item = items.iter().find(|i| i.label == "other").unwrap();
    // title_headings: display defaults to the first heading
    assert_eq!(edit(item), (4, 10, "[${1:Title}](other)"));
    assert_eq!(item.filter_text.as_deref(), Some("[](other"));
    assert_eq!(
        item.insert_text_format,
        Some(tower_lsp::lsp_types::InsertTextFormat::SNIPPET)
    );

    let h = items.iter().find(|i| i.label == "other#Title").unwrap();
    assert_eq!(edit(h).2, "[${1:Title}](other#Title)");
}

#[test]
fn markdown_link_spaces_and_closing_paren() {
    let items = complete(
        &[("a.md", "[x](my no|)\n"), ("my note.md", "body\nmore\n")],
        "a.md",
    );
    let item = items.iter().find(|i| i.label == "my note").unwrap();
    // the existing link `[x](my no)` (0..10) is replaced
    assert_eq!(edit(item), (0, 10, "[${1:x}](<my note>)"));
}

#[test]
fn daily_notes_relative() {
    let today = chrono::Local::now().date_naive();
    let name = today.format("%Y-%m-%d").to_string();
    let items = complete(&[("a.md", "[[toda|\n")], "a.md");
    let item = items
        .iter()
        .find(|i| i.label == format!("today: {name}"))
        .expect("today");
    assert_eq!(item.kind, Some(CompletionItemKind::EVENT));
    assert_eq!(edit(item).2, format!("{name}]]${{2:}}"));
    let all = complete(&[("a.md", "[[ay|\n")], "a.md");
    assert!(labels(&all).iter().any(|l| l.starts_with("yesterday: ")));
}

#[test]
fn unindexed_block_completion() {
    let items = complete(
        &[
            ("a.md", "[[ quick|\n"),
            ("b.md", "first line\nthe quick brown fox\nlast\n"),
            ("c.md", "quick indexed ^abc\n"),
        ],
        "a.md",
    );
    let fox = items
        .iter()
        .find(|i| i.label == "the quick brown fox")
        .unwrap();
    assert_eq!(fox.kind, Some(CompletionItemKind::TEXT));
    let cmd = fox.command.as_ref().unwrap();
    assert_eq!(cmd.command, "apply_edits");
    let (_, _, text) = edit(fox);
    assert!(
        text.starts_with("b#^") && text.ends_with("|${1:quick}]]${2:}"),
        "{text}"
    );
    let id = &text[3..8];
    assert!(id.chars().all(|c| "abcdefg123456789".contains(c)));
    let args = serde_json::to_string(&cmd.arguments).unwrap();
    assert!(args.contains(&format!("   ^{id}")));
    assert!(args.contains("\"line\":1") && args.contains("\"character\":19"));
    assert!(fox
        .documentation
        .as_ref()
        .map(|d| format!("{d:?}").contains("**the quick brown fox**"))
        .unwrap());

    let indexed = items
        .iter()
        .find(|i| i.label == "quick indexed ^abc")
        .unwrap();
    assert_eq!(indexed.kind, Some(CompletionItemKind::REFERENCE));
    assert!(indexed.command.is_none());
    assert!(edit(indexed).2.starts_with("c#^abc|"));
    // the line being typed is not offered
    assert!(!labels(&items).contains(&"[[ quick"));
}

#[test]
fn tag_completion() {
    let items = complete(
        &[
            ("a.md", "text #pro|\n"),
            ("b.md", "#project #project/sub #other\n"),
            ("c.md", "#project\n"),
        ],
        "a.md",
    );
    assert_eq!(best(&items).label, "project");
    let item = items.iter().find(|i| i.label == "project").unwrap();
    assert_eq!(edit(item), (5, 9, "#project"));
    assert_eq!(item.filter_text.as_deref(), Some("#project"));
    // unique by name
    assert_eq!(
        labels(&items).iter().filter(|l| **l == "project").count(),
        1
    );
    // the tag being typed is excluded
    assert!(!labels(&items).contains(&"pro"));
}

#[test]
fn tag_under_cursor_only_excluded_in_current_file() {
    // b.md has `#same` at the same line/column as the cursor in a.md; main dropped it.
    let items = complete(&[("a.md", "#sam|\n"), ("b.md", "#same\n")], "a.md");
    assert!(labels(&items).contains(&"same"));
}

#[test]
fn footnote_completion() {
    let items = complete(
        &[("a.md", "text [|\n\n[^1]: first note\n[^2]: second\n")],
        "a.md",
    );
    assert_eq!(labels(&items), vec!["^1", "^2"]);
    assert!(items[0]
        .filter_text
        .as_deref()
        .unwrap()
        .starts_with("^1[^1]: first note"));
    assert!(items[0].sort_text.is_none());
}

#[test]
fn callout_completion() {
    let items = complete(&[("a.md", "> > |\n")], "a.md");
    assert_eq!(items.len(), 27); // all callout types (main cut at 20)
    assert_eq!(items.last().unwrap().label, "cite");
    assert_eq!(items[0].label, "note");
    assert_eq!(
        edit(&items[0]),
        (0, 4, "> > [!note] ${1:Title}\n> > ${2:Description}")
    );
    assert_eq!(items[0].filter_text.as_deref(), Some("> > note"));
    assert_eq!(
        items[2].label_details.as_ref().unwrap().detail.as_deref(),
        Some("alias of Abstract")
    );
}

#[test]
fn no_completion_in_code_and_no_panic_at_column_zero() {
    let items = complete(&[("a.md", "```\n[[a|\n```\n"), ("ab.md", "x\n")], "a.md");
    assert!(items.is_empty());
    // column 0 on various lines must not panic
    for text in ["|", "|#tag\n", "|[[\n", "|](\n", "|\n"] {
        let _ = complete(&[("a.md", text)], "a.md");
    }
}
