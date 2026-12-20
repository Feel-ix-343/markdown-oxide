# markdown-oxide v2: rewrite report (2026-12-20)

Branch `rewrite/v2` (worktree `~/src/markdown-oxide-rewrite`), from `main`. Local only: nothing
pushed, no PR. The plan and contract are in [REWRITE.md](REWRITE.md). The raw data is in
[tests/parity/RESULTS.md](tests/parity/RESULTS.md) and [bench/RESULTS.md](bench/RESULTS.md).

## Summary

- **Drop-in replacement.** Same binary name (`markdown-oxide`), CLI (`daily`, `config`), `.moxide.toml` keys and defaults, Obsidian
  settings import, and LSP capabilities (byte-identical `initialize` result).
- **Written from scratch.** About 15.4k lines of Rust. There is no Markdown crate and no rope: the CommonMark-aware scanner is our
  own. Crates used are general-purpose: tower-lsp, tokio, rayon, walkdir, regex, serde_yaml,
  nucleo-matcher, chrono, rustc-hash.
- **Tests.**
  - `cargo build --release` is clean.
  - `cargo test --lib` passes 233.
  - The vendored e2e suite (`test/e2e-lsp` @ 6f7cf561, including ignored known-bug tests) passes 208/224. Every one of the 16 failures is explained below. 22 of the ignored known-`main`-bug tests now pass.
- **Parity.** An old-vs-new LSP diff over 49,342 requests on 3 vaults leaves **0 unexplained differences**. Every
  difference is either an intended fix, a `main` bug fixed, or an ordering `main` itself left
  random.
- **Speed.** On a 10k-note vault, the first complete answer arrives in 0.23 s (`main`: 8.5 s), and completion takes 2.6 / 5.2 ms at p50 / p95 (`main`: 1.9 s / 2.6 s). Re-indexing a 100k-line note takes 74 ms (`main`: 10.4 s), and memory after indexing is 44% lower. Every target in REWRITE.md is met.

## Architecture

```
parse/   text -> ParsedDoc            one pass per file, no vault knowledge
index/   Vault                        incremental inverted indexes, parallel cold build
query/   Obsidian linking rules       resolve, backlinks, unresolved, previews
features/ one module per LSP feature  pure fns of (Ctx, params) -> LSP types
server/  tower-lsp transport          locking, background index, debounce, progress
api.rs   Workspace                    in-process facade: every feature testable without stdio
```

The layers depend in one direction only. Key design points:

- **Parser** (`parse/`, about 3.1k lines).
  - A line-based block scanner handles frontmatter, the fence state machine (```` ``` ````/`~~~`, inside lists and
    blockquotes, unclosed), ATX headings and multi-line link reference definitions.
  - An inline scanner handles wikilinks, md links, tags, footnotes, link refs, block ids and code spans.
  - A `LineIndex` is built once per file, with char columns, as on `main`.
- **Index** (`index/`, about 2.7k lines).
  - FileId slots hold each file's `Arc<ParsedDoc>`.
  - Lookups go through inverted maps:
    - files by name key and by relative path;
    - link postings by lowercased target key;
    - a tag BTreeMap for prefix and subtag queries;
    - tag definitions;
    - link-ref counts;
    - an incrementally maintained unresolved-text cache.
  - An edit changes the index in O(references in the file).
  - The cold build runs read and parse in parallel (largest files first), then merges with a bucketed parallel group-by. The result is identical to the serial path, and tests check this.
- **Query** (`query/`): every Obsidian matching rule lives here and only here:
  - path vs stem matching;
  - slug and case-insensitive heading/block matching;
  - heading links and block links kept separate;
  - tag prefix backlinks;
  - same-file footnotes and link refs;
  - unresolved targets.

  It answers by index lookups and never scans the vault.
- **Features** (`features/`, about 4.4k lines). Completion keeps a per-file candidate cache that is checked
  against doc identity on every request. Scoring runs in parallel, and an exact top-20 heap keeps the result identical to a stable full sort.
- **Server** (`server/`, about 1.5k lines).
  - `initialize` returns at once, and the vault is built in the background without holding the lock, then swapped
    in.
  - Notifications queue for the vault lock before their first await, so a request always sees
    the edits sent before it.
  - Requests wait up to 5 s for the startup index.
  - Diagnostics are debounced (300 ms) and generation-checked.

## Parity results

**Unit tests:** 233 pass. They include:
- the ported `main` tests;
- a randomized incremental-vs-rebuild index oracle;
- parallel-vs-serial build and discover equivalence tests;
- query brute-force oracles;
- a completion cache-vs-rebuild test.

**e2e suite** (vendored read-only into `tests/e2e/`, run with `--include-ignored`): **208/224**.
The 16 failures:

| tests | why it fails | status |
|---|---|---|
| `navigation::hover_{file_preview_and_backlinks,heading_exact,block_exact,footnote_exact}`, `patterns::obsidian_display_text_links`, `editing::backlinks_references_and_lens_follow_interactive_edits` | They pin `main`'s flat backlinks list. v2 groups backlinks by note, oldest first, and leaves out the hovered link. The output is byte-identical to Felix's `feat/backlinks-oldest-first` branch, and previews are byte-identical to `main`. | intentional fix |
| `completion::callout_completion`, `completion::callout_completion_nested`, `config::callout_completions_false` | They assert 20 callouts. v2 offers all 27 types (`bug_callout_completion_offers_all_27_types` now passes). | intentional fix |
| `completion::bug_wikilink_folder_qualified_typing`, `layouts::zk_block_completion_inserts_filename_only`, `code_actions::bug_append_heading_edit_range_not_inverted`, `config::link_filenames_only_wikilinks` | These are ignored known-bug tests, and each contradicts a **non-ignored** test that pins `main`'s behaviour (`nested_folder_path_completion_finds_no_notes`, `zk_block_completion_inserts_vault_path`, `append_heading_*`, the zk wikilink tests). | kept as on `main`; decision for Felix |
| `layouts::nested_relative_markdown_links_from_subfolder` (#46), `layouts::obsidian_today_completion_inserts_resolving_link`, `layouts::obsidian_existing_daily_note_gets_relative_label` (#541) | These are ignored feature requests: file-relative md paths, and relative daily-note labels in completion. | not in scope; same as `main` |

**Old-vs-new LSP diff** (`tests/parity/`). The diff sends every request type at a grid of positions plus typing
scenarios, to the `main` binary and to v2, and compares the normalized JSON. `triage.py` gives
every differing request a cause:

| vault | requests | differing (raw) | differing after normalizing hover backlinks / sortText / callouts | unexplained |
|---|---:|---:|---:|---:|
| sample (65 notes) | 11,252 | 4,288 | 2,590 | **0** |
| e2e study (208) | 34,385 | 7,482 | 3,509 | **0** |
| e2e patterns | 3,705 | 754 | 404 | **0** |

The largest causes of the remaining differences:
- md-link rename writes `[display](new)` instead of `[|display](new)`, about 2,800 requests;
- the wikilink completion edit no longer swallows the text after the cursor, 1,775;
- frontmatter tags keep their YAML form on rename, 535;
- tag completion excludes only the cursor's own tag, 314;
- `main`'s 10k-line cap, 252;
- #471 code fences, about 300;
- `main` listing the same location twice, 162.

The diff also turned up 5 v2 bugs, all fixed:
- a request sent right after a didChange read the old text;
- the order of backlinks within a file;
- `[text][label]` reference links;
- previews of wrapped link-ref definitions;
- a phantom unresolved suggestion while typing a link.

After the performance work, the diff from the pre-optimization binary to the final one is 0 differences on 58k requests.

## Behaviour differences

The full list, grouped by area, is in [REWRITE.md › Behaviour differences](REWRITE.md#behaviour-differences).
Main items:

- **Known `main` bugs fixed:**
  - #536 untitled buffers;
  - #540 dotted names;
  - #535 wrapped link-ref definitions;
  - #487 headings;
  - #471 fences;
  - #480/#490 the 10k-line cap and quadratic indexing;
  - completion `sortText` (best match first);
  - hover backlinks grouped and oldest first.
- **Also fixed:**
  - #153: heading and block links no longer match each other;
  - #466: multi-line link tokens;
  - #413: `tel:`/`mailto:` links;
  - #269: brackets in inline code;
  - wikilink completion swallowing text;
  - rename keeping `<...>` destinations and frontmatter tag form;
  - Create File for folder paths and nested daily notes;
  - the didChange race (present on `main` too);
  - `shutdown`/`exit` handling.
- **Server model:**
  - non-blocking `initialize` with an "Indexing vault" `$/progress`;
  - requests during startup wait up to 5 s for the index;
  - diagnostics start after the first index.

## Performance: `main` vs v2

Measurements are over LSP stdio (`bench/bench.py`): 3 fresh servers per cell, median, warm page cache.
The machine is a 32-vCPU Xeon 8488C. The final v2 pass ran at load ≈ 3 (quiet); the `main` baselines ran
on the same box (`bench/RESULTS.md`). The vaults are generated: 10k notes (114 MB) and 50k notes (537 MB),
each including two 100k-line notes and one 20k-line note. The e2e study vault has 208 notes.

| metric | target | 10k `main` | **10k v2** | 50k `main` | **50k v2** | study `main` | **study v2** |
|---|---|---:|---:|---:|---:|---:|---:|
| `initialize` response | < 50 ms | 6,225 | **3.0** | 8,342 | **3.5** | 54 | **3.3** |
| cold start → first complete hover | = full index | 8,476 | **232** | 16,444 | **841** | 66 | **9.4** |
| cold start → first complete completion | = full index | 12,113 | **263** | 32,926 | **958** | 109 | **11** |
| cold full index | < 1 s / < 5 s | 6,225 | **231** | 8,342 | **841** | 54 | **9.3** |
| re-index on edit, typical note (p95) | < 5 ms | 1,404 | **2.1 (3.1)** | 7,612 | **1.8 (2.9)** | 5.2 | **1.6 (2.2)** |
| re-index on edit, 100k-line note | < 100 ms | 10,401 | **74** | 47,732 | **78** | 44 (12k lines) | **8.5** |
| completion p50 / p95 | p95 < 50 ms | 1,949 / 2,565 | **2.6 / 5.2** | 12,094 / 29,353 | **7.2 / 9.4** | 8.1 / 27 | **0.6 / 1.4** |
| hover p50 / p95 | – | 1,439 / 2,100 | **0.3 / 0.8** | 7,865 / 8,344 | **0.8 / 1.3** | 4.9 / 6.8 | **0.5 / 1.0** |
| RSS after index | – | 1,067 MB | **600 MB** | 5,012 MB | **2,628 MB** | 29 MB | **24 MB** |
| peak RSS | ≤ `main` | 4,320 MB | **4,266 MB** | 20,980 MB | **19,803 MB** | 48 MB | **32 MB** |

Times are in ms. On `main`, "full index" equals `initialize`, because `main` indexes synchronously inside
`initialize`. Diagnostics after an edit take about 304 ms for both servers, since the 300 ms debounce dominates.

Notes:
- **Index completeness.** v2 indexes more than `main` (10k: 866,681 vs 800,098 workspace symbols; hub references 59 vs 53).
  All of the difference comes from content past line 10,000 in the huge notes, which `main` never reads.
- **Peak RSS** is dominated in both servers by the benchmark's `workspace/symbol ""` query, which returns
  867k (10k) or 4.05M (50k) symbols in a single response. After indexing, v2 holds about half of `main`'s memory.
- **How the targets were reached.** The first v2 measurement missed four targets: cold index 1.6 s at 10k, completion p95 160 ms, and
  re-index of the 100k-line note (122–260 ms). Three fixes followed:
  - The serial merge of the index build became a parallel group-by: merge went from 321 to 18 ms at 10k.
  - Completion got cached candidates, parallel scoring and exact top-20 selection: p95 went from 141 to 4.7 ms.
  - The 100k-line note re-index went from 260 to 74 ms. Three changes did it:
    - stdin is now read by a dedicated thread that frames whole messages, where tokio's stdin had needed about 150 ms of 8 KiB blocking reads for a 5 MB didChange;
    - large texts are parsed in parallel chunks: 60 to 12 ms;
    - posting lists are patched with one splice per key: insert went from 52 to 14 ms.
- **Warm cache: not built.** With a cold index at 0.23 s for 10k notes and 0.84 s for 50k, an on-disk cache would add
  invalidation risk for little gain. This was decided in REWRITE.md.

## What's left

1. **Decisions for Felix.** Four ignored known-bug tests contradict non-ignored parity tests:
   - folder-qualified `[[Projects/…` completion;
   - Zettelkasten filename-only block links;
   - `link_filenames_only` for wikilinks;
   - the inverted append-heading range.

   v2 keeps `main`'s behaviour in all four. Each is a one-line switch once decided.
2. **Not in scope (feature requests, same as `main`):**
   - #46: md paths relative to the linking file;
   - #541: relative daily-note labels in completion;
   - #421: filename-only Zettelkasten block links.
3. **Slow paths left as they are:**
   - Block completion on a leading space (`[[ omega`, which scores every line in the vault) takes about 70–90 ms at 10k and about 240 ms at 50k.
   - A heading edit at 50k triggers a full unresolved recompute of about 50 ms.
   - `workspace/symbol ""` returns every symbol in the vault: about 16 GB peak at 50k, same as `main`. Capping that response would be a behaviour change.
4. **Not run:** benchmarks on a real-world vault, as opposed to the generated ones; a manual check in an editor (Neovim/VS Code) against Felix's
   own notes.
5. **Branch state.** `rewrite/v2` is committed locally and has not been pushed. No PR, per the campaign rule. The e2e suite is vendored
   at `tests/e2e/` (`UPSTREAM_COMMIT` 6f7cf561) and should be re-synced if `test/e2e-lsp` moves.
