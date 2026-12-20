# Parity harness and benchmarks

Tooling to measure the v2 rewrite against the `main` binary over real LSP stdio. Everything is
Python 3 stdlib; nothing here touches the network. Scratch output goes under `target-harness/`
(gitignored via `/target-*`).

| File | What |
|---|---|
| `tests/parity/lsp_client.py` | Minimal stdio JSON-RPC LSP client: Content-Length framing, request/response matching, automatic replies to server->client requests (`workspace/configuration`, `client/registerCapability`, `window/workDoneProgress/create`, `*/refresh`, `workspace/applyEdit` -> not applied), timestamps for every notification (diagnostics, `$/progress`), a realistic client-capabilities blob, `HOME` isolation. |
| `tests/parity/diff.py` | Runs OLD and NEW against two copies of a vault, sends every side-effect-free request at a grid of positions, normalizes and diffs. |
| `tests/parity/triage.py` | Assigns a cause (intentional fix / main bug fixed / accepted ordering) to every difference left after `--accept-intentional`. |
| `tests/parity/RESULTS.md` | Final parity results: counts per request type and every remaining difference pattern explained. |
| `bench/gen_vault.py` | Deterministic vault generator: `sample` (parity vault) and `large` (scale-parameterized perf vault). |
| `bench/bench.py` | Latency / memory benchmark of one or more binaries over one or more vaults. |

## Old binary

`main` is built without touching any checkout:

```bash
cd ~/src/markdown-oxide-rewrite
mkdir -p target-harness/old-src
git archive main | tar -x -C target-harness/old-src
(cd target-harness/old-src && CARGO_TARGET_DIR=$PWD/../old-target ~/.cargo/bin/cargo build --release)
OLD=target-harness/old-target/release/markdown-oxide
```

Note: `main` only indexes the first **10,000 lines** of each file (`MAX_INDEXED_LINES` in
`src/vault/mod.rs`); v2 has no cap. Links, headings, tags and blocks past line 10,000 exist only
for v2, so the large vault's huge notes, `ws_symbols` and `hub_refs` legitimately differ.

## Vaults

```bash
python3 bench/gen_vault.py sample target-harness/vault-sample            # 67 files, ~60 notes
python3 bench/gen_vault.py large  target-harness/vault-10k --notes 10000 # ~2 s
python3 bench/gen_vault.py large  target-harness/vault-50k --notes 50000 # ~5 s, 640 MB
#   options: --avg-lines 200 --huge 3 --huge-lines 100000 --seed 1 --force
```

The sample vault covers: category-theory topic notes and 14 daily notes, wikilinks with
aliases/headings/blocks, md links (`%20`, `<...>`, `#heading`), path links into folders, nested
and 7-hash headings, headings in quotes/lists, block ids (most `\w`-only; every third hyphenated,
which `main` truncates at `-`), embeds `![[x#^id]]`, inline + frontmatter tags (list and flow
style) and aliases, nested tags, footnotes (incl. undefined), link reference definitions
(including wrapped across lines), fenced code (```` ``` ````, `~~~`, in list items, in quotes,
unclosed at EOF), callouts, unresolved links/headings/blocks, dotted names (`v2.0 Release`,
`notes.v1.2`), unicode names/tags, an empty note, a hidden folder and a non-md file
(`Edge Cases.md` collects most edge cases). File mtimes are set explicitly
(`1700000000 + 60*i`), so the newest-first reference order is deterministic.

The large vault: N notes in 40 folders, triangular line count around `--avg-lines`, ~30% link
lines (wiki, heading, block, md, unresolved), tags, block ids, code fences, footnotes; plus
`--huge` notes in `huge/` (alternating `--huge-lines` and 20,000 lines) and a `Hub.md`.

## Parity diff

```bash
python3 tests/parity/diff.py --old $OLD --new target/release/markdown-oxide \
    --vault target-harness/vault-sample --out target-harness/parity-out
# validate the harness itself: old vs old must report 0 differences
python3 tests/parity/diff.py --old $OLD --new $OLD --vault target-harness/vault-sample --out target-harness/parity-old-vs-old
```

Options: `--files 'Edge*' 'people/*'` (subset), `--max-positions 30` (per file per grid),
`--no-edits`, `--strict-order`, `--rediff` (re-diff saved `old.json`/`new.json` without
running servers, e.g. after changing normalization), `--keep` (keep temp vaults + stderr).
The e2e fixture vaults work too: `--vault ~/src/markdown-oxide-e2e/tests/e2e/vaults/study`
(read-only; the harness copies the vault).

What it does, per binary (both run in parallel threads, each on its own copy of the vault and
its own empty `HOME`):

1. `initialize` (the realistic capabilities blob in `lsp_client.py`: semantic tokens, workspace
   edits with resource ops, file operations, work-done progress, inlay hints), `initialized`.
2. `didOpen` every note; wait until each has diagnostics and none arrived for 1 s; record them.
3. Per note: `documentSymbol`, `codeLens`, `semanticTokens/full` (decoded to absolute
   `[line, char, len, type, mods]`), `inlayHint` (whole file).
4. Per note, at a probe grid (inside every wikilink, md link, heading, tag, footnote, block id,
   link ref, link ref def, plus 0:0): `hover`, `definition`, `references`, `rename`
   (WorkspaceEdit is only recorded, never applied), `codeAction` (zero-width range).
5. Per note, at a completion grid (after `[[`, inside `[[xxx`, after `[[x#`, after `](`, inside
   `](xxx`, after/inside `#tag`, after `[^`, after `>`, every 4th line end): `completion` with
   the matching trigger context.
6. `workspace/symbol` for `""`, `func`, `Def`, `cafe`, `v2.0`, `Examples`, `limit`, `#`, `zzzz`.
7. Typing scenarios on `--edit-file` (default `Functor.md`): ~40 `didChange`s that append a line
   such as `[[Functor#^`, `[x](<Natural Tra`, `#math/`, `> [!no`, `` `[[Fun `` and request
   completion at its end (plus a hover), then restore the text and record diagnostics again.
8. `shutdown` (main exits without replying) / `exit`.

`executeCommand` is not exercised (its effects are edits and file creation).

Normalization: temp roots (path and `file://` URI) -> `<ROOT>`; dates within today±8 days ->
`<TODAY+n>`; in completion results `next/last <Weekday>` -> `<WEEKDAY>` and nanoid block ids
(`^` + 5 chars of `[a-g1-9]` not present in the vault) -> `^<NANOID>`.

Comparison: results are compared as JSON. For results with no defined order (references,
definition, workspace/symbol, codeLens, inlayHint, codeAction, diagnostics, rename edits) a
difference that disappears after sorting is counted as "order/tie-only" and not listed (use
`--strict-order` to list them). `main` itself is nondeterministic there (rayon `par_iter` and
HashMap order), so old-vs-old needs this. Completion items are compared sorted by
(sortText, label), and when a response has >= 20 items the items sharing the sortText of the last
returned item (the tie class at `main`'s top-20 cut, which varies run to run) are collapsed into
one placeholder. Never publishing diagnostics for a clean file counts the same as publishing `[]`.

`--accept-intentional` additionally writes `summary-accepted.md` / `report-accepted.json`, in
which only the decided format-level v2 changes are normalized (on both sides, before comparing):
the hover / completion-documentation backlinks section (everything from `# Backlinks` on; the
previews are still compared exactly), completion `sortText` and item order (items are compared as
a set; the tie class at the top-20 cut is collapsed per side using that side's own `sortText`; the
report lists labels present on one side only), the 7 callout types past `main`'s 20-item cut,
and, for references / codeLens locations / rename `documentChanges`, the order of files that
share one mtime (`main` had those in HashMap order; runs of equal mtime are put in URI order, the
order inside a file and across different mtimes is still compared). Nothing else is hidden.

`tests/parity/triage.py --out DIR --vault VAULT` explains every difference left in
`DIR/report-accepted.json`: it derives a cause per request from the vault text at the probe
position and at each differing location / item / edit (code fences, line >= 10,000, heading
syntax, link reference syntax, ...) and writes `DIR/triage.md` / `triage.json`; exit status 1 if
any difference is unexplained. Results of the final run: `tests/parity/RESULTS.md`.

Output in `--out`: `summary.md` (counts per request type, then each type's differences grouped
by pattern, e.g. `old null / new non-empty`, `completion labels differ (new lacks some)`,
`diagnostic messages: fewer in new [...]`, `fields: .items[].sortText, .items[].textEdit.newText`,
with three examples each), `report.json` (every differing request with both normalized results),
`old.json` / `new.json` (all normalized results by key, e.g.
`textDocument/hover Functor.md 9:30 (wikilink)`). Exit code 0 = no differences.

Validated: old vs old on the sample vault gives 11,252 requests, 0 differences (≈800 order/tie-only,
all from `main`'s own nondeterminism). A deliberately different "new" (main with
`unresolved_diagnostics = false`, `heading_completions = false` via its `HOME`) is reported
as expected (55 diagnostics "old non-empty / new nothing published", ~1,000 completions with
differing labels).

## Benchmarks

```bash
python3 bench/bench.py --bin old=$OLD --bin new=target/release/markdown-oxide \
    --vault e2e-study=$HOME/src/markdown-oxide-e2e/tests/e2e/vaults/study \
    --vault 10k=target-harness/vault-10k --vault 50k=target-harness/vault-50k \
    --reps 3 --out target-harness/bench-out
```

Writes `bench.json` (every run) and `bench.md` (median of `--reps` fresh servers per cell, one
column per binary). The vault is only read (edits are in-memory `didChange`s). Runs use a warm
OS page cache (no root to drop caches; every file is read once before the first run). The
machine is shared with other builds, so expect noise; compare medians across reps. Metrics are
described in `bench.py`'s docstring: `init_ms`, cold first hover/completion (initialize ->
answer, without waiting for the index), `full_index_ms` (end of the `$/progress` whose begin
title contains "Indexing vault"; `init_ms` for servers without it, i.e. `main`), `ws_symbols` /
`hub_refs` (index-completeness proxies), re-index on edit for a typical note and the largest
note (didChange inserting a link at line 3 -> first `definition` on it that resolves),
diagnostics after edit (`main` debounces 300 ms), completion and hover p50/p95, peak RSS
(`VmHWM`).

Long runs: `--phase-budget 60` stops each latency series after 60 s (minimum 3 edits / 5
requests; counts reported as `*_n`), `--edit-timeout 30` stops re-sending definition for one edit,
`--verbose` prints per-phase timestamps. `main` on 50k notes needs ~8 min per rep.

### `main` baseline (2026-12-20, 32 cores, shared machine, median of 3)

| metric | e2e `study` (208) | 10k notes | 50k notes |
|---|---:|---:|---:|
| init_ms (= full index) | 32 | 5,523 | 7,322 |
| first_hover_ms | 37 | 8,062 | 16,108 |
| first_completion_ms | 52 | 11,910 | 32,192 |
| ws_symbols (`""`) | 1,618 | 800,098 | 3,986,218 |
| hub_refs | 30 | 53 | 55 |
| reindex_typical_ms (p95) | 4.9 (20) | 1,474 (3,108) | 7,610 (9,395) |
| reindex_huge_ms | 64 (12k lines) | 10,397 (100k lines) | 49,408 |
| diag_after_edit_ms | 307 | 3,910 | 9,779 |
| completion p50 / p95 ms | 9 / 27 | 1,907 / 2,344 | 11,351 / 36,819 |
| hover p50 / p95 ms | 4.9 / 6.2 | 1,421 / 1,693 | 7,649 / 8,132 |
| peak_rss_mb | 46 | 4,379 | 20,817 |

Large vaults: `gen_vault.py large --notes N` defaults (avg ~220 lines, 2 x 100k-line + 1 x
20k-line notes); 10k = 114 MB, 50k = 537 MB of Markdown. Full output:
`target-harness/bench-old{,-50k}/bench.{md,json}`.

## e2e suite (`test/e2e-lsp`)

Branch `test/e2e-lsp` has **no commits beyond `main`** (as of 2026-12-20). The suite exists as
uncommitted work in the worktree `~/src/markdown-oxide-e2e` (`tests/e2e_*.rs`, `tests/e2e/`
harness + generators + 8 fixture vaults, and a modified `.github/workflows/test.yml`); see its
`tests/e2e/README.md`. It runs with `cargo test --test 'e2e_*'` and supports
`E2E_SERVER_BIN=/path/to/markdown-oxide` to drive another build, so v2 can be tested without
copying (`-- --include-ignored` also runs the tests marked as known `main` bugs). Its harness
synchronizes on server signals that v2 must keep: one `window/logMessage` "Update Vault Done"
per didOpen/didChange, a `$/progress` `end` per vault rebuild (any `end` counts, so v2's initial
"Indexing vault" end is counted too), and diagnostics publications.
