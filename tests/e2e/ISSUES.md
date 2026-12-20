# Issue and PR inventory → e2e repro tests

Every issue and pull request in Feel-ix-343/markdown-oxide (open and closed, #1–#614,
fetched 2026-12-20) is classified below. A **problem** is a bug report, wrong
behaviour, crash or spec violation, including a PR whose description fixes one; **not**
rows (feature requests, docs, CI, refactors, questions, releases, dependency bumps)
are skipped, each with the reason.

For every problem that can be tested at the LSP or CLI level there is an e2e test
reproducing the reported scenario with the correct expected behaviour:

- new tests are in `tests/e2e/issues_<k>.rs` (targets `tests/e2e_issues_<k>.rs`),
  named `issue_<N>_<what_should_happen>`; a test that fails on `main` is
  `#[ignore = "BUG: ...; #N"]` like the rest of the suite;
- `existing: module::test` means a test from #613 already reproduces the exact report;
- `see #M` means the row is the PR/issue counterpart (or duplicate) of #M and shares its test;
- `no: <reason>` rows are problems that cannot be tested at the LSP/CLI level
  (editor or extension UI, packaging, Windows-only paths on Linux CI, no reproducible input).

Run them: `cargo test --test 'e2e_issues_*'` (regressions) and
`cargo test --test 'e2e_issues_*' -- --ignored` (known bugs).

## Summary

| | Count |
|---|---|
| Items reviewed | 502 (237 issues, 265 PRs) |
| Problem reports | 264 |
| — with a new test here | 29 rows → 42 new tests (22 passing regression tests, 20 known bugs failing on `main`, checked in CI) |
| — already reproduced by an existing test | 114 |
| — counterpart/duplicate of another row (`see #M`) | 67 |
| — not testable at LSP/CLI level | 54 |
| Not a problem (skipped, reason given) | 238 |

## Decisions for the maintainer

- **#124, #162** (rename with the cursor on a link renames the file the cursor is in): tested as bugs, expecting the link target to be renamed. #126 calls rename-via-link a missing feature; drop `issues_2::issue_124_*`/`issue_162_*` if renaming from a link is not meant to work.
- **#181** (hover on body text): no test. The issue wants no file preview there; `proof_hover::proof_hover_on_file_body_previews_file_with_backlinks` expects the documented preview. Pick one.
- **#204** (`next <weekday>`): no test. The command uses the real clock and fuzzydate's next-ISO-week rule, so a repro would pass on some weekdays (Sundays, the reported case) and fail on others.
- **#418**: `[[note | Custom]]` / `[[ note ]]` are expected to resolve after trimming (Obsidian behaviour per PR #609); medium confidence that trimming is right.
- **#247**: fixing it (`$0` instead of `${2:}`) also needs `config::include_md_extension_md_link_places_extension_before_fragment` updated (it asserts `]]${2:}`).
- **#335**: `proof_dailycfg::j2_advertised_bare_weekday_commands_execute` (ignore reason "no issue") is the #335 regression from PRs #383/#384.
- **#520**: does not reproduce on `main` (`layouts::nested_diagnostics_only_hidden_target_unresolved` has the same link and passes).

## Inventory

| # | Type | Title | Classification | Testable | Test(s) |
|---|---|---|---|---|---|
| 1 | issue | Can markdown-oxide be added to the Mason registry? | not: packaging request | — | — |
| 2 | issue | Question: Feature parity with Marksman | not: question / feature request (markdown-link and reference-link support) | — | — |
| 3 | PR | docs: add installation instructions for Arch Linux | not: docs | — | — |
| 5 | issue | Add markdown-oxide to macos (homebrew) | not: packaging request | — | — |
| 6 | issue | Tag completion support | problem | yes | existing: patterns::code_comments_are_not_headings |
| 7 | issue | Parse code blocks | problem | yes | issues_1::issue_7_code_block_content_is_not_a_tag |
| 9 | issue | Add git install to readme | not: docs | — | — |
| 11 | issue | Failed to start in nvim nightly | problem | yes | issues_1::issue_11_initialize_without_root_uri_succeeds |
| 13 | issue | Make a video to preview all features | not: docs | — | — |
| 14 | issue | Support LSP Incoming and Outgoing | not: feature request (call hierarchy / backlinks) | — | — |
| 15 | issue | [feat] hover on url to show url info? | not: feature request | — | — |
| 17 | issue | Fix tag completions when tags are preceded by text | problem | yes | issues_1::issue_17_tag_completion_after_text |
| 18 | issue | Creating a new link also adds the name of the folder | problem | yes | existing: layouts::nested_completion_inserts_shortest_name |
| 19 | issue | Add config options | not: feature request | — | — |
| 24 | issue | [feat] code completion for wiki links to headline | problem | yes | existing: completion::wikilink_typing_narrows_to_heading |
| 25 | issue | Add Integration Tests | not: test infrastructure | — | — |
| 26 | issue | [Bug] Completion does not work for markdown files inside folder | problem | yes | existing: layouts::nested_completion_inserts_shortest_name |
| 29 | issue | Fix performance issues | problem | no: performance/timing, not deterministic in LSP tests | — |
| 30 | issue | Don't treat labelled URL links like Obsidian internal links | problem | yes | existing: patterns::external_urls_are_not_unresolved |
| 31 | issue | Fix tag completions when tags are preceded by another tag | problem | yes | existing: patterns::tag_completion_after_another_tag |
| 33 | PR | completion refactoring and implementation | not: refactor/feature | — | — |
| 36 | PR | Add Config + config features (dailynotes, completion configurations...) | not: feature | — | — |
| 38 | issue | Gives error in my (larger) Obsidian vault | problem | yes | see #11 |
| 39 | PR | Add gifs | not: docs | — | — |
| 41 | issue | Failed to exclude fenced code for document symbol | problem | yes | existing: patterns::code_comments_are_not_headings |
| 43 | issue | Zed cancels markdown-oxide LSP requests | problem | no: Zed client behaviour, no server-side repro | — |
| 44 | issue | Using in Helix fails without Git initialized | problem | yes | see #11 |
| 45 | issue | Broken Pipe, using in Helix | problem | no: Helix transport error, no reproducible scenario | — |
| 46 | issue | Unresolved Reference warning for relative path | problem | yes | existing: patterns::relative_links_resolve |
| 47 | issue | Permission denied trying to create files in a Google Drive folder | problem | no: file creation done by the editor (Zed/macOS permissions) | — |
| 48 | PR | Vault Refactor: better parsing, more concise querying, more practical model | not: refactor (closed unmerged) | — | — |
| 50 | issue | Tag definition | problem | yes | issues_1::issue_50_tags_follow_obsidian_tag_format |
| 52 | issue | Formatting does not accept nested Todos | not: formatting is not a markdown-oxide feature (other formatter) | — | — |
| 53 | issue | Add `cargo-binstal` support | not: packaging request | — | — |
| 54 | PR | Update README.md | not: docs | — | — |
| 55 | issue | consistent follow link via <c-]> | not: feature request | — | — |
| 56 | issue | creating files consistent with obsidian structure | not: feature request | — | — |
| 57 | issue | Some bugs / feature requests | not: feature requests / client (Telescope) behaviour | — | — |
| 58 | PR | feat: support for cargo binstall | not: packaging | — | — |
| 59 | issue | Paragraph preview for lspsaga is not supported. | not: feature request (fuller previews, v1 planned) | — | — |
| 60 | issue | The link to the heading in the current file is invalid. | problem | yes | existing: patterns::same_file_heading_links_resolve |
| 61 | issue | emacs support? | not: docs / editor setup | — | — |
| 62 | issue | Navigation of daily notes | not: feature request | — | — |
| 63 | issue | Publish to Crates.io | not: release | — | — |
| 65 | issue | Obsidian.nvim Integration | not: feature request | — | — |
| 68 | issue | Non markdown file completions (images) | not: feature request | — | — |
| 69 | PR | Update README.md | not: docs | — | — |
| 70 | issue | Template completions | not: feature request | — | — |
| 71 | issue | Transclusion Support | not: feature request | — | — |
| 72 | issue | extension or .visx not available for VSCodium | not: packaging request | — | — |
| 73 | issue | Windows 10+VSCode: couldn't create connection to server | problem | no: VS Code extension packaging on Windows | — |
| 75 | issue | Coq_nvim as the autocompletion tool | not: question (client config) | — | — |
| 76 | PR | fix typo | not: docs | — | — |
| 77 | issue | NeoVim / Mason / Windows 11: The current platform is unsupported | problem | no: Mason registry metadata (packaging) | — |
| 78 | issue | [Neovim]: lspconfig cannot access configuration for markdown_oxide | not: user config (outdated nvim-lspconfig) | — | — |
| 79 | issue | Installation using paru fails with "--locked" | problem | no: AUR PKGBUILD packaging | — |
| 80 | issue | Path completions (possibly configurable?) | not: feature request | — | — |
| 81 | issue | Gif -> mp4 for the feature previews | not: docs | — | — |
| 84 | issue | Create an organized wiki for Markdown Oxide | not: docs | — | — |
| 85 | PR | feat: add lsp workspace commands to open daily notes | not: feature | — | — |
| 88 | issue | Problems with cwd root-dir detection | problem | yes | issues_1::issue_88_no_root_uri_indexes_vault_from_cwd |
| 89 | issue | Auto-continue ordered and unordered lists | not: feature request (editor feature) | — | — |
| 95 | issue | Establish structure for a dedicated neovim plugin: neovim | not: proposal for a Neovim plugin | — | — |
| 96 | issue | Update nvim-lspconfig with daily note commands | not: lspconfig docs/integration task | — | — |
| 97 | issue | Code action to create unresolved markdown links | not: feature request (code action) | — | — |
| 98 | issue | Provide natural language date expansions | not: feature request | — | — |
| 99 | issue | Provide LSP commands to navigate daily notes | not: feature request | — | — |
| 100 | issue | Add natural language title to daily notes in workspace sy... | not: feature request | — | — |
| 101 | issue | Provide relative jump LSP commands for daily notes | not: feature request | — | — |
| 103 | issue | Add ability for auto complete links to be full path | not: feature request (path completions; dup of #80) | — | — |
| 104 | issue | Allow forced style of markdown-style links. | not: feature request | — | — |
| 105 | issue | Installing via Cargo not working | not: reporter's outdated cargo, resolved by them | — | — |
| 107 | issue | Contextual completions | not: feature request | — | — |
| 108 | PR | Add a useful option from obsidian | not: feature (read newFileFolderPath from app.json) | — | — |
| 110 | issue | Slow exit(:q) time in Neovim | not: reporter's Neovim config | — | — |
| 111 | PR | Add a useful option from Obsidian | not: feature (newFileFolderPath import; resolves #56) | — | — |
| 113 | issue | Include Extension on link insertion | not: feature request (config option) | — | — |
| 114 | PR | Implement filename extension in link completion | not: feature (md extension config options) | — | — |
| 115 | issue | Helix daily note command | not: feature request / editor setup | — | — |
| 116 | issue | Helix daily note lsp command | not: feature request / editor setup | — | — |
| 117 | issue | Improve performance when there are many open buffers with... | not: performance enhancement | — | — |
| 118 | issue | Implement our own file watcher | not: feature request (own file watcher) | — | — |
| 119 | issue | Unindented block completion completes the full file path | problem | yes | issues_2::issue_119_unindexed_block_completion_inserts_file_name_only (known bug) |
| 120 | PR | Completion rewrite | not: rewrite PR (closed) | — | — |
| 121 | issue | Add optional image previewing through image.nvim using ls... | not: feature request | — | — |
| 124 | issue | [[filename]] link renaming error | problem | yes | issues_2::issue_124_rename_on_file_link_renames_link_target (known bug) |
| 126 | issue | Rename links | not: feature request (rename via links) | — | see #124 |
| 127 | issue | link parsing problems | problem | yes | existing: patterns::fenced_code_block_links_are_not_links |
| 129 | issue | Disable hover | not: feature request (config option) | — | — |
| 132 | issue | Rely only on text editor not file-system state | problem | yes | issues_2::issue_132_unsaved_buffer_edits_resolve_links_without_saving |
| 133 | issue | Use inlay hints to preview embedded block links | not: feature request | — | — |
| 136 | PR | Update Cargo.toml with the new version number | not: version bump | — | — |
| 137 | issue | Append date to daily note upon creation | not: feature request | — | — |
| 139 | issue | How do you achieve real-time preview of markdown on nvim? | not: question | — | — |
| 141 | issue | Build failure on stable rust release channel | problem | no: build on stable toolchain (packaging), not LSP behaviour | — |
| 142 | issue | Feature: table formating | not: feature request (table formatting) | — | — |
| 143 | PR | Query caching 4x performance improvement | not: performance PR (closed) | — | — |
| 144 | issue | References are case sensitive | problem | yes | issues_2::issue_144_lowercase_wikilink_resolves_to_capitalised_file |
| 145 | issue | Recognize markdown reference link in form of link text wi... | problem | yes | existing: patterns::reference_link_with_spaces_resolves (known bug) |
| 147 | issue | Fix MDLink parsing | problem | yes | issues_2::issue_147_markdown_link_inside_parentheses_resolves |
| 148 | issue | Embedded Block transclusion creates performance issues | problem | no: no reproduction given (performance/possible deadlock) | — |
| 149 | issue | How is this better/different than obsidian? | not: question | — | — |
| 152 | issue | Neovim capabilities.workspace.didChangeWatchedFiles recom... | not: docs | — | — |
| 153 | issue | Block Index and Heading with same content do not link pro... | problem | yes | issues_2::issue_153_block_link_goes_to_block_not_same_named_heading (known bug) |
| 154 | issue | LSP does not attach when workspace contains too many files | problem | yes | existing: layouts::many_daily_notes_initialize_and_resolve |
| 155 | issue | cargo install no longer working | problem | no: install/packaging (git submodule in cargo install) | — |
| 156 | issue | LSP[markdown_oxide]: Error INVALID_SERVER_MESSAGE: -32700... | problem | yes | issues_2::issue_156_invalid_utf8_did_change_does_not_stop_server (known bug) |
| 157 | issue | Periodic Notes feature | not: feature request (periodic notes) | — | — |
| 158 | PR | v1 Parsing + Model | not: v1 rewrite PR (closed) | — | — |
| 159 | issue | Allow different and multiple markdown filetypes | not: feature request | — | — |
| 160 | issue | Ambiguous link to doc error using a Johnny Decimal folder... | not: error came from marksman | — | — |
| 161 | issue | Support tags defined on frontmatter | not: feature request (frontmatter tags, v1) | — | existing: patterns::frontmatter_tags_are_references |
| 162 | issue | lsp rename of heading changes file name instead | problem | yes | issues_2::issue_162_rename_on_heading_link_renames_heading (known bug) |
| 163 | issue | Rename command adds "new_file_folder_path" to links | problem | yes | issues_2::issue_163_rename_does_not_add_new_file_folder_path_to_links |
| 164 | issue | Allow diacritics in tags | problem | yes | existing: patterns::unicode_tags_keep_their_diacritics |
| 165 | issue | List autocomplete | not: feature request (editor feature) | — | — |
| 166 | PR | v1 MVP | not: v1 rewrite PR (closed) | — | — |
| 167 | issue | [Windows] Unresolved reference on links to files that are... | problem | no: Windows path separators; Linux CI | — |
| 168 | issue | extension added at the end of references and headers inst... | problem | yes | existing: config::include_md_extension_md_link_places_extension_before_fragment |
| 169 | issue | feature request: autocomplete links by title | not: feature request (complete by title) | — | — |
| 171 | issue | Editing links and titles automatically in Zed | not: Zed client limitation / feature request | — | — |
| 173 | issue | Broken Pipe - Cargo Install on Alpine Linux with Helix | problem | no: Helix on Alpine broken pipe, no reproduction | — |
| 175 | PR | OxideMD v1 | not: v1 rewrite PR (closed) | — | — |
| 176 | issue | Rename doesn't work | problem | yes | see #124; see #162; existing: editing::rename_file_applies_rename_and_updates_links (file renamed on disk) |
| 177 | issue | `--version` CLI flag | not: feature request (CLI flag) | — | — |
| 179 | PR | Daily files config | problem | yes | issues_2::issue_179_daily_notes_json_with_non_string_values_is_imported |
| 181 | issue | Wacky hover for files | problem | no: correct behaviour unclear; the issue wants no file preview on hover, docs say files can be hovered (proof_hover ignored tests expect the preview) | — |
| 182 | PR | Fix rename adding path in the renamed version | problem | yes | existing: layouts::nested_rename_with_new_file_folder_path (#163) |
| 183 | issue | cargo install issues | problem | no: install/packaging (git submodule URL) | — |
| 184 | issue | Lists do not fold as expected. | not: editor (Neovim tree-sitter) folding; server provides no folding ranges | — | — |
| 185 | issue | [Feature Request] Unlinked References Support | not: feature request | — | — |
| 186 | issue | Switch to inlay hints for reference counts | not: feature request | — | — |
| 187 | issue | Add dendron type syntax support for tags | not: feature request (declined) | — | — |
| 188 | issue | Add bibtex support | not: feature request | — | — |
| 189 | issue | GPL-3.0 is a deprecated SPDX license | not: licensing | — | — |
| 190 | issue | Bug: regular links parsed as wiki linked | problem | no: the failing links exist only in screenshots; the input can't be rebuilt | — |
| 191 | issue | Unfilled copyright tag in license | not: licensing | — | — |
| 192 | issue | Add VSCode Extension to Open VSX | not: distribution request | — | — |
| 193 | issue | Linking to section headers in the same document | not: feature request (implemented; covered by patterns #60/#193 test) | — | — |
| 194 | issue | References fail in hidden directories | problem | yes | issues_3::issue_194_links_resolve_when_vault_root_is_hidden_dir |
| 196 | issue | Feature request: Notebook support | not: feature request | — | — |
| 197 | issue | Support UI count for link references? | not: feature request | — | — |
| 199 | issue | Add blink-cmp support | not: client config docs | — | — |
| 200 | issue | Is something like multiline bullet completion supported? | not: question; multi-line list-item blocks unsupported by design (regex parser) | — | — |
| 202 | issue | feature request: dynamic note location selection via code actions | not: feature request | — | — |
| 203 | issue | Unresolved References Issue with Subdirectories in VSCode Plugin | problem | no: Windows-only path handling (the Linux equivalent is covered by layouts::nested_shortest_path_links_resolve_into_subfolders) | — |
| 204 | issue | bug: next Monday shall be next week | problem | no: depends on the real weekday (no clock injection). fuzzydate 0.4 `next W` = W in the next ISO week: correct on Sundays (the reported case), wrong Mon-Sat for weekdays later in the current week | — |
| 205 | issue | bug: neovim 11 - markdown oxide stop working | not: user setup (parsers uninstalled) | — | — |
| 206 | issue | New, Add daily links and tags in Helix Editor | not: question; Helix lacks semantic highlighting | — | — |
| 208 | issue | Bug: LSP stops to work frequently | problem | no: no reproduction steps (only lock-contention log lines) | — |
| 209 | issue | (Helix) Title Heading Completion not working | not: Helix client bug, fixed by Helix update | — | — |
| 210 | issue | (Helix) No code actions availiable | not: Create File for markdown links not implemented (wikilinks only, per maintainer); Helix lacks dynamic watcher registration | — | — |
| 211 | issue | Reference style links break when using multiple links in the same spot | problem | yes | existing: patterns::adjacent_footnotes_resolve |
| 212 | PR | fixed multiple footnote link bug | problem | yes | see #211 |
| 213 | issue | Link to section breaks when section contains a `.` symbol | problem | yes | existing: patterns::headings_with_dots_resolve |
| 214 | PR | fix heading `.` symbol detection | problem | yes | see #213 |
| 215 | issue | Markdown Oxide extension not shown | problem | no: VS Code marketplace / Open VSX listing | — |
| 216 | issue | More Info | not: docs | — | — |
| 217 | issue | [BUG] Unresolved Reference - Neovim | not: user config (file watcher not set up) | — | — |
| 219 | issue | Link Formats | not: feature request (absolute-path completions) | — | — |
| 220 | issue | Freezes for a minute on startup when workspace is home dir | not: client-side (Neovim file watcher) | — | — |
| 221 | issue | Auto changing LSP root directory | not: feature request | — | — |
| 223 | issue | [Bug] include_md_extension_md_link breaks markdown block links | problem | yes | existing: config::include_md_extension_md_link_places_extension_before_fragment |
| 224 | issue | Zed Extension still on version 0.0.4 | not: question | — | — |
| 225 | issue | [Bug] Can't resolve Markdown encoded links | problem | yes | existing: patterns::percent_encoded_and_angle_bracket_links_resolve |
| 226 | issue | Selectively disable callout completion (NVIM) | not: feature/config question | — | — |
| 227 | PR | chore(ci): sync Cargo version with release | problem | no: release process | see #229 |
| 228 | issue | Allow configuration of the LSP client without a config file | not: feature request | — | — |
| 229 | issue | I get allways version 0.24.0 | problem | no: release process (Cargo.toml version not bumped), not server code | — |
| 230 | issue | Missing #target in link is created in a new file instead of current | problem | yes | issues_3::issue_230_append_heading_targets_existing_note_in_subfolder (known bug) |
| 231 | issue | [Bug] Crash as soon as I try to autocomplete wikilinks | problem | yes | issues_3::issue_231_wikilink_completion_with_timestamp_dailynote_does_not_crash |
| 232 | PR | fix: bump fuzzydate version | problem | no: see #204 | see #204 |
| 233 | PR | Add fuzzy filtering to global symbol search | problem | yes | see #281 (issues_4::issue_281_workspace_symbols_are_filtered_by_query) |
| 234 | PR | bump libc crate | not: dependency bump (loongarch build) | — | — |
| 235 | issue | Cargo.lock is not up to date | problem | no: packaging (lockfile) | — |
| 236 | PR | Oxide.md MCP Server | not: feature | — | — |
| 237 | PR | Correctly handle include_md_extension_md_link | problem | yes | see #223 |
| 238 | issue | Documentation needs a little love | not: docs | — | — |
| 239 | PR | Improve documentation clarity and accuracy | not: docs | — | — |
| 240 | issue | Linking to Daily Notes - Reminders | not: question (working as designed) | — | — |
| 241 | PR | Feat(vscode): Semantic Date Jump with QuickPick | not: feature (extension) | — | — |
| 242 | issue | Paste Image from clipboard possible? | not: feature request | — | — |
| 243 | issue | Link not resolving correctly on windows | problem | no: Windows-only | — |
| 244 | issue | [Feature Request] Supporting ordinal suffix in day in month | not: feature request | — | — |
| 245 | issue | [Feature] Wikilink completion without initial [[ | not: feature request | — | — |
| 247 | issue | [Bug] Wikilink completion leads to trailing snippet expansion block | problem | yes | issues_3::issue_247_wikilink_completion_leaves_no_trailing_placeholder (known bug) |
| 249 | issue | [DOCS] oxide.md main docs site suggestions | not: docs | — | — |
| 250 | PR | [DOCS] Reorganize documentation structure | not: docs | — | — |
| 251 | issue | Code snippets should be ignored | problem | yes | existing: patterns::fenced_code_block_links_are_not_links, patterns::inline_code_links_are_not_links |
| 252 | issue | Suggestion: switch to upstream community tower-lsp | not: dependency suggestion | — | — |
| 253 | issue | Unwanted files in the markdown docs | not: repo hygiene | — | — |
| 254 | issue | [DOCS] Every feature with a gif should be also explained via text | not: docs | — | — |
| 255 | PR | config: set {tags,references}_in_codeblocks to false by default | problem | yes | see #251 |
| 256 | PR | Misc cleanups | not: refactor | — | — |
| 257 | issue | Using TOML for page metadata breaks go to definition | problem | yes | existing: patterns::toml_frontmatter_does_not_break_links |
| 258 | issue | Add Homebrew installation option to README | not: docs | — | — |
| 259 | issue | Micro text editor functionality | not: client support question | — | — |
| 260 | issue | [Bug] Parentheses in different lines parsed as same line | problem | yes | existing: patterns::parenthesis_on_line_after_link |
| 261 | issue | [Bug] Comments In YAML Frontmatter Show Up As Headings | problem | yes | existing: patterns::yaml_frontmatter_comments_are_not_headings |
| 262 | issue | vim.lsp.get_active_clients() is deprecated | not: docs (Neovim config snippet) | — | — |
| 263 | issue | [Feature request] Add aliases to workspace symbols | not: feature request | — | — |
| 264 | PR | fix: correctly parse markdown links without trailing parentheses | problem | yes | see #260 |
| 266 | PR | Update lockfile and add CI check | problem | no: packaging/CI | see #235 |
| 267 | issue | Unresolved reference when the header has an icon | problem | yes | existing: patterns::emoji_heading_links_resolve |
| 268 | PR | Feat: support CJK unicodes as tag content | not: feature | — | — |
| 269 | issue | Unresolved reference when using `[[` and `]]` | problem | yes | existing: patterns::inline_code_brackets_are_not_a_link (known bug); guard: issues_3::issue_269_link_right_after_inline_code_resolves |
| 270 | issue | [Bug] Wikilink completion adds extra pair of closing square brackets | problem | yes | existing: completion::wikilink_autopaired_brackets_not_duplicated |
| 271 | issue | what is markdown-oxide? | not: question | — | — |
| 272 | PR | feat (completion): add ability to link filename only | not: feature | — | — |
| 273 | issue | oxide.md is down | not: website hosting (domain) | — | — |
| 274 | issue | "Unresolved Reference" on .md files in subfolders | problem | yes (Windows separator variants: no, Windows-only) | existing: layouts::nested_shortest_path_links_resolve_into_subfolders; existing: layouts::nested_relative_markdown_links_from_subfolder (known bug); issues_4::issue_274_dot_slash_wikilink_resolves_relative_to_note_folder (known bug) |
| 275 | PR | Fix wiki link completions with heading + file extension | problem | yes | existing: config::include_md_extension_wikilink |
| 276 | PR | Correct links to website | not: docs | — | — |
| 278 | issue | Link completion duplicates closing brackets | problem | yes | existing: completion::wikilink_autopaired_brackets_not_duplicated |
| 279 | PR | Only extend the completion range by 2 if closing brackets present | problem | yes | see #278; existing: completion::bug_wikilink_completion_swallows_following_text (known bug) |
| 280 | PR | update flake to use rust `oxalica` overlay | not: build/nix | — | — |
| 281 | issue | Workspace symbols gives wrong results | problem | yes | issues_4::issue_281_workspace_symbols_are_filtered_by_query |
| 282 | issue | Enable LTO and codegen-units = 1 | not: build profile | — | — |
| 283 | PR | Url-decode links (fixes #225) | problem | yes | existing: patterns::percent_encoded_and_angle_bracket_links_resolve |
| 284 | PR | Update VS Code Extension project for local testing | not: extension dev setup | — | — |
| 285 | PR | Fix overlap of wiki-links and codeblocks (fixes #269) | problem | yes | existing: patterns::inline_code_brackets_are_not_a_link (known bug) |
| 286 | PR | Replace deprecated get_active_clients() | not: docs (Neovim snippet) | — | — |
| 288 | issue | Feature request: use workspace/didRenameFiles | not: feature request | — | — |
| 289 | PR | fix: md link should not contain parentheses | problem | yes | issues_4::issue_289_empty_markdown_link_does_not_swallow_following_paren (known bug) |
| 290 | PR | Metadata with comments (closes #261) | problem | yes | existing: patterns::yaml_frontmatter_comments_are_not_headings |
| 291 | PR | Update vim.lsp.get_active_clients() -> get_clients() | not: docs | — | — |
| 292 | issue | Wikilinks to files containing dots not recognized | problem | yes | existing: patterns::dotted_file_names_resolve; existing: issues_5::issue_292_dotted_note_named_like_code_extension_resolves (known bug) |
| 293 | issue | Links with periods in the description are not recognized | problem | yes | existing: patterns::display_text_with_dots_resolves |
| 294 | issue | Get back to zero warnings | not: compiler warnings / refactor | — | — |
| 295 | PR | Fixes #294 - get to zero warnings | not: refactor | — | — |
| 296 | issue | feature request: daily notes sequential navigation | not: feature request | — | — |
| 297 | issue | Insane CPU spikes | problem | no: unquantified CPU load in the reporter's Neovim setup; not deterministic | — |
| 298 | PR | #263 Add aliases to workspace symbols | not: feature | — | — |
| 299 | issue | Using vim.lsp.config / enable in neovim >= 0.11 | problem | yes (probable cause) | see #328 (issues_4::issue_328_workspace_folders_without_root_uri) |
| 300 | PR | Update Arch Linux instructions | not: docs | — | — |
| 301 | PR | feat (commands): add "create unique note" command | not: feature | — | — |
| 302 | issue | version is wrong in 0.25.8 release file | problem | no: release tagging/packaging | — |
| 303 | PR | Add support for lsp moving files; fix rename | problem | yes (willRenameFiles part is a feature) | issues_4::issue_303_rename_into_subfolder_keeps_path_links_resolving (known bug) |
| 304 | issue | Does not find any `[[file]]` in path | problem | no: Windows-only (path separator, fixed by #318) | — |
| 305 | PR | Migrate documentation to Mintlify format | not: docs | — | — |
| 306 | PR | fix: add required 'theme' field to docs.json | not: docs | — | — |
| 307 | PR | Fix Mintlify site: broken links, blue theme, homepage | not: docs | — | — |
| 308 | PR | Fix Mintlify docs: HTML details to Accordion | not: docs | — | — |
| 309 | PR | Remove standalone documentation articles | not: docs | — | — |
| 310 | PR | Delete What Is Markdown-Oxide.md and update navigation | not: docs | — | — |
| 311 | PR | Simplify docs site to two pages | not: docs | — | — |
| 312 | PR | Deslopify index page | not: docs | — | — |
| 313 | PR | Add Zed extension marketplace link | not: docs | — | — |
| 314 | PR | Fix Mintlify branding | not: docs | — | — |
| 315 | PR | Add relative directive support to Daily notes command | not: feature | — | — |
| 316 | PR | Fix: Support dots in wikilink filenames (issue #292) | problem | yes | see #292 |
| 317 | issue | Simple CLI for e.g. opening daily notes | not: feature request | — | — |
| 318 | PR | fix(vault): use MAIN_SEPARATOR for path splitting | problem | no: Windows path separators, cannot run on Linux CI | — |
| 319 | issue | Collapse sections [feature request] | not: feature request | — | — |
| 320 | PR | Add CLI for opening daily notes and config files | not: feature | — | — |
| 321 | PR | Add callout_completions setting | not: feature (setting) | — | — |
| 322 | PR | Add comprehensive tests for codeblock/wikilink overlap fix | problem | yes | see #285 |
| 323 | issue | Bug: invalid handling of heading links | problem | yes | existing: patterns::multi_word_heading_links_with_spaces_or_dashes |
| 324 | issue | Outdated source name in diagnostics | problem | yes | existing: layouts::flat_link_into_excluded_folder_is_unresolved (diags helper asserts source "markdown-oxide") |
| 325 | issue | md link heading completion fails when file name includes .md | problem | yes | existing: issues_5::issue_325_md_link_heading_completion_with_md_extension |
| 326 | PR | Fix outdated source name in diagnostics | problem | yes | see #324 |
| 327 | issue | Go to definition not working | problem | no: client keymap/config (resolved by the #304 `gf` workaround) | — |
| 328 | PR | Fix vault indexing for hidden root directories; workspace_folders | problem | yes | issues_3::issue_194_links_resolve_when_vault_root_is_hidden_dir (hidden root); issues_4::issue_328_workspace_folders_without_root_uri |
| 329 | issue | publish to open vsx registry | not: distribution request | — | — |
| 330 | issue | FR: excluded folders | not: feature request | — | — |
| 331 | issue | Bug: file renaming breaks URI links | problem | yes | existing: issues_5::issue_331_rename_keeps_url_encoded_markdown_link_path (known bug); existing: proof_edit::bug_rename_file_markdown_links_exact (known bug) |
| 332 | issue | Aliases in completions should use labelDetails.description | problem | yes | existing: completion::wikilink_alias |
| 333 | PR | fix: use CompletionItemLabelDetails.description for Aliases | problem | yes | see #332 |
| 334 | issue | Indent issue with numbered list & nested list | problem | no: Zed editor indentation, not the server | — |
| 335 | issue | bug: next Monday shall be next week, part 2 | problem | yes | issues_4::issue_335_next_monday_opens_the_first_monday_after_today (known bug; result not stable across runs) |
| 336 | issue | Freeze and max CPU on match select in markdown files | problem | no: Helix textobject selection; no server request identified | — |
| 337 | PR | fix log levels | problem | yes | issues_4::issue_337_typing_sends_no_warning_or_error_messages |
| 338 | PR | feat: absolute path auto-completion | not: feature | — | — |
| 339 | PR | Support completion of tags with dashes, underscores | problem | yes | issues_4::issue_339_tag_completion_after_typing_dash_or_underscore |
| 341 | issue | Doesn't seem to do anything. | problem | no: Zed extension host breaking change | — |
| 342 | PR | docs: add Kakoune setup instructions | not: docs | — | — |
| 343 | issue | execute_command catch-all routes unknown commands to daily handler | problem | yes | existing: commands::find_references_command_shows_first_location; existing: commands::unknown_command_is_invalid_params |
| 344 | issue | Doesnt follow link when special character is present | problem | yes | existing: patterns::dotted_file_names_resolve |
| 345 | PR | feat: support client-side workspace symbol filtering | problem | yes | existing: navigation::workspace_symbols_empty_query_returns_everything |
| 347 | issue | Tags in frontmatter | problem | yes | existing: patterns::frontmatter_tags_are_references; issues_4::issue_347_frontmatter_list_tags_in_tag_completion_and_symbols |
| 348 | PR | feat (commands): add "create unique note" command | not: feature | — | — |
| 349 | PR | Add separate CI workflows for test and format checks | not: CI | — | — |
| 350 | PR | Add CI workflow to sync docs to Obsidian Publish | not: CI | — | — |
| 351 | PR | feat: absolute path auto-completion (from #338) | not: feature | — | — |
| 352 | PR | Add support for lsp moving files; fix rename (from #303) | problem | yes | see #303 |
| 353 | PR | Remove rustfmt check from build CI action | not: CI | — | — |
| 354 | PR | #263 Add aliases to workspace symbols (from #298) | not: feature | — | — |
| 355 | PR | feat (commands): add "create unique note" (from #301) | not: feature | — | — |
| 356 | PR | fix: md link should not contain parentheses (from #289) | problem | yes | see #289 |
| 357 | PR | Metadata with comments (from #290) | problem | yes | see #290 |
| 358 | PR | Only extend completion range by 2 (from #279) | problem | yes | see #278 |
| 359 | PR | Fix overlap of wiki-links and codeblocks (from #285) | problem | yes | see #285 |
| 360 | PR | Simplify Obsidian Publish theme | not: docs theme | — | — |
| 361 | PR | Embed Trump Mediaeval font in publish.css | not: docs site styling | — | — |
| 362 | PR | Add Devin playbook for testing in Zed | not: agent docs | — | — |
| 363 | PR | Fix execute_command catch-all routing unknown commands to daily handler (closed) | problem | yes | existing: commands::unknown_command_is_invalid_params, commands::find_references_command_shows_first_location (#343) |
| 364 | PR | Add Neovim/Helix playbooks | not: agent docs | — | — |
| 365 | PR | Support tags in YAML frontmatter (list and string) | problem | yes | existing: patterns::frontmatter_tags_are_references (#347) |
| 366 | PR | normalize 'next <weekday>' for fuzzydate (closed) | problem | yes | existing: proof_dailycfg::j2_weekday_commands_match_completion_names, proof_dailycfg::j2_advertised_bare_weekday_commands_execute (#335) (known bug) |
| 367 | PR | Fix go-to-definition for files with dots in names | problem | yes | existing: patterns::dotted_file_names_resolve (#344) |
| 368 | PR | GitHub Actions workflow to trigger Devin from labels | not: CI | — | — |
| 369 | PR | Fix completion overflow panics, None for empty lists (closed) | problem | yes (underflow panics); #334 indent part no: Zed auto-indent, not server (PR's own testing) | existing: completion::bug_completion_at_column_zero_of_heading_line, completion::bug_completion_on_empty_last_line (known bug) |
| 370 | PR | Fix devin-on-label workflow tokens | not: CI | — | — |
| 371 | PR | feat: excluded_folders setting | not: feature (#330) | — | — |
| 372 | PR | URL-encode markdown link paths after file rename (closed) | problem | yes | see #331 → issues_5::issue_331_rename_keeps_url_encoded_markdown_link_path (known bug) |
| 373 | PR | Devin v3 API create_as_user_id | not: CI | — | — |
| 374 | PR | heading links with dashes resolve (closed) | problem | yes | existing: patterns::multi_word_heading_links_with_spaces_or_dashes (#323) |
| 375 | PR | Neovim >= 0.11 vim.lsp.config/enable compat (closed) | problem | no: Neovim client configuration (#299: `vim.lsp.config.x = {}` replaces cmd/root markers) | — |
| 376 | PR | return None for empty completion lists (indent interference) (closed) | problem | no: Zed auto-indent behaviour (#334), shown by #369 not to be caused by the server | — |
| 377 | PR | normalize heading links: spaces to dashes | problem | yes | existing: patterns::multi_word_heading_links_with_spaces_or_dashes (#323) |
| 378 | PR | Fix link completion when filename includes .md | problem | yes | see #325 → issues_5::issue_325_md_link_heading_completion_with_md_extension |
| 379 | PR | improve Neovim >= 0.11 vim.lsp.config/enable support | problem | no: Neovim client configuration (#299); docs + unwrap hardening | — |
| 380 | PR | Convert *.devin.md docs to .agents/skills | not: agent docs | — | — |
| 381 | PR | wrap package manager items in details (Obsidian Publish) | not: docs site rendering | — | — |
| 382 | PR | extract date commands list into constant (closed) | not: refactor | — | — |
| 383 | PR | use day names instead of 'next <day>' for daily commands | problem | yes | see #366 (#335) |
| 384 | PR | handle unknown commands gracefully in execute_command | problem | yes | see #363 (#343) |
| 385 | PR | reorder installation items (Obsidian Publish) | not: docs site rendering | — | — |
| 386 | PR | separate heading and indexed-block matching (closed) | not: code hygiene, no observable behaviour (block ids are `\w+`, per the PR) | — | — |
| 387 | PR | feat: server-side moxide.findReferences | not: feature | — | — |
| 388 | PR | remove stray dash bullets (Obsidian Publish) | not: docs site rendering | — | — |
| 389 | PR | docs: heading_slug config option | not: docs | — | — |
| 390 | PR | skip YAML frontmatter comments when parsing headings | problem | yes | existing: patterns::yaml_frontmatter_comments_are_not_headings (#261) |
| 391 | PR | docs: excluded_folders | not: docs | — | — |
| 392 | PR | docs: config reflects latest main | not: docs | — | — |
| 393 | PR | correct invalid Range in "Append heading" code action (closed) | problem | yes | existing: code_actions::bug_append_heading_edit_range_not_inverted (known bug) |
| 394 | PR | YAML frontmatter for SKILL.md | not: agent docs | — | — |
| 395 | PR | testing meta-skill | not: agent docs | — | — |
| 396 | PR | resolve references to md files in subfolders (closed) | problem | yes | see #274 (./ ../ links: existing layouts::nested_relative_markdown_links_from_subfolder (known bug)) |
| 397 | PR | docs: callout_completions setting (closed) | not: docs | — | — |
| 398 | PR | resolve references to md files in subfolders | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder (known bug)) |
| 399 | PR | feat: handle workspace/didRenameFiles | not: feature (#288) | — | — |
| 400 | PR | URL-encode md link paths and keep dirs on file rename | problem | yes | see #331 → issues_5::issue_331_rename_keeps_url_encoded_markdown_link_path (known bug) |
| 401 | PR | filter references overlapping inline code spans | problem | yes | existing: patterns::inline_code_brackets_are_not_a_link (#269) (known bug) |
| 402 | PR | feat: absolute path auto-completion | not: feature (#219) | — | — |
| 403 | PR | regression tests for links with periods in descriptions | problem | yes | existing: patterns::display_text_with_dots_resolves (#293) |
| 404 | PR | case-insensitive / cross-platform subfolder resolution | problem | partly: Windows separators no (Linux CI) | see #274 |
| 405 | PR | narrow extension blocklist, wikilinks with dots | problem | yes | issues_5::issue_292_dotted_note_named_like_code_extension_resolves (known bug) |
| 406 | PR | feat: relative path completions for ./ ../ | not: feature | — | — |
| 407 | PR | Fix wiki link completion duplicating closing brackets | problem | yes | existing: completion::bug_wikilink_autopaired_at_eof_without_newline (#278) (known bug) |
| 408 | issue | Support absolute path completion | not: feature request (#219) | — | — |
| 409 | issue | help wanted to properly set cmp for blink (sorting) | problem | yes | existing: completion::bug_sort_text_orders_best_first (known bug) |
| 410 | PR | feat: checkbox completions and toggle action | not: feature | — | — |
| 411 | PR | feat: config-gated checkbox features | not: feature | — | — |
| 412 | issue | unresolved reference when linking to header | problem | yes | issues_5::issue_412_dash_slug_link_to_multi_word_heading_resolves; issues_5::issue_412_percent_encoded_heading_links_resolve (known bug); existing: patterns::multi_word_heading_links_with_spaces_or_dashes |
| 413 | issue | Unresolved Reference for Tel Links | problem | yes | existing: patterns::tel_and_mailto_links_are_not_unresolved (known bug) |
| 414 | PR | case-insensitive heading comparison for unresolved detection | problem | yes | see #412 |
| 415 | PR | exclude URI-scheme links from unresolved diagnostics | problem | yes | see #413 |
| 416 | PR | zero-padded sequential sort_text | problem | yes | see #409 |
| 417 | PR | Add release-testing Devin skill | not: agent docs | — | — |
| 418 | issue | support obsidian like custom name syntax for wikilinks | problem | yes | existing: patterns::obsidian_display_text_links; issues_5::issue_418_wikilink_display_text_with_spaces_resolves (known bug) |
| 419 | issue | "Unresolved Reference" persists after code-action file creation | problem | yes | issues_5::issue_419_created_file_resolves_after_did_create_files (known bug); existing: code_actions::create_file_for_unresolved_link (watcher path, passes) |
| 420 | issue | Daily note next/last weekday: completions vs commands | problem | yes | existing: proof_dailycomp::e2_next_weekday_of_tomorrow_offered, proof_dailycfg::j2_weekday_commands_match_completion_names (known bug) |
| 421 | issue | avoid full-path block completion | problem | yes | existing: layouts::zk_block_completion_inserts_filename_only (known bug) |
| 425 | PR | Performance - large files | problem | no: parse-time performance (timing-dependent, not deterministic) | — |
| 426 | issue | Filenames containing spaces not supported in wikilinks | problem | yes | existing: patterns::wikilinks_to_file_names_with_spaces |
| 427 | issue | Neovim: proper way to enable codelens in 0.12? | not: question/docs | — | — |
| 429 | issue | help / ideas to remove tab marks | not: question (editor display) | — | — |
| 430 | PR | order sortText so higher fuzzy scores rank first | problem | yes | see #409 |
| 431 | PR | Fix wikilink markers inside inline code | problem | yes | see #401 (#269) |
| 432 | PR | Resolve relative links from subfolder notes | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder (known bug)) |
| 433 | PR | Update Neovim CodeLens setup docs | not: docs | — | — |
| 434 | PR | Document Neovim tab mark settings | not: docs | — | — |
| 435 | PR | regression coverage for workspace symbol aliases | not: test-only for feature #263 | — | — |
| 436 | PR | Shorten wikilink block completion paths | problem | yes | see #421 |
| 437 | PR | Fix daily note weekday completion aliases | problem | yes | see #420 |
| 438 | PR | wikilink filename-with-spaces regression test | problem | yes | see #426 |
| 439 | PR | docs: callout completion toggle (closed) | not: docs (#226) | — | — |
| 440 | PR | Fix wikilink heading action not finding files in sub-dirs | problem | yes | existing: proof_edit::bug_append_heading_to_note_in_subfolder (known bug) |
| 441 | PR | Ignore wiki-link markers inside inline code | problem | yes | see #401 (#269) |
| 442 | PR | Ignore inline-code wikilink markers (closed) | problem | yes | see #401 (#269) |
| 443 | PR | Fix Windows-style subfolder link resolution | problem | no: Windows path separators, Linux CI | see #274 |
| 444 | PR | Ignore bracket markers inside inline code | problem | yes | see #401 (#269) |
| 445 | issue | Remove slow release-profile parameters | not: build config | — | — |
| 446 | PR | workspace symbol alias regression coverage (closed) | not: test-only for feature #263 | — | — |
| 447 | PR | New setting: complete_paths_as_relative_to_vault | not: feature (#219) | — | — |
| 448 | PR | Fix wikilink parsing across inline code markers (closed) | problem | yes | see #401 (#269) |
| 449 | PR | Ignore wikilinks overlapping inline code | problem | yes | see #401 (#269) |
| 450 | PR | unresolved reference false positive for inline code brackets | problem | yes | see #401 (#269) |
| 451 | PR | Ignore wikilink markers split across inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 452 | PR | Filter wiki links overlapping inline code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 453 | PR | Fix false wikilinks from inline code markers | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 454 | PR | fix: resolve relative markdown links from source file | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 455 | PR | Ignore references overlapping inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 456 | PR | fix: ignore wiki-link markers inside inline code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 457 | PR | Ignore wikilink markers inside inline code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 458 | PR | Ignore wikilink markers overlapping inline code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 459 | PR | Resolve dot-relative Markdown links from source files | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 460 | PR | [codex] Ignore wikilinks that overlap inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 461 | PR | Ignore wikilinks that overlap inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 462 | issue | Supports HTML5 tags. | problem | no: Zed's Markdown preview rendering of HTML, not the server | — |
| 463 | PR | Add workspace symbol alias regression coverage | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 464 | PR | Don't parse wikilink references inside inline code / code blocks (#... | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 465 | PR | Resolve relative markdown links from source file | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 466 | issue | Catastrophic CPU hang (~100% CPU, indefinite) on a line-wrapped inl... | problem | yes | existing: patterns::wrapped_link_in_parentheses_semantic_tokens (known bug), patterns::wrapped_link_in_parentheses_definition (known bug) |
| 467 | PR | test: cover workspace symbol aliases | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 468 | PR | feat(269): Unresolved reference when using `[[` and `]]` | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 469 | issue | Update README to reflect NeoVim 0.12+ codelens pattern | not: README docs (Neovim 0.12 codelens) | — | — |
| 470 | PR | test: cover workspace symbol aliases | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 471 | issue | References are checked in codeblocks that are part of a list item, ... | problem | yes | existing: patterns::code_fence_in_list_item_is_not_a_link (known bug); also editing::no_diagnostic_for_link_in_list_indented_fence |
| 472 | issue | FR: LSP call hierarchy support | not: feature request (call hierarchy) | — | — |
| 473 | PR | fix: prevent LSP crash loop under sustained editing load | problem | no: runtime starvation under sustained keystroke load; timing-dependent, not deterministic | — |
| 474 | issue | Allow configuring a nested vault root in VS Code | not: feature request (nested vault root) | — | — |
| 475 | PR | fix: ignore wiki-link matches spanning inline code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 478 | PR | fix: ignore wiki-links overlapping inline code (fixes #269) | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 479 | PR | Ignore inline-code wikilink marker false positives | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 480 | PR | [codex] cap indexing to first 10k lines per file | not: performance change (introduces the 10k-line cap; its side effect is #490) | — | — |
| 481 | PR | [codex] bump version to 0.25.12 | not: release / version bump | — | — |
| 482 | issue | markdown-oxide config returns "Error: No such file or directory (os... | problem | yes | issues_6::issue_482_config_with_editor_arguments_launches_editor (known bug), issues_6::issue_482_daily_with_editor_arguments_launches_editor (known bug); control issues_6::issue_482_config_with_bare_editor_succeeds |
| 483 | issue | zed extension: should I have commands available? | not: question (Zed commands) | — | — |
| 484 | PR | fix: fix: ignore wiki-link matches spanning inline code | problem | yes | see #269 (dup of PR #475; existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 485 | issue | Block Completions without index | not: feature request (block completion without ^id) | — | — |
| 486 | PR | fix: use valid ranges for heading code actions | problem | yes | existing: code_actions::bug_append_heading_edit_range_not_inverted (known bug), proof_edit::bug_append_heading_range_is_not_inverted (known bug) |
| 487 | issue | Seven or more hashes are parsed as a heading, contradicting CommonMark | problem | yes | existing: patterns::seven_hashes_is_not_a_heading (known bug) |
| 488 | PR | fix: resolve relative links from source notes | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 489 | issue | Links to Headings in Current File | not: feature request (same-file heading links without file name) | — | — |
| 490 | issue | Make indexing cap configurable | not: feature request (configurable index cap) | — | — |
| 491 | issue | Open the created note after the "Create File" code action (window/s... | not: feature request (open note after Create File) | — | — |
| 492 | PR | fix: ignore wiki links inside inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 493 | PR | fix: resolve subfolder wiki links on Windows | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 494 | PR | fix: resolve relative references from files in subfolders | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 495 | PR | fix: resolve subfolder and relative wiki/md links | problem | yes | Windows-separator part untestable on Linux CI; see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 496 | issue | Add suggestions for mobile / phone support | not: docs (mobile suggestions) | — | — |
| 497 | PR | Fixes #269 | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 498 | PR | fix: inline-code wiki overlap (#269) and Windows subfolder ref path... | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug); its #274 part is Windows separators, untestable on Linux CI |
| 499 | PR | fix: do not parse seven-or-more hashes as ATX headings (#487) | problem | yes | see #487 |
| 500 | PR | fix: ignore wiki-links inside indented list-item code fences (#471) | problem | yes | see #471 |
| 501 | PR | fix: prevent LSP hang on wrapped parenthetical markdown links (#466) | problem | yes | see #466 |
| 502 | PR | fix: ignore wikilinks overlapping inline code (#269) | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 503 | PR | fix: normalize refname path separators (#274) | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 504 | PR | Fix false references formed by link delimiters inside code | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 505 | PR | fix: don't treat wiki-links spanning inline code spans as references | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 506 | PR | Resolve source-relative note links consistently in the vault index | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 507 | PR | Ignore wikilink delimiters inside code while preserving adjacent links | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 508 | PR | Move GitHub link to top of docs index | not: docs | — | — |
| 509 | issue | Add formatting | not: feature request (formatting) | — | — |
| 510 | PR | Fix false references spanning separate inline code blocks | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 511 | PR | Fix Windows subfolder links while preserving legacy backslashes | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 512 | PR | fix: ignore references that overlap inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 513 | PR | fix: normalize refname separators so subfolder links resolve on Win... | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 514 | PR | Workspace symbol aliases: container_name, dedupe, and coverage | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 515 | PR | fix: normalize Windows separators so subfolder .md links resolve (#... | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 516 | PR | feat: workspace symbol aliases with picker context (#263) | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 517 | PR | fix: resolve subfolder wiki links across path separators (#274) | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 519 | PR | fix: don't treat brackets split across code spans as references | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 520 | PR | Fix false unresolved-reference diagnostic for ./-prefixed links | problem | yes | existing: layouts::nested_diagnostics_only_hidden_target_unresolved (root `./sub/x.md` link gives no diagnostic on main: claim does not reproduce) |
| 521 | PR | feat: Add aliases and container name to workspace symbols (#263) | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 522 | PR | fix: follow directory symlinks when building the vault | problem | yes | issues_6::issue_522_notes_in_symlinked_directory_are_indexed (known bug) |
| 523 | PR | feat: picker context and dedupe for workspace symbol aliases (#263) | not: test coverage / picker polish for #263 workspace-symbol aliases (already emitted) | — | — |
| 524 | PR | fix: resolve relative links against the source file's directory (#274) | problem | yes | see #274 (existing: layouts::nested_relative_markdown_links_from_subfolder, known bug) |
| 528 | issue | [feature-request] Lsp action that creates table of content | not: feature request (table of contents action) | — | — |
| 529 | PR | Resolve Windows subfolder links with portable path separators | problem | no: Windows path separators; Linux CI cannot reproduce | see #274 |
| 530 | PR | Ignore wiki markers inside separate inline code spans | problem | yes | see #269 (existing: patterns::inline_code_brackets_are_not_a_link, known bug) |
| 531 | PR | fix: drop wikilink matches crossing inline code span boundaries (#269) | problem | yes | see #269 |
| 532 | PR | fix: resolve subfolder links on Windows by normalizing path separators (#274) | problem | no: Windows path separators (`sub\note` refnames), cannot occur on Linux CI | see #274 |
| 533 | PR | test: cover frontmatter aliases reaching workspace/symbol (#263) | not: tests only (#263 is a feature request) | — | — |
| 534 | PR | fix: ignore wiki-link matches that cross inline code spans | problem | yes | see #269 |
| 535 | issue | Support CommonMark line-wrapped link reference definitions | problem | yes | existing: patterns::wrapped_reference_definition_resolves (known bug) |
| 536 | issue | Panic "file should have file stem" on didOpen of a document with no file | problem | yes | existing: commands::did_open_unnamed_neovim_buffer_does_not_kill_server (known bug) |
| 537 | PR | fix(vault): filter references overlapping code blocks (closed) | problem | yes | see #269 |
| 538 | PR | Fix nested note links on Windows | problem | no: Windows path separators, cannot occur on Linux CI | see #274 |
| 539 | PR | Ignore literal wiki markers split across code spans | problem | yes | see #269 |
| 540 | issue | Create File code action and file rename truncate dotted note names | problem | yes | existing: patterns::create_file_keeps_dotted_name; existing: editing::rename_file_to_dotted_name |
| 541 | issue | Daily note completions break when the Obsidian daily format contains folders | problem | yes | existing: layouts::obsidian_existing_daily_note_gets_relative_label (known bug); existing: layouts::obsidian_today_completion_inserts_resolving_link (known bug); existing: layouts::obsidian_create_file_for_daily_link (known bug) |
| 551 | issue | Is this repository still maintained? | not: question | — | — |
| 569 | issue | VS Code extension fails to start: `command 'moxide.findReferences' already exists` | problem | no: VS Code extension client registers the command twice; server behaviour (advertising it) is correct | — |
| 577 | PR | fix(vault): drop wikilink matches crossing inline code span boundaries (#269) | problem | yes | see #269 |
| 578 | PR | fix(vault): resolve subfolder references and normalize path separators (#274) | problem | yes (relative-link part; Windows part no) | see #274 |
| 579 | PR | feat(symbols): container_name for frontmatter alias workspace symbols (#263) | not: feature (#263) | — | — |
| 580 | PR | Fix Windows-style subfolder link resolution (#274) | problem | no: Windows path separators, cannot occur on Linux CI | see #274 |
| 581 | PR | fix: ignore references partially intersecting inline code blocks (#269, #263) (closed) | problem | yes | see #269 |
| 582 | PR | fix(vault): normalize Windows subfolder path separators (#274) | problem | no: Windows path separators, cannot occur on Linux CI | see #274 |
| 583 | PR | fix(vault): resolve ./ and ../ links relative to the containing file | problem | yes | see #274 |
| 584 | PR | fix(vault): ignore `[[` and `]]` overlapping separate inline code spans (#269) | problem | yes | see #269 |
| 585 | PR | fix(vault): resolve relative `./` and `.md` links in subfolders (#274) | problem | yes | see #274 |
| 586 | PR | fix: ignore references overlapping disjoint inline code spans | problem | yes | see #269 |
| 587 | PR | fix: ignore wiki-link matches that start or end inside a code span | problem | yes | see #269 |
| 588 | PR | Fix: Unresolved reference when using `[[` and `]]` (#269) | problem | yes | see #269 |
| 589 | PR | Fix: "Unresolved Reference" on .md files in subfolders (#274) | problem | yes | see #274 |
| 590 | PR | Fix: [Feature request] Add aliases to workspace symbols (#263) | not: feature (#263) | — | — |
| 591 | PR | Fix same-file heading links containing parens | problem | yes | issues_7::issue_591_same_file_heading_link_with_parens_resolves (known bug) |
| 592 | PR | feat: relative links, GitHub anchors and clearer diagnostics (closed) | not: feature bundle (fork customizations) | — | — |
| 593 | PR | feat: resolve file links relative to the referencing file | problem | yes | see #274 |
| 596 | PR | Fix phantom wiki-link reference split across inline code spans | problem | yes | see #269 |
| 597 | PR | fix(vault): prevent parsing [[ inside backticks as wiki links | problem | yes | see #269 |
| 598 | PR | Fix phantom wikilink reference from `[[` and `]]` in separate code spans (#269) | problem | yes | see #269 |
| 599 | PR | Fix phantom reference from [[ and ]] in separate code spans (#269) | problem | yes | see #269 |
| 600 | PR | Show the note name as container for alias workspace symbols (#263) | not: feature (#263) | — | — |
| 601 | PR | Resolve links to notes in subfolders relative to the linking file (#274) | problem | yes | see #274 |
| 602 | PR | Remove the leftover Author page | not: docs cleanup | — | — |
| 603 | PR | Unpublish docs pages deleted from the repo | not: docs publishing CI | — | — |
| 604 | PR | Don't crash when a document with no file name is opened | problem | yes | see #536 |
| 605 | PR | Keep dots in note names when creating or renaming files | problem | yes | see #540 |
| 606 | PR | Support EDITOR values with arguments in the CLI | problem | yes | see #482 |
| 607 | PR | VS Code: stop registering moxide.findReferences twice | problem | no: VS Code extension client code | see #569 |
| 608 | PR | Refresh the vault on didCreateFiles, didRenameFiles and didDeleteFiles | problem | yes | see #419 |
| 609 | PR | Resolve URL-encoded heading links and escaped-pipe wikilinks | problem | yes | see #412, #418 |
| 610 | issue | BUG: Dots in `dailynote` format | problem | yes | issues_7::issue_610_cli_daily_keeps_dots_in_dailynote_format; existing: layouts::dots_jump_today; existing: layouts::dots_create_daily_file |
| 611 | PR | fix: resolve subfolder links on Windows | problem | no: Windows path separators, cannot occur on Linux CI | see #274 |
| 612 | PR | fix: keep dots in dailynote format names when building note paths | problem | yes | see #610 |
| 613 | PR | test: end-to-end LSP test suite with a proof test per feature and CI | not: test suite | — | — |
| 614 | PR | docs: use vim.lsp.codelens.enable() for Neovim 0.12+ | not: docs (#469) | — | — |
