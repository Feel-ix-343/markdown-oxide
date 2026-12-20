//! Editing flows on the study vault: diagnostics, creating link targets,
//! interactive link edits, and renames (applied through the editor side).

#[allow(unused_imports)]
use crate::harness::*;
use crate::navigation::{frontmatter_tag_oracle, inside, link_oracle, rel_of};
use serde_json::{json, Value};

fn diag(r: Value, message: &str) -> Value {
    json!({"range": r, "message": message, "severity": 3, "source": "markdown-oxide"})
}

/// (rel path, range, newText) for every text edit of a WorkspaceEdit's
/// `documentChanges`, sorted; resource operations are returned separately.
fn edit_triples(s: &Server, edit: &Value) -> (Vec<(String, Value, String)>, Vec<Value>) {
    let mut edits = vec![];
    let mut ops = vec![];
    for op in edit["documentChanges"].as_array().expect("documentChanges") {
        if op.get("kind").is_some() {
            ops.push(op.clone());
            continue;
        }
        let rel = rel_of(s, op["textDocument"]["uri"].as_str().unwrap());
        for e in op["edits"].as_array().unwrap() {
            edits.push((
                rel.clone(),
                e["range"].clone(),
                e["newText"].as_str().unwrap().to_string(),
            ));
        }
    }
    edits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    (edits, ops)
}

/// Text of `range` (single line) in `rel` on disk.
fn text_at(s: &Server, rel: &str, r: &Value) -> String {
    let text = s.vault.read(rel);
    let line = text
        .lines()
        .nth(r["start"]["line"].as_u64().unwrap() as usize)
        .unwrap();
    let chars: Vec<char> = line.chars().collect();
    chars[r["start"]["character"].as_u64().unwrap() as usize
        ..r["end"]["character"].as_u64().unwrap() as usize]
        .iter()
        .collect()
}

fn token_types(s: &mut Server, rel: &str) -> Vec<u64> {
    let data = s.semantic_tokens(rel)["data"].clone();
    data.as_array()
        .unwrap()
        .chunks(5)
        .map(|c| c[3].as_u64().unwrap())
        .collect()
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[test]
fn daily_note_initial_diagnostics_exact() {
    let mut s = Server::start("diag_daily");
    let d = s.open("2025-01-06.md");
    let expected = vec![diag(range_of(&d, "[[2025-01-05]]"), "Unresolved Reference")];
    assert_eq!(expected[0]["range"], range(6, 10, 6, 24));
    let got = s.wait_diagnostics("2025-01-06.md", "published", |_| true);
    assert_eq!(got, expected);
    // The last daily note links one day past the end of the series.
    let d = s.open("2025-04-15.md");
    let got = s.wait_diagnostics("2025-04-15.md", "published", |_| true);
    let link = if d.contains("[[2025-04-16]]") {
        "[[2025-04-16]]"
    } else {
        "[tomorrow](2025-04-16)"
    };
    assert_eq!(got, vec![diag(range_of(&d, link), "Unresolved Reference")]);
}

#[test]
fn unresolved_used_n_times_message() {
    let mut s = Server::start("diag_used_n");
    let d = s.open("2025-01-11.md");
    // Wikilinks and markdown links to the missing note both count.
    let n = occurrences(
        &s,
        &[
            "[[Homotopy type theory]]",
            "[Homotopy type theory](<Homotopy type theory.md>)",
        ],
    )
    .len();
    assert_eq!(n, 12);
    let got = s.wait_diagnostics("2025-01-11.md", "published", |_| true);
    assert_eq!(
        got,
        vec![diag(
            range_of(&d, "[[Homotopy type theory]]"),
            &format!("Unresolved Reference used {n} times")
        )]
    );
}

/// Line numbers inside column-0 ``` fences.
fn fenced_lines(text: &str) -> Vec<u32> {
    let mut out = vec![];
    let mut in_fence = false;
    for (i, l) in text.lines().enumerate() {
        if l.starts_with("```") {
            in_fence = !in_fence;
            out.push(i as u32);
        } else if in_fence {
            out.push(i as u32);
        }
    }
    out
}

#[test]
fn no_diagnostics_or_references_inside_code() {
    let mut s = Server::start("diag_code");
    let text = s.open("Code snippets.md");
    let fenced = fenced_lines(&text);
    assert!(fenced.len() > 60);
    let inline_line = pos_of(&text, "`[[double brackets]]`").0;
    let got = s.wait_diagnostics("Code snippets.md", "published", |_| true);
    for d in &got {
        let line = d["range"]["start"]["line"].as_u64().unwrap() as u32;
        assert!(
            !fenced.contains(&line),
            "diagnostic inside a ``` fence: {d}"
        );
        assert_ne!(line, inline_line, "diagnostic inside inline code: {d}");
    }
    // The 60 `[[Category]]` in the rust block are not references; the real
    // links after the code are.
    let cat = s.open("Category.md");
    let refs = s.references("Category.md", (pos_of(&cat, "# Category").0 + 1, 0));
    assert!(locations(&s, &refs)
        .iter()
        .all(|(rel, _)| rel != "Code snippets.md"));
    let refs = s.references(
        "Code snippets.md",
        inside(&text, "[[Natural transformation]]"),
    );
    assert!(locations(&s, &refs).contains(&loc(
        "Code snippets.md",
        range_of(&text, "[[Natural transformation]]")
    )));
    // Only the inline-code-free [[Functor]] on that line counts.
    let functor_refs: Vec<_> = link_oracle(&s, "Functor")
        .into_iter()
        .filter(|(rel, _)| rel == "Code snippets.md")
        .collect();
    let f = s.open("Functor.md");
    let refs = s.references("Functor.md", (pos_of(&f, "# Functor").0 + 1, 0));
    let from_snippets: Vec<_> = locations(&s, &refs)
        .into_iter()
        .filter(|(rel, _)| rel == "Code snippets.md")
        .collect();
    assert_eq!(from_snippets, functor_refs);
    assert_eq!(from_snippets.len(), 1);
    // Tags inside code are not tags.
    let refs = s.workspace_symbols("#functor-law");
    assert!(refs.iter().all(|v| v["name"] != "#functor-law"));
}

#[test]
fn no_diagnostic_for_link_in_list_indented_fence() {
    let mut s = Server::start("diag_list_fence");
    s.open("Code snippets.md");
    let got = s.wait_diagnostics("Code snippets.md", "published", |_| true);
    assert_eq!(got, Vec::<Value>::new());
}

#[test]
fn tilde_fence_links_are_not_references() {
    let mut s = Server::start("tilde_fence");
    let m = s.open("Monad.md");
    let refs = s.references("Monad.md", (pos_of(&m, "# Monad").0 + 1, 0));
    let from_snippets: Vec<_> = locations(&s, &refs)
        .into_iter()
        .filter(|(rel, _)| rel == "Code snippets.md")
        .collect();
    let text = s.vault.read("Code snippets.md");
    // Only the real link after the list fence: "2. Check the laws against [[Monad#Definition]]".
    assert_eq!(
        from_snippets,
        vec![loc(
            "Code snippets.md",
            range_of(&text, "[[Monad#Definition]]")
        )]
    );
}

// ---------------------------------------------------------------------------
// Creating link targets
// ---------------------------------------------------------------------------

#[test]
fn creating_target_by_didopen_clears_diagnostic() {
    let mut s = Server::start("create_didopen");
    let text = "Plan: read about [[Sheaf cohomology]] next.\n";
    s.open_with("Draft.md", text);
    s.wait_diagnostics("Draft.md", "unresolved link", |d| {
        d == [diag(
            range_of(text, "[[Sheaf cohomology]]"),
            "Unresolved Reference",
        )]
    });
    assert_eq!(s.definition("Draft.md", inside(text, "[[Sheaf")), json!([]));
    // The editor creates the note and opens it.
    s.vault.write("Sheaf cohomology.md", "# Sheaf cohomology\n");
    s.open("Sheaf cohomology.md");
    s.wait_diagnostics("Draft.md", "cleared", |d| d.is_empty());
    let res = s.definition("Draft.md", inside(text, "[[Sheaf"));
    assert_eq!(
        locations(&s, &res),
        vec![(String::from("Sheaf cohomology.md"), range(0, 0, 0, 1))]
    );
}

#[test]
fn creating_target_by_watched_files_clears_diagnostic() {
    let mut s = Server::start("create_watched");
    let text = "Plan: [[Spectral sequence]] and [[Galois connection]].\n";
    s.open_with("Draft.md", text);
    s.save("Draft.md");
    s.wait_diagnostics("Draft.md", "two unresolved", |d| d.len() == 2);
    // Created outside the editor; the file watcher reports it.
    s.vault
        .write("Spectral sequence.md", "# Spectral sequence\n");
    let uri = s.uri("Spectral sequence.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);
    let left = s.wait_diagnostics("Draft.md", "one left", |d| d.len() == 1);
    assert_eq!(
        left,
        vec![diag(
            range_of(text, "[[Galois connection]]"),
            // Preorder.md also links it: `[Galois connection](<Galois connection.md>)`.
            "Unresolved Reference used 2 times"
        )]
    );
    let res = s.definition("Draft.md", inside(text, "[[Spectral"));
    assert_eq!(
        locations(&s, &res),
        vec![(String::from("Spectral sequence.md"), range(0, 0, 0, 1))]
    );
}

// ---------------------------------------------------------------------------
// Interactive add / remove of a link
// ---------------------------------------------------------------------------

#[test]
fn backlinks_references_and_lens_follow_interactive_edits() {
    let mut s = Server::start("interactive_links");
    let target = s.open("Reading list.md");
    let file_lens = |s: &mut Server| {
        s.code_lens("Reading list.md")
            .into_iter()
            .find(|l| l["range"] == range(0, 0, 0, 1))
    };
    let blank = (target.lines().position(|l| l.is_empty()).unwrap()) as u32;
    assert!(
        file_lens(&mut s).is_none(),
        "Reading list has no backlinks in the fixture"
    );
    assert_eq!(s.references("Reading list.md", (blank, 0)), json!([]));

    s.open_with("Scratch.md", "See \n");
    let mut completions_seen = 0;
    let end = s.type_text(
        "Scratch.md",
        (0, 4),
        "[[Reading list]]",
        |srv, _text, cursor| {
            // The editor asks for completions after every keystroke.
            let items = srv.completion("Scratch.md", cursor);
            if !items.is_empty() {
                completions_seen += 1;
            }
        },
    );
    assert!(completions_seen > 10);
    assert_eq!(end, (0, 20));
    let text = s.text("Scratch.md");
    assert_eq!(text, "See [[Reading list]]\n");

    let link = loc("Scratch.md", range(0, 4, 0, 20));
    let res = s.references("Reading list.md", (blank, 0));
    assert_eq!(locations(&s, &res), vec![link.clone()]);
    let lens = file_lens(&mut s).expect("file lens after adding the link");
    assert_eq!(lens["command"]["title"], "1 reference to file");
    assert_eq!(
        locations(&s, &lens["command"]["arguments"][0]["locations"]),
        vec![link]
    );
    // Hover on the new link: rewrite/v2 leaves the hovered link out of the
    // backlinks, and it is the only one, so "No Backlinks" (main listed
    // "- `Scratch`: `See [[Reading list]]\n`"). The new link shows up as a
    // backlink in the file completion documentation instead (no hovered link
    // to exclude there).
    let h = s.hover("Scratch.md", (0, 8));
    let preview = format!(
        "`File Preview:`\n\n{}",
        crate::navigation::lines_from(&target, 0, 14)
    );
    let expected = format!("{preview}{BACKLINKS_SEP}No Backlinks");
    assert_eq!(h["contents"]["value"], json!(expected));
    let items = s.completion("Scratch.md", (0, 18));
    assert_eq!(
        find_item(&items, "Reading list")["documentation"]["value"],
        json!(format!(
            "{preview}{BACKLINKS_SEP}{}",
            backlink_groups(&[("Scratch", vec!["See [[Reading list]]"])])
        ))
    );

    // Delete the link again, one backspace at a time.
    let mut t = text.clone();
    while t.contains('[') || t.contains(']') || t.contains("Reading") {
        let mut chars: Vec<char> = t.chars().collect();
        chars.remove(chars.len() - 2); // the char before the final newline
        t = chars.into_iter().collect();
        s.change("Scratch.md", &t);
    }
    assert_eq!(t, "See \n");
    assert_eq!(s.references("Reading list.md", (blank, 0)), json!([]));
    assert!(file_lens(&mut s).is_none());
}

// ---------------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------------

#[test]
fn rename_heading_updates_links() {
    let mut s = Server::start("rename_heading");
    let adj = s.open("Adjoint functors.md");
    s.open("Functor.md");
    let old_refs = occurrences(&s, &["[[Adjoint functors#Examples]]"]);
    assert_eq!(old_refs.len(), 2);

    let edit = s.rename(
        "Adjoint functors.md",
        pos_of(&adj, "## Examples"),
        "Worked examples",
    );
    // The heading itself is edited last.
    let ops = edit["documentChanges"].as_array().unwrap();
    assert_eq!(
        ops.last().unwrap()["edits"],
        json!([{"range": range_of(&adj, "## Examples"), "newText": "## Worked examples"}])
    );
    let (edits, resource_ops) = edit_triples(&s, &edit);
    assert!(resource_ops.is_empty());
    let mut expected: Vec<(String, Value, String)> = old_refs
        .iter()
        .map(|(rel, r)| {
            (
                rel.clone(),
                r.clone(),
                "[[Adjoint functors#Worked examples]]".to_string(),
            )
        })
        .collect();
    expected.push((
        "Adjoint functors.md".into(),
        range_of(&adj, "## Examples"),
        "## Worked examples".into(),
    ));
    expected.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_string().cmp(&b.1.to_string())));
    assert_eq!(edits, expected);

    s.apply_edit(&edit).unwrap();
    let adj = s.text("Adjoint functors.md");
    assert!(adj.contains("\n## Worked examples\n"));
    assert!(s
        .text("Functor.md")
        .contains("see [[Adjoint functors#Worked examples]]."));

    let new_refs = occurrences(&s, &["[[Adjoint functors#Worked examples]]"]);
    assert_eq!(new_refs.len(), 2);
    assert!(occurrences(&s, &["[[Adjoint functors#Examples]]"]).is_empty());
    let res = s.references("Adjoint functors.md", pos_of(&adj, "## Worked examples"));
    assert_eq!(locations(&s, &res), new_refs);
    // No new unresolved references: every token in Functor.md is resolved
    // and its published diagnostics stay empty.
    assert!(token_types(&mut s, "Functor.md").iter().all(|t| *t == 0));
    s.wait_diagnostics("Functor.md", "no diagnostics", |d| d.is_empty());
}

#[test]
fn rename_file_applies_rename_and_updates_links() {
    let mut s = Server::start("rename_file");
    s.open("MOCs/Category theory MOC.md");
    let old_refs = link_oracle(&s, "Natural transformation");
    assert_eq!(old_refs.len(), 18);
    let nt = s.vault.read("Natural transformation.md");
    let blank = (nt.lines().position(|l| l.is_empty()).unwrap()) as u32;

    let edit = s.rename("Natural transformation.md", (blank, 0), "Natural maps");
    let (edits, ops) = edit_triples(&s, &edit);
    // RenameFile is the last operation.
    assert_eq!(
        edit["documentChanges"].as_array().unwrap().last().unwrap(),
        &ops[0]
    );
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["kind"], "rename");
    assert_eq!(ops[0]["oldUri"], json!(s.uri("Natural transformation.md")));
    assert_eq!(ops[0]["newUri"], json!(s.uri("Natural maps.md")));
    let expected: Vec<(String, Value, String)> = old_refs
        .iter()
        .map(|(rel, r)| {
            let old = text_at(&s, rel, r);
            (
                rel.clone(),
                r.clone(),
                old.replace("Natural transformation", "Natural maps"),
            )
        })
        .collect();
    assert_eq!(edits, expected);
    assert!(edits
        .iter()
        .any(|e| e.2 == "[[Natural maps|natural transformations]]"));
    assert!(edits.iter().any(|e| e.2 == "[[Natural maps#Definition]]"));

    s.apply_edit(&edit).unwrap();
    assert!(!s.vault.path("Natural transformation.md").exists());
    assert_eq!(s.vault.read("Natural maps.md"), nt);
    let new_refs = link_oracle(&s, "Natural maps");
    assert_eq!(new_refs.len(), old_refs.len());
    assert!(link_oracle(&s, "Natural transformation").is_empty());
    let moc = s.text("MOCs/Category theory MOC.md");
    let res = s.references(
        "MOCs/Category theory MOC.md",
        inside(&moc, "[[Natural maps]]"),
    );
    assert_eq!(locations(&s, &res), new_refs);
    let res = s.definition(
        "MOCs/Category theory MOC.md",
        inside(&moc, "[[Natural maps]]"),
    );
    assert_eq!(
        locations(&s, &res),
        vec![(String::from("Natural maps.md"), range(0, 0, 0, 1))]
    );
    assert!(token_types(&mut s, "MOCs/Category theory MOC.md")
        .iter()
        .all(|t| *t == 0));
}

#[test]
fn rename_body_tag() {
    let mut s = Server::start("rename_tag");
    let d = s.open("2025-01-11.md");
    let old = occurrences(&s, &["#review"]);
    assert_eq!(old.len(), 100);
    let edit = s.rename("2025-01-11.md", inside(&d, "#review"), "revision");
    let (edits, ops) = edit_triples(&s, &edit);
    assert!(ops.is_empty());
    let expected: Vec<_> = old
        .iter()
        .map(|(rel, r)| (rel.clone(), r.clone(), "#revision".to_string()))
        .collect();
    assert_eq!(edits, expected);
    s.apply_edit(&edit).unwrap();
    assert!(occurrences(&s, &["#review"]).is_empty());
    let d = s.text("2025-01-11.md");
    let res = s.references("2025-01-11.md", inside(&d, "#revision"));
    assert_eq!(locations(&s, &res), occurrences(&s, &["#revision"]));
    assert_eq!(locations(&s, &res).len(), 100);
}

#[test]
fn rename_frontmatter_tag_keeps_yaml_form() {
    let mut s = Server::start("rename_fm_tag");
    let m = s.open("Monad.md");
    let old = frontmatter_tag_oracle(&s, "ct/monads");
    let edit = s.rename("Monad.md", inside(&m, "ct/monads"), "ct/kleisli");
    let (edits, _) = edit_triples(&s, &edit);
    let expected: Vec<_> = old
        .iter()
        .map(|(rel, r)| (rel.clone(), r.clone(), "ct/kleisli".to_string()))
        .collect();
    assert_eq!(edits, expected);
}

#[test]
fn rename_file_to_dotted_name() {
    let mut s = Server::start("rename_dotted");
    let r = s.vault.read("Riehl 1.3 Exercises.md");
    let blank = (r.lines().position(|l| l.is_empty()).unwrap()) as u32;
    let edit = s.rename("Riehl 1.3 Exercises.md", (blank, 0), "Riehl 2.1 Exercises");
    let (_, ops) = edit_triples(&s, &edit);
    assert_eq!(ops[0]["newUri"], json!(s.uri("Riehl 2.1 Exercises.md")));
}

#[test]
fn rename_file_markdown_link_output() {
    let mut s = Server::start("rename_mdlink");
    let iso = s.vault.read("Isomorphism.md");
    let g = s.vault.read("Groupoid.md");
    let blank = (g.lines().position(|l| l.is_empty()).unwrap()) as u32;
    let edit = s.rename("Groupoid.md", (blank, 0), "Groupoids");
    let (edits, _) = edit_triples(&s, &edit);
    let md: Vec<_> = edits.iter().filter(|e| e.0 == "Isomorphism.md").collect();
    assert_eq!(
        md,
        vec![&(
            "Isomorphism.md".to_string(),
            range_of(&iso, "[Groupoid](Groupoid)"),
            "[Groupoid](Groupoids)".to_string()
        )]
    );
}

#[test]
fn rename_heading_updates_markdown_heading_links() {
    let mut s = Server::start("rename_md_heading");
    let text = "See [the examples](<Adjoint functors#Examples>).\n";
    s.open_with("Md heading.md", text);
    let adj = s.open("Adjoint functors.md");
    let edit = s.rename(
        "Adjoint functors.md",
        pos_of(&adj, "## Examples"),
        "Worked examples",
    );
    let (edits, _) = edit_triples(&s, &edit);
    let md: Vec<_> = edits
        .into_iter()
        .filter(|e| e.0 == "Md heading.md")
        .collect();
    assert_eq!(
        md,
        vec![(
            "Md heading.md".to_string(),
            range_of(text, "[the examples](<Adjoint functors#Examples>)"),
            "[the examples](<Adjoint functors#Worked examples>)".to_string()
        )]
    );
}

#[test]
fn watched_files_rebuild_keeps_unsaved_buffers() {
    let mut s = Server::start("rebuild_unsaved");
    let text = "Unsaved note linking [[Functor]] and [[Nowhere at all]].\n";
    s.open_with("Unsaved.md", text);
    s.wait_diagnostics("Unsaved.md", "one unresolved", |d| d.len() == 1);
    // Some unrelated file appears on disk.
    s.vault.write("Unrelated.md", "# Unrelated\n");
    let uri = s.uri("Unrelated.md");
    s.watched_files_changed(vec![json!({"uri": uri, "type": 1})]);
    let res = s.definition("Unsaved.md", inside(text, "[[Functor]]"));
    assert_eq!(
        locations(&s, &res),
        vec![(String::from("Functor.md"), range(0, 0, 0, 1))]
    );
}
