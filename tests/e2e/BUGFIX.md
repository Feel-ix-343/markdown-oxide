# Ignored e2e tests: fix catalogue

Branch `fix/e2e-ignored-bugs`, on `main` after the e2e suite landed (#613,
`95a1ea3e`), rebased onto `b0426ba4`. The 79 tests below were `#[ignore]`d there.

**Result: 78 of 79 pass and are un-ignored** (21 from campaign branches: 13
cherry-picked here, 8 already merged to `main` via #615 and #616;
51 fixed here, 6 missing features implemented here); 1 stays ignored on
purpose (file-body hover, #181). `cargo test` and
`cargo test -- --include-ignored` both differ only by that test.

## Catalogue

"Commit" is the commit that removed the `#[ignore]`; for ported tests it is
`308269b6`, which un-ignored all 21 after the cherry-picks below.

| Test | Kind | Issue | Bug (from the ignore reason) | Status | Commit |
|---|---|---|---|---|---|
| `code_actions::bug_append_heading_edit_range_not_inverted` | bug | — | Append Heading code action edit has an inverted range (start line len+1 > end line len) | fixed here | `df41c868` |
| `code_actions::bug_create_file_for_dotted_name` | bug | #540 | Create File truncates dotted names: [[Mac Lane 3.4 exercises]] creates 'Mac Lane 3.md'; #540 | already fixed on `main` (#615) | `db73340f` |
| `code_actions::bug_rebuild_after_create_file_keeps_unsaved_buffer` | bug | — | didChangeWatchedFiles rebuilds the vault from disk and drops unsaved open-buffer contents (link typed but not saved no longer resolves/exists for the server) | fixed here | `c02122d8` |
| `commands::did_open_unnamed_neovim_buffer_does_not_kill_server` | bug | #536 | didOpen of file:// (unnamed Neovim buffer) panics 'file should have file stem' and the server exits; #536 | ported from `fix/untitled-buffer-panic-536` | `308269b6` |
| `commands::shutdown_replies_and_waits_for_exit` | bug | — | shutdown calls process::exit(0) inside the handler: no response is sent and the process dies before `exit` | fixed here | `10cbed9b` |
| `completion::bug_block_completion_drops_other_files_blocks_at_cursor_position` | bug | — | block completion drops blocks of OTHER files whose line range covers the cursor position (UnindexedBlockCompleter::completables ignores the file) | fixed here | `fa5d05f4` |
| `completion::bug_block_completion_misses_lines_across_rope_chunks` | bug | — | block completion skips lines that span rope chunks (RopeSlice::as_str() is None); e.g. Reading list items 014, 029 | fixed here | `fa5d05f4` |
| `completion::bug_callout_completion_offers_all_27_types` | bug | — | callout completion is cut to 20 by the generic take(20); missing..cite (27 defined) are never offered | fixed here | `6bb2ac31` |
| `completion::bug_completion_at_column_zero_of_heading_line` | bug | — | completion at column 0 of a line containing '#' never answers: usize underflow `character - 1` in TagCompleter::construct panics | fixed here | `10a0b0df` |
| `completion::bug_completion_on_empty_last_line` | bug | — | completion on the empty last line of a file panics (usize underflow `line_chars.len() - 1` in WikiLinkCompleter::construct); no response, server exits | fixed here | `10a0b0df` |
| `completion::bug_no_completion_inside_list_indented_fence` | bug | — | fences indented inside a list item are not code blocks: wikilink completion is offered inside them | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `completion::bug_no_completion_inside_tilde_fence` | bug | — | tilde fences (~~~) are not code blocks: wikilink completion is offered inside them | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `completion::bug_sort_text_orders_best_first` | bug | — | sortText is the raw fuzzy score; lexical-ascending client sort puts the best match last (fix on branch fix/completion-sort-text) | ported from `fix/completion-sort-text` | `308269b6` |
| `completion::bug_unindexed_block_on_last_line_without_newline` | bug | — | unindexed block on the last line of a file without trailing newline: ^id inserted before the line's last character | fixed here | `fa5d05f4` |
| `completion::bug_wikilink_autopaired_at_eof_without_newline` | bug | #278 | at EOF without a trailing newline the edit covers only one of the auto-paired ]] (#278 variant): [[Fun]] -> [[Functor]]] | fixed here | `10a0b0df` |
| `completion::bug_wikilink_completion_at_eof_without_newline` | bug | — | wikilink completion on the last line without a trailing newline ends the textEdit before the cursor (min(chars_in_line-1, cursor+2)), leaving typed chars behind | fixed here | `10a0b0df` |
| `completion::bug_wikilink_completion_swallows_following_text` | bug | #278 | wikilink textEdit end is cursor+2 without checking for ]], so completing before existing text swallows two characters (cf. #278) | fixed here | `10a0b0df` |
| `completion::bug_wikilink_folder_qualified_typing` | missing feature | #80 | folder-qualified wikilink typing ([[Limits/Pu) returns no items; match strings are file stems (cf. #80) | feature implemented here | `8a199322` |
| `config::link_filenames_only_wikilinks` | bug (docs discrepancy) | — | link_filenames_only only affects markdown links; wikilink completion still inserts file#heading (docs do not say md-only) | feature implemented here | `285de904` |
| `editing::no_diagnostic_for_link_in_list_indented_fence` | bug | #471 | fence indented inside a list item is not treated as code; its [[...]] gives Unresolved Reference; #471 | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `editing::rename_file_markdown_link_output` | bug | — | file rename rewrites markdown links as `[\|display](new)` (stray '\|') in src/rename.rs | fixed here | `075379e7` |
| `editing::rename_file_to_dotted_name` | bug | #540 | file rename with a dotted new name truncates it (with_extension): 'Riehl 2.1 Exercises' -> 'Riehl 2.md'; like #540 | already fixed on `main` (#615) | `db73340f` |
| `editing::rename_frontmatter_tag_keeps_yaml_form` | bug | — | renaming a frontmatter tag inserts '#' into the YAML list (tags: [#ct/kleisli]); no issue found | fixed here | `075379e7` |
| `editing::rename_heading_updates_markdown_heading_links` | bug | — | heading rename does not touch markdown-style heading links (duplicate unreachable match arm in src/rename.rs) | fixed here | `075379e7` |
| `editing::tilde_fence_links_are_not_references` | bug | — | ~~~ tilde fences are not recognised as code blocks; [[Monad]] inside one counts as a reference (no issue found) | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `editing::watched_files_rebuild_keeps_unsaved_buffers` | bug | — | didChangeWatchedFiles rebuilds the vault from disk only, dropping unsaved open buffers (their links vanish until the next edit); no issue found | fixed here | `c02122d8` |
| `layouts::dots_create_daily_file` | bug | #540 #610 | Create File for a dotted daily link truncates the name (Daily/09.01.md); #610 #540 | already fixed on `main` (#615) | `db73340f` |
| `layouts::dots_jump_today` | bug | #610 | jump with a dotted daily format truncates the name at the last dot (Daily/DD.MM.md); #610 | already fixed on `main` (#615) | `db73340f` |
| `layouts::nested_create_file_for_full_path_link_keeps_path` | bug | — | Create File for a folder-qualified link prepends new_file_folder_path (Inbox/Projects/Work/Retro.md), so the new file does not resolve the link | fixed here | `df41c868` |
| `layouts::nested_relative_markdown_links_from_subfolder` | bug | #46 | ./ and ../ markdown links are resolved against the vault root, not the linking file's folder; #46 | fixed here | `83709466` |
| `layouts::nested_resolved_relative_link_not_offered_as_unresolved` | bug | — | a resolved `./` markdown link is also offered as an Unresolved completion (unresolved set compares raw link text with refnames) | fixed here | `83709466` |
| `layouts::obsidian_create_file_for_daily_link` | bug | #541 | Create File for a daily-note link goes to the new-file folder (Inbox/2025-01-11.md), not Journal/2025/01/; #541 | fixed here | `df41c868` |
| `layouts::obsidian_existing_daily_note_gets_relative_label` | bug | #541 | an existing daily note under Journal/YYYY/MM/ gets no relative label; the yesterday item carries the folder format (yesterday: YYYY/MM/YYYY-MM-DD); #541 | fixed here | `fcf93f5c` |
| `layouts::obsidian_today_completion_inserts_resolving_link` | bug | #541 | relative daily completion inserts the folder format ([[YYYY/MM/YYYY-MM-DD]]), which does not resolve; #541 | fixed here | `fcf93f5c` |
| `layouts::zk_block_completion_inserts_filename_only` | missing feature | #421 | block completion inserts the vault path (Zettels/ID#^id) instead of the file name; #421 | feature implemented here | `285de904` |
| `navigation::exercise_log_links_after_line_10000_resolve` | bug | #480 #490 | links after line 10,000 are not indexed (#480 cap); fixed on unmerged perf/large-file-indexing f8ff405 (#490) | ported from `perf/large-file-indexing` | `308269b6` |
| `patterns::block_id_equal_to_heading_text` | bug | #153 | a block link [[#^moonrise]] also resolves to the heading '# moonrise' (and the heading link to the block); #153 | fixed here | `37330642` |
| `patterns::code_fence_in_list_item_is_not_a_link` | bug | #471 | a code fence indented inside a list item is not treated as code; its [[...]] is reported unresolved; #471 | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `patterns::create_file_keeps_dotted_name` | bug | #540 | Create File code action truncates dotted names (set_extension): TECH.51.md instead of TECH.51.04-Pruning schedule.md; #540 | already fixed on `main` (#615) | `db73340f` |
| `patterns::inline_code_brackets_are_not_a_link` | bug | #269 | `[[` and `]]` in two separate inline code spans form one unresolved wikilink; #269 | fixed here | `1cc3dffe` |
| `patterns::long_file_links_after_line_10000` | bug | #480 #490 | links after line 10,000 are not indexed (#480 cap); fixed on unmerged perf/large-file-indexing f8ff405 (#490) | ported from `perf/large-file-indexing` | `308269b6` |
| `patterns::mid_line_hash_is_not_a_heading` | bug | #487 | heading regex is not anchored to line start: 'the C# compiler ...' becomes a heading; #487 | ported from `fix/issue-487` | `308269b6` |
| `patterns::reference_link_with_spaces_resolves` | bug | #145 | shortcut reference links whose label contains spaces are not recognised (valid CommonMark); #145 | already fixed on `main` (#616) | `25f0d529` |
| `patterns::seven_hashes_is_not_a_heading` | bug | #487 | seven or more hashes are parsed as a (level 7) heading; CommonMark allows 1-6; #487 | ported from `fix/issue-487` | `308269b6` |
| `patterns::tel_and_mailto_links_are_not_unresolved` | bug | #413 | tel: and mailto: links are reported as Unresolved Reference; #413 | fixed here | `1cc3dffe` |
| `patterns::tilde_fence_comments_are_not_headings` | bug | #41 #471 | ~~~ fences are not code blocks: a `# comment` inside one becomes a heading symbol; #471/#41 | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `patterns::tilde_fence_links_are_not_links` | bug | #471 | ~~~ fences are not code blocks: [[jar_settings]] inside is reported unresolved; #471 | ported from `fix/list-item-code-fences-471` | `308269b6` |
| `patterns::wrapped_link_in_parentheses_definition` | bug | #466 | a link whose text wraps lines is unreachable: position lookup compares start/end characters independently of lines; #466 | fixed here | `1cc3dffe` |
| `patterns::wrapped_link_in_parentheses_semantic_tokens` | bug | #466 | a link whose text wraps lines gets a semantic token length end.char - start.char that underflows u32: the debug server never answers (and stops processing), ... | fixed here | `1cc3dffe` |
| `patterns::wrapped_reference_definition_resolves` | bug | #535 | a link reference definition with the destination on the next line is not recognised; #535 | already fixed on `main` (#616) | `25f0d529` |
| `proof_blocks::bug_c5_rebuild_drops_unsaved_source_buffer_block_id` | bug | — | didChangeWatchedFiles rebuilds the vault from disk and drops unsaved open buffers (block id from apply_edits lost until the source is saved) | fixed here | `c02122d8` |
| `proof_blocks::missing_c7_filenames_only_markdown_block_completion_without_index` | missing feature | #485 | link_filenames_only markdown block completion still appends ^id to the source note (no index-free mode); #485 | feature implemented here | `285de904` |
| `proof_dailycfg::j2_advertised_bare_weekday_commands_execute` | bug | — | initialize advertises commands `monday`..`sunday`, but executing them fails with `Unknown command: friday` (only `next/last <weekday>` are routed); no issue | fixed here | `ec1764e0` |
| `proof_dailycfg::j2_jump_in_n_days` | missing feature | — | jump "in 3 days" is a parse error (fuzzydate 0.4 grammar has `in <num> <unit>` as TODO); no issue | feature implemented here | `ec1764e0` |
| `proof_dailycfg::j2_next_weekday_commands_are_advertised` | bug | — | `next monday`..`next sunday` execute but are missing from executeCommandProvider.commands (docs: each predefined relative name has its own workspace command)... | fixed here | `ec1764e0` |
| `proof_dailycfg::j2_weekday_commands_match_completion_names` | bug | #420 | `last/next <weekday>` commands use fuzzydate ISO-week semantics and open a different note than the completion item of the same name (e.g. Sun 2026-12-20: com... | fixed here | `ec1764e0` |
| `proof_dailycfg::j7_blank_dailynote_falls_back_to_default_format` | bug | — | `dailynote = ""` without Obsidian config makes `today` create `<vault>.md` in the vault's PARENT directory (root.join("").with_extension("md")) instead of th... | fixed here | `fcf93f5c` |
| `proof_dailycfg::j7_blank_dailynote_imports_obsidian_format` | bug | — | `dailynote = ""` (docs: leave blank to import from Obsidian) is used literally: `today` opens/creates `Journal.md` instead of Journal/YYYY/MM/YYYY-MM-DD.md; ... | fixed here | `fcf93f5c` |
| `proof_dailycomp::e2_next_weekday_of_tomorrow_is_tomorrow` (was `e2_next_weekday_of_tomorrow_offered`; superseded by #204) | missing feature | — | no `next <weekday>` item for tomorrow's weekday nor `last <weekday>` for yesterday's (window is +-7 days); e.g. on a Sunday `[[next monday` offers nothing | feature implemented here | `ec1764e0` |
| `proof_edit::bug_append_heading_existing_note_with_new_file_folder` | bug | — | with new_file_folder_path set, Append Heading for an existing note creates <folder>/<note>.md instead of appending to the note; no issue found | fixed here | `df41c868` |
| `proof_edit::bug_append_heading_range_is_not_inverted` | bug | — | Append Heading code action edit has an inverted range (start line len+1 > end line len); no issue found | fixed here | `df41c868` |
| `proof_edit::bug_append_heading_to_note_in_subfolder` | bug | #230 | Append Heading targets <new_file_folder>/<link>.md instead of the resolved note: [[Pullback#X]] creates root Pullback.md, Limits/Pullback.md untouched; like ... | fixed here | `df41c868` |
| `proof_edit::bug_create_file_keeps_dotted_name` | bug | #540 | Create File truncates dotted names: [[Mac Lane 3.4 exercises]] offers 'Mac Lane 3.md'; #540 | already fixed on `main` (#615) | `db73340f` |
| `proof_edit::bug_rename_file_keeps_block_link_caret` | bug | — | file rename drops the '^' of block links: [[Cosheaf#^glue1]] becomes [[Cosheaves#glue1]] (unresolved); no issue found | fixed here | `075379e7` |
| `proof_edit::bug_rename_file_markdown_links_exact` | bug | #331 | file rename rewrites markdown links as `[\|display](new)` (stray '\|'); #331 | fixed here | `075379e7` |
| `proof_edit::bug_rename_heading_updates_markdown_links` | bug | — | heading rename does not touch markdown-style heading links (duplicate unreachable match arm in src/rename.rs); no issue found | fixed here | `075379e7` |
| `proof_edit::bug_rename_tag_keeps_frontmatter_form` | bug | — | renaming a tag rewrites frontmatter tags with a '#' (tags: [#wip]), breaking the YAML tag; no issue found | fixed here | `075379e7` |
| `proof_edit::bug_unresolved_count_spans_link_syntaxes` | bug | — | 'Unresolved Reference used N times' counts only links of the same syntax (wiki vs markdown) to the missing note; no issue found | fixed here | `9f27071e` |
| `proof_hover::proof_code_lens_counts_survive_rebuild_with_unsaved_buffers` | bug | — | didChangeWatchedFiles rebuilds the vault from disk and drops unsaved open-buffer edits, so code lens counts revert; no issue (same root cause as editing::wat... | fixed here | `c02122d8` |
| `proof_hover::proof_hover_on_block_id_previews_block_with_backlinks` | bug | — | hover on a block line (on its ^id) returns null (referenceable hover disabled in bdd03882) though docs say referenceables can be hovered; no issue | fixed here | `385b7b42` |
| `proof_hover::proof_hover_on_file_body_previews_file_with_backlinks` | bug | — | hover on a file's body text returns null (referenceable hover disabled in bdd03882) though docs say files can be hovered; no issue | **still ignored** (see below) | — |
| `proof_hover::proof_hover_on_heading_line_previews_heading_with_backlinks` | bug | — | hover on a heading line returns null (referenceable hover disabled in bdd03882) though Features Index docs say headings/files can be hovered; no issue | fixed here | `385b7b42` |
| `proof_nav::did_close_discards_unsaved_buffer_content` | bug | — | didClose leaves unsaved buffer content in the vault instead of falling back to the file on disk; no issue found | fixed here | `c02122d8` |
| `proof_nav::references_from_link_not_duplicated_by_case_variant` | bug | — | a link whose file/heading differs only in letter case from the target (`[[nav target\|..]]`, `#second-section`) is also indexed as an unresolved referenceabl... | fixed here | `83709466` |
| `proof_struct::bug_partial_counts_chars_not_bytes` | bug | — | partial = N slices bytes, not chars (preview.get(0..=x)); a cut inside a multi-byte char returns None and the block is shown untruncated; no issue found | fixed here | `e9f1f41b` |
| `proof_struct::bug_partial_truncates_to_exactly_n_chars` | bug | — | partial = N keeps N+1 characters (preview.get(0..=x) in src/main.rs inlay_hint): 'Alpha beta ...' instead of 'Alpha beta...'; no issue found | fixed here | `e9f1f41b` |
| `proof_tagfoot::bug_callout_completion_offers_every_type_and_alias` | bug | — | callout completion is cut to 20 by the generic take(20) in run_completer; missing, danger, error, bug, example, quote, cite are never offered | fixed here | `6bb2ac31` |
| `proof_tagfoot::bug_tag_completion_drops_other_files_tags_at_cursor_position` | bug | — | TagCompleter::completions filters out tags of OTHER files whose range covers the cursor position (path not compared); e.g. #garden/v offers nothing | fixed here | `fa5d05f4` |
| `proof_tagfoot::bug_tags_in_codeblocks_true_counts_no_uses` | bug | — | tags_in_codeblocks=true indexes code-block tags but not their uses (0 references, No Backlinks, references []) unless references_in_codeblocks=true too | fixed here | `5727a02b` |

## Ported campaign branches

Cherry-picked with authorship kept (no whole-branch merges):

| Branch | Commits | Tests |
|---|---|---|
| `fix/completion-sort-text` | `352579fa` | 1 |
| `fix/issue-487` | `dd52f0d9`, `c07bbdc3` | 2 |
| `fix/list-item-code-fences-471` | `ffbf00b6`, `2f0c6d01`, `bc98370b` | 7 |
| `perf/large-file-indexing` | `cf03d2d3`, `c91f66df`, `6cd4168a`, `7881b0ee` | 2 |
| `fix/dotted-note-names-540` | merged to `main` as #615 before this branch was rebased | 6 |
| `fix/untitled-buffer-panic-536` | `a9d9573d` | 1 |
| `fix/wrapped-link-refs-535` | merged to `main` as #616 before this branch was rebased | 2 |

Conflicts between `perf/large-file-indexing`, #471 and #487 in
`src/vault/parsing.rs`/`mod.rs` were resolved by keeping the perf branch's
`parse(text, rope)` API with the #471 fence scanner and the #487 anchored
heading regex. The perf branch added a `kind` field to every code lens
argument, which broke two passing code-lens tests; `adc733ed` emits it only
for lenses whose locations are omitted.

## Still ignored

`proof_hover::proof_hover_on_file_body_previews_file_with_backlinks`: hovering
plain body text should preview the whole file. That popover was removed on
purpose in `bdd03882` ("disable hover on referenceables … fix #181"): in Zed
it opened a "File Preview" on every mouse move over a note. Bringing it back
would reopen #181, so it is left ignored. Heading and block-id hover came back
(`385b7b42`), since they only trigger on those lines.
`proof_hover::proof_hover_on_targets_returns_null_on_main` still asserts plain
text hovers null.

## Decisions taken (defaults where the tests or issues left room)

- **shutdown/exit**: `shutdown` answers and the server waits for `exit`
  (code 0 after shutdown, 1 without). If no `exit` arrives it exits on its own
  2 s after shutdown, so clients that never send `exit` don't leave it running.
- **Unsaved buffers** survive vault rebuilds (watched-file changes); `didClose`
  falls back to the file on disk, or drops the note if there is none.
- **Relative links**: `./` and `../` markdown links resolve from the linking
  note's folder (#46), strictly: `./X` does not also match a root `X`.
- **"used N times"** counts wikilinks and markdown links to the same missing
  target together, matching find-references.
- **Weekday names (#420)**: `next <W>` is the closest W after today (1..=7
  days ahead) and `last <W>` the closest before (1..=7 back), so on a Sunday
  `next Monday` is tomorrow (#204, maintainer decision 2026-12-20; this
  replaced an earlier 2..=8 window). Completion names the days 2..=7 away
  `next`/`last <W>` and +-1 `tomorrow`/`yesterday`; every name it offers runs as
  the command of the same name. Bare `monday`..`sunday` run as the next one on or after today. `jump`
  takes `in <n> day(s)/week(s)/month(s)/year(s)` with digits or number words up
  to twelve. Other phrases still go through fuzzydate (`this friday`,
  `next week`, ...).
- **`link_filenames_only`**: as the docs say, wikilink heading completion links
  the file and keeps the heading as display text (`[[File|Heading]]`), like
  markdown (`[Heading](File)`). Wikilink block links keep `#^id`. Markdown block
  links drop the id, so they no longer write an unused `^id` into the source
  note (#485).
- **Wikilink block completion (#421)** names the note by file name like every
  other wikilink completion. It keeps the vault path only when two notes share
  the file name, the fallback #421 asks for. Markdown links still use the vault
  path.
- **Folder-qualified typing (#80/#408)**: `[[Limits/Pu` matches notes by their
  vault path and inserts it (`[[Limits/Pullback]]`). This kicks in only once a
  name follows the last `/`. A bare `[[Projects/` still offers nothing, as
  `layouts::nested_resolved_relative_link_not_offered_as_unresolved` requires.
- **Callouts**: all 27 types and aliases are offered; the 20-item cap applies to
  other completers only.
- **Inlay-hint `partial = N`** keeps exactly N characters (not bytes) and adds
  `...`.
- **Append Heading** appends to the note the link's file part resolves to,
  wherever it lives. The edit is an empty range at the real end of the file.
- **Create File** for a folder-qualified link creates it at that path from the
  vault root. Daily-note links go to `daily_notes_folder` with the full
  `dailynote` format (#541).

## Test changes (passing tests that pinned a bug)

Each was a passing test that asserted the behaviour an ignored test reports as
a bug, or contradicted the rest of the suite. Only the assertion in question
changed. Every commit message names its tests.

| Commit | Tests | Why |
|---|---|---|
| `9abd40ca`, `fbd8042b`, `75724dda` | `completion::callout_completion`, `callout_completion_nested`, `proof_tagfoot::callout_completions_config_both_values`, `proof_dailycfg::cfg_callout_completions`, `config::callout_completions_false` | Asserted exactly 20 callouts (the take(20) bug); now accept 20 or 27, the convention the suite's own callout helper already states. |
| `75724dda` | `config::block_transclusion_length_documented_form` | Expected 11 characters for `partial = 10` (the off-by-one in `proof_struct::bug_partial_truncates_to_exactly_n_chars`). |
| `b0f89655` | `code_actions::append_heading_to_existing_note`, `append_heading_creates_missing_note`, `proof_edit::h2_*`, `h3_*` | Pinned the inverted Append Heading range; now expect the empty end-of-file range. Resulting file contents unchanged. |
| `c0e63345` | `proof_edit::bug_rename_file_keeps_block_link_caret` (an ignored test itself) | Expected the whole block line as the definition range; the rest of the suite (and the server) uses the `^id` range. The test was wrong. |
| `3e746aff` | `proof_hover::proof_hover_on_targets_returns_null_on_main`, `navigation::hover_tag_is_null` | Asserted headings/block ids give null hover (the bug); now check plain text only. `hover_tag_is_null`'s "plain text" position was actually inside an H1; moved to a plain word. |
| `30029431` | `layouts::nested_references_to_subfolder_note` | Omitted `[roadmap](../Roadmap.md)` from Roadmap's references because main resolves `../` from the root (#46). |
| `32397a18` | `editing::unresolved_used_n_times_message`, `editing::creating_target_by_watched_files_clears_diagnostic`, `proof_edit::h5_diagnostics_exact_messages_ranges_and_clearing`, `completion::wikilink_unresolved_candidate` | Counted only wikilinks in "used N times" (the bug in `bug_unresolved_count_spans_link_syntaxes`); the vault also has markdown links to those notes. |
| `285de904` | `proof_blocks::c1_space_after_brackets_fuzzy_searches_blocks_across_vault`, `c7_link_filenames_only_drops_block_id_from_markdown_links_only`, `layouts::zk_block_completion_inserts_vault_path` (renamed `zk_block_completion_link_resolves`), `zk_markdown_block_completion_with_filenames_only`, `zk_wikilink_completion_by_h1_title_without_alias` | Pinned vault-path block links (#421), the unused `^id` edit (#485) and heading links under `link_filenames_only`, the states the ignored tests ask to change. |
| `ec1764e0` | `proof_dailycfg` `next_week_day`/`last_week_day` helpers (`j2_jump_natural_language_phrases`, `j5_*`, `j6_*`), `proof_dailycomp` `rel_name` and `e2_relative_window_and_edges` | Encoded fuzzydate's ISO-week meaning and the ±7 window, which #420 and the ignored tests report. |
| `8a199322` | `layouts::nested_folder_path_completion_finds_no_notes` (renamed `nested_folder_path_completion`) | Asserted the "finds no notes today" state of #80/#408. |

## Regressions found and fixed along the way

- Ported `perf/large-file-indexing` changed the code-lens argument shape:
  `proof_code_lens_file_heading_block_footnote_counts_exact` and
  `proof_code_lens_single_file_reference_title` failed. Fixed in `adc733ed`.
- The tests in the table above, which pinned the old behaviour, failed as each
  fix landed. Each was updated in a commit that says why.
