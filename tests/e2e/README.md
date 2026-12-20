# End-to-end LSP tests

These tests start the real `markdown-oxide` binary, talk to it over stdio JSON-RPC
the way an editor does, and check exact results against fixture vaults that are
committed to the repo.

```bash
cargo test --test 'e2e_*'                 # e2e only (~35 s, debug build)
cargo test --test 'e2e_*' -- --ignored    # known bugs on main: all of these fail today
python3 tests/e2e/known_bugs.py           # same, as a table of cause + actual failure (what CI shows)
E2E_SERVER_BIN=/path/to/markdown-oxide cargo test --test 'e2e_*' -- --include-ignored
                                          # run the suite against another build (e.g. a fix branch)
E2E_KEEP=1 cargo test --test e2e_layouts  # keep the temp vault copies for debugging
```

Baseline: `main` at `6a331655`. Result there: **293 passed, 79 ignored** (77 unit
tests unchanged). Every ignored test fails on `main` for the reason in its
`#[ignore = "BUG: ..."]` (or `"MISSING: ..."`) string.

Every feature claim in the features inventory and every config key and value is
mapped to the tests that prove it in [`CLAIMS.md`](CLAIMS.md): 109 claims, 103
proven, 6 that are still bugs (each with an ignored test showing the
failure), none unproven. On `main` it was 99 proven and 10 bugs.

### CI

`.github/workflows/test.yml` runs the unit tests and the e2e tests; both block.
The known-bug tests stay `#[ignore]`d, so they never block. A last step,
"Known bugs (non-blocking)", runs them with `known_bugs.py`. It writes a table of
each test, its cause (the ignore reason) and its actual failure to the job
summary and adds one warning annotation per test. The step always succeeds. A
known-bug test that starts passing is listed as "now passing": remove its
`#[ignore]` so it guards the fix.

## Layout

| Path | What |
|---|---|
| `tests/e2e/harness.rs` | Client harness: spawns the server with an isolated `HOME`, copies a fixture vault to a temp dir per test, handles framing, server→client requests (`workspace/applyEdit`, `window/showDocument`, `client/registerCapability`, `workspace/semanticTokens/refresh`), and applies `WorkspaceEdit`s like an editor (text edits, create/rename/delete files, then `didChange`/`didChangeWatchedFiles`). Synchronisation uses server signals (the `Update Vault Done` log, `$/progress` end, diagnostics sequence numbers), never sleeps. |
| `tests/e2e_completion.rs` → `completion.rs`, `code_actions.rs` | Interactive completion and code actions (study vault). |
| `tests/e2e_navigation.rs` → `navigation.rs`, `editing.rs`, `commands.rs`, `config.rs` | Definition, hover, references, symbols, code lens, semantic tokens, inlay hints; editing flows; commands; every `.moxide.toml` option. |
| `tests/e2e_patterns.rs` → `patterns.rs` | One test per usage pattern reported upstream (patterns vault). |
| `tests/e2e_layouts.rs` → `layouts.rs` | Vault organisation styles (flat, nested, Zettelkasten, Obsidian daily folders). |
| `tests/e2e_proof_<area>.rs` → `proof_<area>.rs` | One proof test (or more) per feature claim, by area: `wiki` (wikilink completion), `mdlink`, `blocks`, `tagfoot` (tags, footnotes, callouts), `dailycomp` (daily-date completion), `nav` (definition, references), `hover` (hover, code lens), `edit` (code actions, diagnostics, rename), `struct` (symbols, transclusion), `dailycfg` (daily commands and every config key). See `CLAIMS.md`. |
| `tests/e2e/CLAIMS.md` | Claim → test matrix. |
| `tests/e2e/known_bugs.py` | Runs the ignored tests and reports cause + actual failure (non-blocking CI step). |
| `tests/e2e/vaults/<name>/` | Fixture vaults (generated, committed). |
| `tests/e2e/generate_*.py` | Deterministic generators (stdlib only, no randomness, no clock). Re-running gives byte-identical output; edit the generator, not the vault. |

Each test target compiles separately and each test gets its own vault copy and
server process, so tests run in parallel.

## Fixture vaults

All content is synthetic, written for these tests. No personal notes or personal
information.

| Vault | Generator | Notes | Contents |
|---|---|---|---|
| `study` | `generate_vault.py` | 208 | Category-theory study notes: 7 hand-written anchor notes (Functor, Yoneda lemma, ...) plus 93 templated topic notes, densely interlinked (wikilinks, heading and block refs, aliases, markdown links, tags, footnotes, callouts); folders `Limits/`, `Higher/`; dotted names (`Mac Lane I.7 Foundations`), non-ASCII (`Étale space`), hyphenated block id; deliberate unresolved links. 100 consecutive daily notes `2025-01-06`..`2025-04-15` with agendas, task lists and links. Extras: 5 maps of content (one with block embeds, one indexing the dailies by month), a 300-item nested reading list, a 12,005-line exercise log with links after line 10,000, and a note of fenced/tilde/list-indented/inline code containing link- and tag-like text. |
| `patterns` | `generate_patterns.py` | 52 | One note per reported usage pattern (cooking/gardening/astronomy content), each citing its issue on line 1, targets for the links, a 1x1 PNG attachment and a `Patterns MOC`. |
| `flat` | `generate_layouts.py` | 29 | Everything in the root, shortest-name links, dailies in the root, `Archive/` excluded via `excluded_folders`. |
| `nested` | `generate_layouts.py` | 20 | PARA folders, Johnny Decimal folders (`20-29 Computer Science/21 Rust/`), four `index.md` files, full-path / shortest-path / relative links, a `.hidden/` folder. |
| `zettelkasten` | `generate_layouts.py` | 25 | Timestamp-ID notes (`Zettels/202501061230.md`) with H1 titles and aliases, chains, structure notes, `link_filenames_only = true`. |
| `obsidian` | `generate_layouts.py` | 15 | `.obsidian/daily-notes.json` (`Journal`, `YYYY/MM/YYYY-MM-DD`) and `.obsidian/app.json` (new files to `Inbox`). |
| `obsidian_dots` | `generate_layouts.py` | 6 | `dailynote = "%d.%m.%Y"` in a `Daily/` folder. |
| `obsidian_many` | `generate_layouts.py` | 402 | 400 ISO-date daily notes in one `Journal/` folder. |

## How close the existing tests were to end-to-end

Before this suite the repo had 77 unit tests (vault parsing, metadata, config,
CLI date parsing, symbol tree, code-block detection) and no `tests/` directory.
None started the server or spoke LSP, so nothing covered request handling,
position conversion, the completion pipeline, `WorkspaceEdit` construction, the
interaction of edits with the index, debounced diagnostics, commands, or config
plumbing from `.moxide.toml` / `.obsidian/` into features. The unit tests are
parser-level, a layer below where most reported bugs live; most of the bugs
below are in the LSP layer and none of them were caught.

## Coverage matrix

"Unit" = existing unit tests in `src/`. Counts are e2e tests (passing + ignored)
in the first four targets; the `proof_*` targets add one or more tests per
feature claim on top (see `CLAIMS.md` for the per-claim view).

| Feature | Unit tests before | New e2e tests |
|---|---|---|
| Wikilink completion (file, heading, block, alias, unresolved, daily dates, relative names, folders, autopairs) | none | completion.rs: 9 + 7 bug; layouts: shortest name, duplicate names, folder paths, Zettelkasten alias/title, Obsidian/dotted dailies |
| Markdown-link completion | none | completion.rs: 4; config.rs: md-extension, filenames-only; layouts: nested, Zettelkasten |
| Block completion + `apply_edits` (appends `^id` to target) | none | completion.rs: 2 + 4 bug; layouts: Zettelkasten 3 |
| Tag / footnote / callout completion | none | completion.rs: 6 + 1 bug; patterns: tag after tag (#31) |
| No completion in code | code-block parsing | completion.rs: 2 + 2 bug |
| Code actions (Create File, Append Heading, daily folder, `new_file_folder_path`) | none | code_actions.rs: 6 + 3 bug; layouts: flat, nested, Obsidian, dots |
| Go to definition | none | navigation.rs: 11 (+1 bug); patterns: most of 45; layouts: all vaults |
| Hover | none | navigation.rs: 5; patterns: display text |
| References / backlinks | none | navigation.rs: 7; editing.rs (after edits); layouts: chains, excluded folders, subfolders |
| Document / workspace symbols | symbol tree | navigation.rs: 4; patterns: headings in code/frontmatter, 7 hashes, `C#` |
| Code lens | none | navigation.rs: 2; editing.rs (after edits) |
| Semantic tokens + refresh | none | navigation.rs: 2; config.rs: 2; patterns: wrapped link (#466) |
| Inlay hints (embeds) | none | navigation.rs: 1; config.rs: 3 |
| Diagnostics (unresolved, "used N times", in code, clear after creating target) | none | editing.rs: 7 (+2 bug); patterns; layouts: no false unresolved per vault |
| Rename (heading, file incl. `RenameFile`, tag) then references | none | editing.rs: 3 + 5 bug; layouts: flat, nested |
| Commands (`today`/`tomorrow`/`yesterday`/`jump`, `findReferences`, `apply_edits`, unknown) | CLI date parsing | commands.rs: 6 + 1 bug; layouts: Obsidian/dots/many |
| Config options (`.moxide.toml`, `.obsidian/*.json`, client capabilities) | config parsing | config.rs: 22 + 1 bug; layouts: Obsidian import, `excluded_folders` |
| File watching / vault rebuild | none | editing.rs, code_actions.rs (+2 bug) |
| Large files / long lists / 10k-line cap | none | navigation.rs 2, patterns 4 (1+1 bug each for the cap) |
| Lifecycle (shutdown/exit, unnamed buffers) | none | commands.rs 2 + 2 bug |

## Known bugs (27 ignored tests, all open)

`main` had 79 ignored known-bug tests. The full rewrite (`rewrite/v2`) makes 52
of them pass, so they are no longer ignored and now guard the fixes. The 27
below still fail on `main` and on `rewrite/v2`.

Status column: "open" = fails on `main` and on every campaign branch tested;
otherwise the branch whose build makes the test pass (same suite run with
`E2E_SERVER_BIN`; see "Branch check" below). A reason starting `MISSING:` is a
documented feature that is not implemented rather than a wrong result.

| Test | Bug | Status |
|---|---|---|
| `code_actions::bug_append_heading_edit_range_not_inverted` | Append Heading code action edit has an inverted range (start line len+1 > end line len) | open |
| `completion::bug_wikilink_folder_qualified_typing` | folder-qualified wikilink typing ([[Limits/Pu) returns no items; match strings are file stems (cf. #80) | open |
| `config::link_filenames_only_wikilinks` | BUG/discrepancy: link_filenames_only only affects markdown links; wikilink completion still inserts file#heading (docs do not say md-only) | open |
| `layouts::nested_relative_markdown_links_from_subfolder` | ./ and ../ markdown links are resolved against the vault root, not the linking file's folder; #46 | open |
| `layouts::obsidian_existing_daily_note_gets_relative_label` | an existing daily note under Journal/YYYY/MM/ gets no relative label; the yesterday item carries the folder format (yesterday: YYYY/MM/YYYY-MM-DD); #541 | open |
| `layouts::obsidian_today_completion_inserts_resolving_link` | relative daily completion inserts the folder format ([[YYYY/MM/YYYY-MM-DD]]), which does not resolve; #541 | open |
| `layouts::zk_block_completion_inserts_filename_only` | BUG/FR: block completion inserts the vault path (Zettels/ID#^id) instead of the file name; #421 | open |
| `proof_blocks::missing_c7_filenames_only_markdown_block_completion_without_index` | MISSING: link_filenames_only markdown block completion still appends ^id to the source note (no index-free mode); #485 | open |
| `proof_dailycfg::j2_advertised_bare_weekday_commands_execute` | initialize advertises commands `monday`..`sunday`, but executing them fails with `Unknown command: friday` (only `next/last <weekday>` are routed); no issue | open |
| `proof_dailycfg::j2_jump_in_n_days` | MISSING: jump \"in 3 days\" is a parse error (fuzzydate 0.4 grammar has `in <num> <unit>` as TODO); no issue | open |
| `proof_dailycfg::j2_next_weekday_commands_are_advertised` | `next monday`..`next sunday` execute but are missing from executeCommandProvider.commands (docs: each predefined relative name has its own workspace command); no issue | open |
| `proof_dailycfg::j2_weekday_commands_match_completion_names` | `last/next <weekday>` commands use fuzzydate ISO-week semantics and open a different note than the completion item of the same name (e.g. Sun 2026-12-20: completion `last Friday: 2026-12-18`, command opens 2026-12-11); #420 | open |
| `proof_dailycfg::j7_blank_dailynote_falls_back_to_default_format` | `dailynote = \"\"` without Obsidian config makes `today` create `<vault>.md` in the vault's PARENT directory (root.join(\"\").with_extension(\"md\")) instead of the default %Y-%m-%d note; no issue | open |
| `proof_dailycfg::j7_blank_dailynote_imports_obsidian_format` | `dailynote = \"\"` (docs: leave blank to import from Obsidian) is used literally: `today` opens/creates `Journal.md` instead of Journal/YYYY/MM/YYYY-MM-DD.md; no issue | open |
| `proof_dailycomp::e2_next_weekday_of_tomorrow_offered` | MISSING: no `next <weekday>` item for tomorrow's weekday nor `last <weekday>` for yesterday's (window is +-7 days); e.g. on a Sunday `[[next monday` offers nothing | open |
| `proof_edit::bug_append_heading_existing_note_with_new_file_folder` | with new_file_folder_path set, Append Heading for an existing note creates <folder>/<note>.md instead of appending to the note; no issue found | open |
| `proof_edit::bug_append_heading_range_is_not_inverted` | Append Heading code action edit has an inverted range (start line len+1 > end line len); no issue found | open |
| `proof_edit::bug_append_heading_to_note_in_subfolder` | Append Heading targets <new_file_folder>/<link>.md instead of the resolved note: [[Pullback#X]] creates root Pullback.md, Limits/Pullback.md untouched; like closed #230 | open |
| `proof_edit::bug_rename_file_keeps_block_link_caret` | file rename drops the '^' of block links: [[Cosheaf#^glue1]] becomes [[Cosheaves#glue1]] (unresolved); no issue found | open |
| `proof_edit::bug_unresolved_count_spans_link_syntaxes` | 'Unresolved Reference used N times' counts only links of the same syntax (wiki vs markdown) to the missing note; no issue found | open |
| `proof_hover::proof_hover_on_block_id_previews_block_with_backlinks` | hover on a block line (on its ^id) returns null (referenceable hover disabled in bdd03882) though docs say referenceables can be hovered; no issue | open |
| `proof_hover::proof_hover_on_file_body_previews_file_with_backlinks` | hover on a file's body text returns null (referenceable hover disabled in bdd03882) though docs say files can be hovered; no issue | open |
| `proof_hover::proof_hover_on_heading_line_previews_heading_with_backlinks` | hover on a heading line returns null (referenceable hover disabled in bdd03882) though Features Index docs say headings/files can be hovered; no issue | open |
| `proof_nav::did_close_discards_unsaved_buffer_content` | didClose leaves unsaved buffer content in the vault instead of falling back to the file on disk; no issue found | open |
| `proof_struct::bug_partial_counts_chars_not_bytes` | partial = N slices bytes, not chars (preview.get(0..=x)); a cut inside a multi-byte char returns None and the block is shown untruncated; no issue found | open |
| `proof_struct::bug_partial_truncates_to_exactly_n_chars` | partial = N keeps N+1 characters (preview.get(0..=x) in src/main.rs inlay_hint): 'Alpha beta ...' instead of 'Alpha beta...'; no issue found | open |
| `proof_tagfoot::bug_tags_in_codeblocks_true_counts_no_uses` | tags_in_codeblocks=true indexes code-block tags but not their uses (0 references, No Backlinks, references []) unless references_in_codeblocks=true too | open |

### Branch check

Every campaign branch was built at its current tip and the whole suite
(regular and ignored) run against it with `E2E_SERVER_BIN`, 2026-12-20. All 16
runs (`main` + 15 branches) completed: every test target reported a result, with
no timeouts or build errors.

- Bug-fix branches (`fix/completion-sort-text`, `perf/large-file-indexing`,
  `fix/untitled-buffer-panic-536`, `fix/dotted-note-names-540`,
  `fix/list-item-code-fences-471`, `fix/issue-487`, `fix/wrapped-link-refs-535`)
  pass every regular test, and turn the ignored tests marked "fixed on" above
  green. When one merges, remove the `#[ignore]` from its tests (CI lists them).
- Feature branches that change behaviour on purpose will need test updates when
  they merge:
  - `backlink-hover-grouping` and `feat/backlinks-oldest-first` change the
    backlink format and order in hover and in completion previews. 17 tests
    assert that text: 4 hover tests in `navigation.rs`,
    `obsidian_display_text_links`,
    `backlinks_references_and_lens_follow_interactive_edits`, 3 in
    `proof_hover`, 2 in `proof_blocks`, 4 in `proof_tagfoot`, 1 in `proof_mdlink`
    and 1 in `proof_wiki`.
  - `feat/same-file-heading-completion-489`:
    `same_file_heading_completion_includes_file_name` checks the old behaviour.
  - `fix/open-created-note-491`: Create File and Append Heading actions now carry
    a `moxide.openNote` command ("Open created note"). 3 `code_actions` tests
    and 5 `proof_edit` tests compare the whole action exactly and do not
    expect it.
- `rewrite/v2` (full rewrite) changes two behaviours on purpose (REWRITE.md
  "Behaviour differences"); the tests asserting them were updated:
  - Backlinks in hover and completion previews are grouped by note
    (`### note` + `- line` items), notes oldest first, lines in file order,
    and hover leaves out the hovered link. The 17 tests listed above now
    assert that format (shared helpers in `harness.rs`);
    `proof_hover_backlinks_ordered_by_mtime_newest_first` became
    `..._oldest_first`.
  - Callout completion offers all 27 types (main cut the list at 20):
    `callout_completion`, `callout_completion_nested`,
    `callout_completions_false`, `cfg_callout_completions` and
    `callout_completions_config_both_values` assert 27.
- `feat/lsp-formatting`, `feat/toc-code-action`, `feat/call-hierarchy-472` and
  `feat/vscode-nested-vault-root-474` change nothing the suite checks. (The
  link-fixing code-action tests ignore unrelated actions such as a table of
  contents.)

## Reported usage patterns

See `patterns.rs` (each test names its issue) and `layouts.rs`. Covered issues:
#30 #31 #41 #46 #60 #80 #145 #153 #154 #160 #161 #163 #164 #167 #169 #187 #193
#194 #203 #211 #213 #225 #251 #257 #260 #261 #267 #269 #270 #274 #278 #292 #293
#323 #330 #344 #347 #412 #413 #418 #421 #426 #466 #471 #480 #485 #487 #489 #490
#535 #540 #541 #610. Feature requests (#187, #408, #421, #489, #169) are tested as
current behaviour, with a comment.

## Is LSP-level testing sufficient?

It covers what the server is responsible for: every request/notification, the
exact edits and positions it returns, how the index reacts to edits and file
events, and config plumbing. It is also where almost all of the bugs above live.

What it cannot catch:

- **Client rendering and UX**: how hover markdown, completion `labelDetails`,
  snippets (`${1:...}`), semantic token colours or code-lens titles look.
- **Editor quirks**: Neovim/Zed/VS Code differ in how they sort and filter
  completions (`sortText`, `filterText`, `isIncomplete` re-query), handle
  auto-pairs, clamp ranges, apply `documentChanges` and whether they send
  `didChangeWatchedFiles` at all. The harness implements one reasonable client;
  it checks the exact edits so that editor-specific behaviour can be reasoned
  about, but it is not any of those editors.
- **Timing**: the harness waits for the server's own completion signals, so it
  never races. Real editors send completion requests immediately after
  `didChange`, and tower-lsp runs handlers concurrently, so stale-index
  completions and the 300 ms diagnostics debounce are not tested (deliberately:
  such tests would be flaky).
- **The VS Code extension** (`vscode-extension/`), packaging and CLI.

**Headless Neovim smoke test**: worth adding as one thin job, not a second suite.
A single `nvim --headless` script that opens the study vault with
`vim.lsp.start`, completes `[[Fun`, follows a link and checks diagnostics would
catch client-integration breakage (capability negotiation, `documentChanges`,
the codelens API change in #469) that this suite cannot. Everything feature-level
should stay here, where it is fast and deterministic.

## Writing tests

Use `Server::start(name)` (study) or `Server::start_fixture("<vault>", name)` /
`Server::start_with(name, Options { config: Some("<toml>"), .. })`. Derive
positions from fixture text (`pos_of`, `range_of`); positions are Unicode scalar
counts, as the server uses. Reference order depends on file mtimes and fuzzy
score ties on hash order: compare such lists as sorted sets. A real bug on main
gets a test with `#[ignore = "BUG: <one line>; #<issue>"]`, not a fix.
