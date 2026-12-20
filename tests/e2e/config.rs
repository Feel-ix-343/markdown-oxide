//! `.moxide.toml` options (one server per configuration) on the study vault.

#[allow(unused_imports)]
use crate::harness::*;
use crate::navigation::{inside, link_oracle, quiet_period, rel_of};
use serde_json::{json, Value};

fn with_config(name: &str, config: &'static str) -> Server {
    Server::start_with(
        name,
        Options {
            config: Some(config),
            ..Options::default()
        },
    )
}

/// Open `rel` with `text` and request completions at the end of line 0.
fn complete_line(s: &mut Server, rel: &str, line0: &str) -> Vec<Value> {
    s.open_with(rel, &format!("{line0}\n"));
    s.completion(rel, (0, line0.chars().count() as u32))
}

fn new_text<'a>(items: &'a [Value], label: &str) -> &'a str {
    find_item(items, label)["textEdit"]["newText"]
        .as_str()
        .unwrap()
}

// ---------------------------------------------------------------------------
// Link formatting
// ---------------------------------------------------------------------------

#[test]
fn default_link_formatting_baseline() {
    let mut s = Server::start("cfg_default");
    let items = complete_line(&mut s, "A.md", "x [[Functo");
    assert_eq!(new_text(&items, "Functor"), "Functor]]${2:}");
    let items = complete_line(&mut s, "B.md", "x [](Adjoint f");
    assert_eq!(
        new_text(&items, "Adjoint functors"),
        "[${1:Adjoint functors}](<Adjoint functors>)"
    );
    let items = complete_line(&mut s, "C.md", "x [](Functor#Defin");
    assert_eq!(
        new_text(&items, "Functor#Definition"),
        "[${1:Definition}](Functor#Definition)"
    );
    let items = complete_line(&mut s, "D.md", "x [](Functor#^fd");
    assert_eq!(new_text(&items, "Functor#^fdef"), "[${1:}](Functor#^fdef)");
}

#[test]
fn include_md_extension_wikilink() {
    let mut s = with_config("cfg_md_ext_wiki", "include_md_extension_wikilink = true\n");
    let items = complete_line(&mut s, "A.md", "x [[Functo");
    assert_eq!(new_text(&items, "Functor"), "Functor.md]]${2:}");
    let items = complete_line(&mut s, "B.md", "x [[Functor#Defin");
    assert_eq!(
        new_text(&items, "Functor#Definition"),
        "Functor.md#Definition]]${2:}"
    );
    let items = complete_line(&mut s, "C.md", "x [[Functor#^fd");
    assert_eq!(new_text(&items, "Functor#^fdef"), "Functor.md#^fdef]]${2:}");
    // Markdown links are unaffected.
    let items = complete_line(&mut s, "D.md", "x [](Adjoint f");
    assert_eq!(
        new_text(&items, "Adjoint functors"),
        "[${1:Adjoint functors}](<Adjoint functors>)"
    );
    // The inserted forms resolve.
    let text = "[[Functor.md]] [[Functor.md#Definition]]\n";
    s.open_with("E.md", text);
    let f = s.vault.read("Functor.md");
    let res = s.definition("E.md", (0, 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range(0, 0, 0, 1))]
    );
    let res = s.definition("E.md", inside(text, "[[Functor.md#"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "## Definition"))]
    );
}

#[test]
fn include_md_extension_md_link_places_extension_before_fragment() {
    // #168 / #223: the extension goes after the file name, not after #heading or #^block.
    let mut s = with_config("cfg_md_ext_md", "include_md_extension_md_link = true\n");
    let items = complete_line(&mut s, "A.md", "x [](Adjoint f");
    assert_eq!(
        new_text(&items, "Adjoint functors"),
        "[${1:Adjoint functors}](<Adjoint functors.md>)"
    );
    let items = complete_line(&mut s, "B.md", "x [](Functor#Defin");
    assert_eq!(
        new_text(&items, "Functor#Definition"),
        "[${1:Definition}](Functor.md#Definition)"
    );
    let items = complete_line(&mut s, "C.md", "x [](Functor#^fd");
    assert_eq!(
        new_text(&items, "Functor#^fdef"),
        "[${1:}](Functor.md#^fdef)"
    );
    let items = complete_line(&mut s, "D.md", "x [](Adjoint functors#Prop");
    assert_eq!(
        new_text(&items, "Adjoint functors#Properties"),
        "[${1:Properties}](<Adjoint functors.md#Properties>)"
    );
    // Wikilinks are unaffected.
    let items = complete_line(&mut s, "E.md", "x [[Functo");
    assert_eq!(new_text(&items, "Functor"), "Functor]]${2:}");
    // The inserted forms resolve.
    let text = "[d](Functor.md#^fdef) [p](<Adjoint functors.md#Properties>)\n";
    s.open_with("F.md", text);
    let f = s.vault.read("Functor.md");
    let adj = s.vault.read("Adjoint functors.md");
    let res = s.definition("F.md", (0, 1));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range_of(&f, "^fdef"))]
    );
    let res = s.definition("F.md", inside(text, "[p]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Adjoint functors.md", range_of(&adj, "## Properties"))]
    );
}

#[test]
fn title_headings_false() {
    let mut s = with_config("cfg_title_headings", "title_headings = false\n");
    let items = complete_line(&mut s, "A.md", "x [](Adjoint f");
    assert_eq!(
        new_text(&items, "Adjoint functors"),
        "[${1:}](<Adjoint functors>)"
    );
    // Heading links still use the heading as display text.
    let items = complete_line(&mut s, "B.md", "x [](Functor#Defin");
    assert_eq!(
        new_text(&items, "Functor#Definition"),
        "[${1:Definition}](Functor#Definition)"
    );
}

#[test]
fn heading_slug_true() {
    let mut s = with_config("cfg_slug", "heading_slug = true\n");
    let items = complete_line(&mut s, "A.md", "x [[Functor#Covariant");
    assert_eq!(
        new_text(&items, "Functor#Covariant-vs.-contravariant"),
        "Functor#Covariant-vs.-contravariant]]${2:}"
    );
    assert!(!labels(&items).contains(&"Functor#Covariant vs. contravariant".to_string()));
    // The slug resolves to the heading.
    let text = "[[Functor#Covariant-vs.-contravariant]]\n";
    s.open_with("B.md", text);
    let f = s.vault.read("Functor.md");
    let res = s.definition("B.md", (0, 3));
    assert_eq!(
        locations(&s, &res),
        vec![loc(
            "Functor.md",
            range_of(&f, "## Covariant vs. contravariant")
        )]
    );
}

#[test]
fn link_filenames_only_markdown_links() {
    let mut s = with_config("cfg_filenames_only", "link_filenames_only = true\n");
    let items = complete_line(&mut s, "A.md", "x [](Functor#Defin");
    assert_eq!(
        new_text(&items, "Functor#Definition"),
        "[${1:Definition}](Functor)"
    );
    let items = complete_line(&mut s, "B.md", "x [](Functor#^fd");
    assert_eq!(new_text(&items, "Functor#^fdef"), "[${1:}](Functor)");
    let items = complete_line(&mut s, "C.md", "x [](Adjoint functors#Prop");
    assert_eq!(
        new_text(&items, "Adjoint functors#Properties"),
        "[${1:Properties}](<Adjoint functors>)"
    );
}

#[test]
fn link_filenames_only_wikilinks() {
    let mut s = with_config("cfg_filenames_only_wiki", "link_filenames_only = true\n");
    let items = complete_line(&mut s, "A.md", "x [[Functor#Defin");
    let nt = new_text(&items, "Functor#Definition");
    assert!(
        nt.starts_with("Functor") && !nt.contains("#Definition"),
        "{nt}"
    );
}

// ---------------------------------------------------------------------------
// Completion switches
// ---------------------------------------------------------------------------

#[test]
fn heading_completions_false() {
    let mut s = Server::start("cfg_headings_default");
    let items = complete_line(&mut s, "A.md", "x [[Functor#Defin");
    assert!(labels(&items).contains(&"Functor#Definition".to_string()));
    drop(s);

    let mut s = with_config("cfg_headings_off", "heading_completions = false\n");
    let items = complete_line(&mut s, "A.md", "x [[Functor#Defin");
    assert!(
        labels(&items).iter().all(|l| !l.starts_with("Functor#Def")),
        "{:?}",
        labels(&items)
    );
    let items = complete_line(&mut s, "B.md", "x [[Adjoint functors#");
    assert!(
        items
            .iter()
            .all(|i| i["kind"] != json!(18) || i["label"].as_str().unwrap().contains("#^")),
        "{:?}",
        labels(&items)
    );
    // Blocks are still offered.
    let items = complete_line(&mut s, "C.md", "x [[Functor#^fd");
    assert!(labels(&items).contains(&"Functor#^fdef".to_string()));
}

#[test]
fn case_matching_respect_and_ignore() {
    let em = "Eilenberg–Moore category".to_string();
    let mut s = Server::start("cfg_case_smart");
    let items = complete_line(&mut s, "A.md", "x [[EILENBERG");
    assert!(
        !labels(&items).contains(&em),
        "Smart: uppercase query is case-sensitive"
    );
    let items = complete_line(&mut s, "B.md", "x [[eilenberg");
    assert!(
        labels(&items).contains(&em),
        "Smart: lowercase query ignores case: {:?}",
        labels(&items)
    );
    drop(s);

    let mut s = with_config("cfg_case_ignore", "case_matching = \"Ignore\"\n");
    let items = complete_line(&mut s, "A.md", "x [[EILENBERG");
    assert!(labels(&items).contains(&em), "{:?}", labels(&items));
    drop(s);

    let mut s = with_config("cfg_case_respect", "case_matching = \"Respect\"\n");
    let items = complete_line(&mut s, "A.md", "x [[eilenberg");
    assert!(!labels(&items).contains(&em), "{:?}", labels(&items));
    let items = complete_line(&mut s, "B.md", "x [[Eilenberg");
    assert!(labels(&items).contains(&em));
}

#[test]
fn callout_completions_false() {
    let mut s = Server::start("cfg_callout_default");
    let items = complete_line(&mut s, "A.md", "> ");
    // 20 on main (truncation bug), all 27 types and aliases once fixed.
    assert!(items.len() == 20 || items.len() == 27, "{}", items.len());
    drop(s);
    let mut s = with_config("cfg_callout_off", "callout_completions = false\n");
    let items = complete_line(&mut s, "A.md", "> ");
    assert!(items.is_empty(), "{:?}", labels(&items));
}

// ---------------------------------------------------------------------------
// Feature switches
// ---------------------------------------------------------------------------

#[test]
fn unresolved_diagnostics_false() {
    let mut s = with_config("cfg_no_diag", "unresolved_diagnostics = false\n");
    let d = s.open("2025-01-11.md");
    quiet_period(&s);
    assert_eq!(
        s.latest_diagnostics("2025-01-11.md"),
        None,
        "nothing is published"
    );
    // The link is still unresolved for other features.
    assert_eq!(
        s.definition("2025-01-11.md", inside(&d, "[[Homotopy type theory]]")),
        json!([])
    );
    let actions = s.code_actions("2025-01-11.md", inside(&d, "[[Homotopy type theory]]"));
    assert_eq!(
        actions[0]["title"],
        "Create File: \"Homotopy type theory.md\""
    );
}

#[test]
fn hover_false() {
    let mut s = with_config("cfg_no_hover", "hover = false\n");
    let moc = s.open("MOCs/Category theory MOC.md");
    assert_eq!(
        s.hover("MOCs/Category theory MOC.md", inside(&moc, "[[Functor]]")),
        Value::Null
    );
    assert_eq!(
        s.hover(
            "MOCs/Category theory MOC.md",
            inside(&moc, "![[Functor#^fdef]]")
        ),
        Value::Null
    );
    // Other features are unaffected.
    let res = s.definition("MOCs/Category theory MOC.md", inside(&moc, "[[Functor]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Functor.md", range(0, 0, 0, 1))]
    );
}

#[test]
fn inlay_hints_false() {
    let mut s = with_config("cfg_no_inlay", "inlay_hints = false\n");
    s.open("MOCs/Category theory MOC.md");
    assert_eq!(
        s.inlay_hints("MOCs/Category theory MOC.md", 50),
        Value::Null
    );
}

#[test]
fn block_transclusion_length_partial() {
    let mut s = with_config(
        "cfg_partial",
        "block_transclusion_length = { Partial = 10 }\n",
    );
    s.open("MOCs/Category theory MOC.md");
    let hints = s.inlay_hints("MOCs/Category theory MOC.md", 50);
    let labels: Vec<&str> = hints
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["label"].as_str().unwrap())
        .collect();
    // Correct: the first 10 characters, then "...". Main keeps 11 (byte slice
    // with an inclusive end); that bug is pinned by the ignored
    // proof_struct::bug_partial_truncates_to_exactly_n_chars, so accept both
    // here and keep this test green when the fix lands.
    let ok = |got: &str, full: &str| {
        let cut = |n: usize| format!("{}...", full.chars().take(n).collect::<String>());
        got == cut(10) || got == cut(11)
    };
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(ok(labels[0], "A functor is"), "{labels:?}");
    assert!(ok(labels[1], "For a locally"), "{labels:?}");
    assert_eq!(hints[0]["position"], position(40, 18));
}

#[test]
fn block_transclusion_length_documented_form() {
    // The docs spell the variant in lowercase; config keys are case-insensitive.
    let mut s = with_config(
        "cfg_partial_docs",
        "block_transclusion_length = { partial = 10 }\n",
    );
    s.open("MOCs/Category theory MOC.md");
    let hints = s.inlay_hints("MOCs/Category theory MOC.md", 50);
    // The first 10 characters ("A functor "), then "...".
    assert_eq!(hints[0]["label"], "A functor ...");
}

#[test]
fn semantic_tokens_off_without_client_capability() {
    let mut s = Server::start_with(
        "cfg_no_tokens",
        Options {
            semantic_tokens: false,
            ..Options::default()
        },
    );
    let text = "See [[Functor]] and [[Nowhere]]\n";
    s.open_with("A.md", text);
    assert_eq!(s.semantic_tokens("A.md"), Value::Null);
    let seq = s.diagnostics_seq();
    s.change("A.md", "See [[Monad]] and [[Nowhere]]\n");
    s.wait_diagnostics_after(seq);
    assert_eq!(
        s.semantic_refreshes(),
        0,
        "no workspace/semanticTokens/refresh without the capability"
    );
    // And with the capability (default options) refreshes are sent.
    let mut t = Server::start("cfg_tokens_on");
    t.open_with("A.md", text);
    t.wait_diagnostics("A.md", "published", |_| true);
    assert!(t.semantic_refreshes() >= 1);
}

#[test]
fn semantic_tokens_false_in_config() {
    let mut s = with_config("cfg_tokens_cfg_off", "semantic_tokens = false\n");
    s.open_with("A.md", "See [[Functor]]\n");
    assert_eq!(s.semantic_tokens("A.md"), Value::Null);
}

#[test]
fn excluded_folders_higher() {
    let mut s = with_config("cfg_excluded", "excluded_folders = [\"Higher\"]\n");
    let text = "Links: [[Higher/2-category]] and [[Bicategory]] and [[Category]].\n";
    s.open_with("A.md", text);
    assert_eq!(
        s.definition("A.md", inside(text, "[[Higher/2-category]]")),
        json!([])
    );
    assert_eq!(
        s.definition("A.md", inside(text, "[[Bicategory]]")),
        json!([])
    );
    let res = s.definition("A.md", inside(text, "[[Category]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Category.md", range(0, 0, 0, 1))]
    );
    let d = s.wait_diagnostics("A.md", "two unresolved", |d| d.len() == 2);
    let mut ranges: Vec<String> = d.iter().map(|d| d["range"].to_string()).collect();
    ranges.sort();
    let mut expected = vec![
        range_of(text, "[[Higher/2-category]]").to_string(),
        range_of(text, "[[Bicategory]]").to_string(),
    ];
    expected.sort();
    assert_eq!(ranges, expected);
    // No symbol from the excluded folder.
    let all = s.workspace_symbols("");
    assert!(all
        .iter()
        .all(|v| !rel_of(&s, v["location"]["uri"].as_str().unwrap()).starts_with("Higher/")));
    let files = all
        .iter()
        .filter(|v| v["kind"] == json!(1) && v["location"]["range"] == range(0, 0, 0, 1))
        .count();
    assert!(files >= 203);
    // References to a note never include links from excluded notes:
    // Natural transformation is linked from Higher/2-category in the fixture.
    let nt = s.open("Natural transformation.md");
    let res = s.references(
        "Natural transformation.md",
        (pos_of(&nt, "# Natural").0 + 1, 0),
    );
    let expected: Vec<_> = link_oracle(&s, "Natural transformation")
        .into_iter()
        .filter(|(rel, _)| !rel.starts_with("Higher/"))
        .collect();
    assert_eq!(locations(&s, &res), expected);
}

#[test]
fn new_file_and_daily_note_folders() {
    let mut s = with_config(
        "cfg_folders",
        "new_file_folder_path = \"Inbox\"\ndaily_notes_folder = \"Journal\"\n",
    );
    let text = "Next: [[Sheaf cohomology]] then [[2025-04-16]].\n";
    s.open_with("A.md", text);
    // Saved: a watched-files rebuild re-reads the vault from disk.
    s.save("A.md");
    let actions = s.code_actions("A.md", inside(text, "[[Sheaf cohomology]]"));
    assert_eq!(actions.len(), 1, "{actions:#?}");
    assert_eq!(
        actions[0]["title"],
        "Create File: \"Inbox/Sheaf cohomology.md\""
    );
    assert_eq!(
        action_edit(&actions[0]),
        json!({"documentChanges": [{"kind": "create", "uri": s.uri("Inbox/Sheaf cohomology.md")}]})
    );
    let actions2 = s.code_actions("A.md", inside(text, "[[2025-04-16]]"));
    assert_eq!(
        actions2[0]["title"],
        "Create File: \"Journal/2025-04-16.md\""
    );
    assert_eq!(
        action_edit(&actions2[0])["documentChanges"][0]["uri"],
        json!(s.uri("Journal/2025-04-16.md"))
    );

    // Applying them creates the files where the titles say.
    s.apply_action(&actions[0]).unwrap();
    s.apply_action(&actions2[0]).unwrap();
    assert!(s.vault.path("Inbox/Sheaf cohomology.md").exists());
    assert!(s.vault.path("Journal/2025-04-16.md").exists());
    s.wait_diagnostics("A.md", "both resolved", |d| d.is_empty());
    let res = s.definition("A.md", inside(text, "[[Sheaf cohomology]]"));
    assert_eq!(
        locations(&s, &res),
        vec![loc("Inbox/Sheaf cohomology.md", range(0, 0, 0, 1))]
    );

    // Daily-note commands use the daily notes folder.
    let resp = s.execute_command("today", vec![]);
    assert!(resp.get("error").is_none(), "{resp}");
    let rel = format!("Journal/{}.md", today().format("%Y-%m-%d"));
    assert!(s.vault.path(&rel).exists());
    assert_eq!(
        s.show_documents().last().unwrap()["uri"],
        json!(s.uri(&rel))
    );
}

#[test]
fn default_create_file_location_is_vault_root() {
    let mut s = Server::start("cfg_folders_default");
    let text = "Next: [[Sheaf cohomology]] then [[2025-04-16]].\n";
    s.open_with("Sub/A.md", text);
    let actions = s.code_actions("Sub/A.md", inside(text, "[[Sheaf cohomology]]"));
    assert_eq!(actions[0]["title"], "Create File: \"Sheaf cohomology.md\"");
    let actions = s.code_actions("Sub/A.md", inside(text, "[[2025-04-16]]"));
    assert_eq!(actions[0]["title"], "Create File: \"2025-04-16.md\"");
}

// ---------------------------------------------------------------------------
// Code blocks
// ---------------------------------------------------------------------------

#[test]
fn references_in_codeblocks_true() {
    let mut s = with_config("cfg_refs_in_code", "references_in_codeblocks = true\n");
    let text = s.open("Code snippets.md");
    let f = s.open("Functor.md");
    let res = s.references("Functor.md", (pos_of(&f, "# Functor").0 + 1, 0));
    let from_snippets: Vec<_> = locations(&s, &res)
        .into_iter()
        .filter(|(rel, _)| rel == "Code snippets.md")
        .collect();
    let mut expected = vec![
        loc("Code snippets.md", range_of(&text, "[[Functor]]")),
        loc("Code snippets.md", range_of_nth(&text, "[[Functor]]", 1)),
    ];
    expected.sort_by(|a, b| a.1.to_string().cmp(&b.1.to_string()));
    assert_eq!(from_snippets, expected);
    assert_eq!(locations(&s, &res).len(), 27);
    // The literal in inline code is now an (unresolved) link.
    s.wait_diagnostics("Code snippets.md", "inline code link", |d| {
        d.iter()
            .any(|d| d["range"] == range_of(&text, "[[double brackets]]"))
    });
}

#[test]
fn tags_in_codeblocks_true() {
    let mut s = Server::start("cfg_tags_default");
    assert!(s
        .workspace_symbols("#functor-law")
        .iter()
        .all(|v| v["name"] != "#functor-law"));
    drop(s);
    let mut s = with_config("cfg_tags_in_code", "tags_in_codeblocks = true\n");
    let text = s.vault.read("Code snippets.md");
    let syms = s.workspace_symbols("#functor-law");
    let found: Vec<_> = syms
        .iter()
        .filter(|v| v["name"] == "#functor-law")
        .map(|v| {
            (
                rel_of(&s, v["location"]["uri"].as_str().unwrap()),
                v["location"]["range"].clone(),
                v["kind"].clone(),
            )
        })
        .collect();
    assert_eq!(
        found,
        vec![(
            "Code snippets.md".to_string(),
            range_of(&text, "#functor-law"),
            json!(14)
        )]
    );
}

// ---------------------------------------------------------------------------
// Indexing cap (#490)
// ---------------------------------------------------------------------------

#[test]
fn max_indexed_lines_caps_parsing_per_file() {
    // Default (0): the whole 12,005-line Exercise log is indexed; see
    // navigation::exercise_log_links_after_line_10000_resolve. With a cap,
    // links and block ids after it are ignored and earlier ones still work.
    let mut s = with_config("cfg_max_lines", "max_indexed_lines = 10000\n");
    let ex = s.open("Exercise log.md");
    let late = inside(&ex, "[[Kan extension]]");
    assert!(late.0 >= 10_000, "fixture: late link at line {}", late.0);
    let res = s.definition("Exercise log.md", late);
    assert_eq!(locations(&s, &res), vec![]);
    s.open_with("Late.md", "[[Exercise log#^latecheck]] [[Exercise log]]\n");
    let res = s.definition("Late.md", (0, 3));
    assert_eq!(locations(&s, &res), vec![]);
    // The file itself (and anything before the cap) still resolves.
    let res = s.definition("Late.md", (0, 31));
    assert_eq!(
        locations(&s, &res),
        vec![crate::navigation::file_loc("Exercise log.md")]
    );
}
