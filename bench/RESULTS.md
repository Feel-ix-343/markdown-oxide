# Final pass (2026-12-20 08:06 UTC, `rewrite/v2` @ faaa4de7, quiet machine)

NEW = `target-harness/final-bin/markdown-oxide`, 3 reps per vault, load 2.4–2.9 throughout
(`target-harness/bench-final/`, `target-harness/bench-final.log`). OLD = the `main` baselines below.
**Every target is met.** This supersedes the first-pass NEW numbers further down, which were measured
under load 59–407 on the build before the cold-index, completion and large-file work.

| metric | target | 10k OLD | 10k NEW | 50k OLD | 50k NEW | study OLD | study NEW |
|---|---|---:|---:|---:|---:|---:|---:|
| `initialize` | < 50 ms | 6,225 | 3.0 | 8,342 | 3.5 | 54 | 3.3 |
| cold init → first hover / completion | = full index | 8,476 / 12,113 | 232 / 263 | 16,444 / 32,926 | 841 / 958 | 66 / 109 | 9.4 / 10.6 |
| cold full index | < 1 s / < 5 s | 6,225 | 231 | 8,342 | 841 | 54 | 9.3 |
| re-index typical (p95) | < 5 ms | 1,404 | 2.1 (3.1) | 7,612 | 1.8 (2.9) | 5.2 | 1.6 (2.2) |
| re-index 100k-line note (study: 12k) | < 100 ms | 10,401 | 74 | 47,732 | 78 | 44 | 8.5 |
| diagnostics after edit, typical / huge | – | 3,834 / 10,634 | 303 / 414 | 11,812 / 46,497 | 304 / 428 | 309 / 367 | 303 / 311 |
| completion p50 / p95 | p95 < 50 ms | 1,949 / 2,565 | 2.6 / 5.2 | 12,094 / 29,353 | 7.2 / 9.4 | 8.1 / 26.6 | 0.6 / 1.4 |
| hover p50 / p95 | – | 1,439 / 2,100 | 0.28 / 0.8 | 7,865 / 8,344 | 0.8 / 1.3 | 4.9 / 6.8 | 0.5 / 1.0 |
| RSS after index | – | 1,067 | 600 | 5,012 | 2,628 | 29 | 24 |
| peak RSS (MB) | ≤ main | 4,320 | 4,266 | 20,980 | 19,803 | 48 | 32 |
| ws symbols / hub refs | proxy | 800,098 / 53 | 866,681 / 59 | 3,986,218 / 55 | 4,052,918 / 55 | 1,618 / 30 | 1,623 / 30 |

# v2 vs `main`: benchmark results (2026-12-20)

**Binaries**
- OLD: `target-harness/old-target/release/markdown-oxide`, built from `main`. It indexes only the first 10,000 lines of each file.
- NEW: `target-harness/new-bin/markdown-oxide`, a copy of `target-release/release/markdown-oxide` built from `rewrite/v2` @ `66026d83` with a clean `src/` (sha256 `850287db…4b8296`).

**Harness:** `bench/bench.py` over LSP stdio. The client advertises `window.workDoneProgress`. Each rep starts a fresh server with an empty `HOME`. The OS page cache is warm. Raw data:

| data | path |
|---|---|
| NEW pass 1 | `target-harness/bench-v2/` |
| NEW pass 2 | `target-harness/bench-v2-pass2-new/` |
| NEW pass 3 | `target-harness/bench-v2-pass3-new/` |
| OLD, earlier baselines (3 reps each, load not recorded) | `target-harness/bench-old/` (e2e-study, 10k), `target-harness/bench-old-50k/` (50k) |
| OLD, new rep with load recorded and the new metrics | `target-harness/bench-v2-pass2-old/`, `target-harness/bench-v2-pass2-old50k/` |

Logs, including `uptime` before and after each pass: `target-harness/bench-v2*.log`.

## Machine

- Intel Xeon Platinum 8488C, 32 vCPUs (`nproc` = 32, 1 socket, 2 threads/core), 247 GB RAM, Linux 7.0.0-1021-aws.
- **The host is shared and was heavily overloaded for the whole run.** The 1-minute load average was 59–407 on 32 CPUs, usually 85–200. Every rep records `os.getloadavg()` before and after (`load_before` / `load_after` in `bench.json`).

`uptime` per pass (1/5/15 min load):

| pass | before | after |
|---|---|---|
| NEW pass 1 (all three vaults, 3 reps) | 110.6 / 98.0 / 103.5 | 161.9 / 163.9 / 133.3 |
| NEW pass 2 | 91.7 / 149.6 / 132.8 | 120.8 / 137.1 / 134.8 |
| OLD pass 2, e2e-study + 10k (1 rep) | 120.8 / 137.1 / 134.8 | 129.5 / 134.1 / 134.7 |
| OLD pass 2, 50k (1 rep) | 129.5 / 134.1 / 134.7 | 115.4 / 204.6 / 175.9 |
| NEW pass 3 | 155.9 / 211.5 / 178.3 | 220.8 / 244.0 / 205.2 |

Load per rep (1-minute value, before → after):

- NEW 10k:
  - pass 1: 135→92, 85→59, 59→267
  - pass 2: 87→85, 79→187, 187→178
  - pass 3: 127→184, 199→205, 205→214
- NEW 50k:
  - pass 1: 330→145, 145→180, 177→162
  - pass 2: 183→134, 130→203, 199→121
  - pass 3: 197→111, 111→375, 407→221

Timings in this file are therefore upper bounds. On an idle 32-core box they would be lower, and the spread between reps comes from the load, not from the code. CPU-bound parallel phases suffer most: the cold index competes for cores with 3–12× oversubscription.

## Vaults

| name | notes | size | typical note | largest note |
|---|---:|---:|---|---|
| e2e-study (`tests/e2e/vaults/study`) | 208 | 0.8 MB | `Limits/Coequalizer.md` | `Exercise log.md`, 12,005 lines |
| 10k (`target-harness/vault-10k`) | 10,004 | 114 MB | `area34/Lambda image 5594.md` | `huge/Huge note 0.md`, 100,000 lines |
| 50k (`target-harness/vault-50k`) | 50,004 | 537 MB | `area38/Delta kernel 15958.md` | `huge/Huge note 0.md`, 100,000 lines |

The 10k and 50k vaults were made by `bench/gen_vault.py large` with defaults: `--huge 3`, so each has two 100,000-line notes and one 20,000-line note in `huge/`. The study vault in this worktree is identical to the one in `~/src/markdown-oxide-e2e` that the old baseline used.

## Results

How to read the columns:
- **OLD** is the median of 4 reps: 3 earlier baseline reps plus 1 rep in this session. `rss_after_index` is new and has the one session rep only.
- **NEW** is the median of 9 reps (passes 1–3). Completion p50/p95 use pass 3 only (3 reps), because passes 1–2 had a barrier bug, explained in harness changes below.
- **Speedup** = OLD / NEW.
- All times are wall clock in ms, measured in the client.

### 10k notes, the target vault

| metric | target | OLD | NEW | speedup | NEW range | met? |
|---|---|---:|---:|---:|---|---|
| `initialize` response | < 50 ms | 6,225 | **4.8** | 1300× | 2.8–127 | yes (median); 1 of 9 reps was 127 ms at load 79→187 |
| cold init → first hover (complete answer) | = full index, < 1 s | 8,476 | **1,579** | 5.4× | 603–3,262 | equal to full index: yes. Under 1 s: no (3 of 9 reps) |
| cold init → first completion | = full index, < 1 s | 12,113 | **1,692** | 7.2× | 735–3,705 | as above. Completion lands about 115 ms after the index (completion cost) |
| cold full index (progress end) | < 1 s | 6,225 | **1,578** | 3.9× | 603–3,261 | **no** (3 of 9 reps < 1 s; see notes) |
| server-side index ("Vault Construction took") | – | – | 1,910 | – | 598–3,160 | – |
| re-index on edit, typical note | < 5 ms | 1,404 | **1.6** | 900× | 0.95–13 | yes (median); p95 over reps 2–258 ms |
| re-index on edit, 100k-line note | < 100 ms | 10,401 | **122** | 85× | 66–193 | **no** (median; 4 of 9 reps < 100 ms) |
| diagnostics after edit, typical (300 ms debounce in both) | – | 3,834 | **304** | 12.6× | 303–344 | – |
| diagnostics after edit, 100k-line note | – | 10,634 | **632** | 16.8× | 435–1,174 | – |
| completion p50 | – | 1,949 | **60.8** | 32× | 59.6–72.4 | – |
| completion p95 | < 50 ms | 2,565 | **160** | 16× | 142–207 | **no** |
| hover p50 / p95 | – | 1,439 / 2,100 | **0.44 / 1.16** | 3270× / 1810× | – | – |
| RSS after index + first diagnostics | – | 1,067 | **728** | 0.68× | 724–735 | 32% less |
| peak RSS (incl. `workspace/symbol ""`) | ≤ main | 4,320 | **4,318** | 1.0× | 4,312–4,324 | yes (equal) |
| workspace/symbol "" count | proxy | 800,098 | 866,681 | – | – | differs by design, see completeness |
| references to hub note | proxy | 53 | 59 | – | – | differs by design |

### 50k notes

| metric | target | OLD | NEW | speedup | NEW range | met? |
|---|---|---:|---:|---:|---|---|
| `initialize` response | < 50 ms | 8,342 | **3.9** | 2100× | 2.7–10 | yes |
| cold init → first hover | = full index | 16,444 | **5,006** | 3.3× | 2,989–5,111 | 5 of 9 reps (6 of 9 for completion) hit the 5 s `INDEX_GRACE` and answered from the partial vault |
| cold init → first completion | = full index | 32,926 | **5,014** | 6.6× | 3,578–5,111 | as above |
| cold full index | < 5 s | 8,342 | **5,418** | 1.5× | 2,988–9,849 | **no** (median; 4 of 9 reps < 5 s) |
| server-side index | – | – | 4,931 | – | 3,824–9,844 | – |
| re-index, typical note | < 5 ms | 7,612 | **1.5** | 5000× | 0.66–1.9 | yes |
| re-index, 100k-line note | < 100 ms | 47,732 | **89** | 540× | 62–146 | yes (median); 4 of 9 reps > 100 ms |
| diagnostics after edit, typical | – | 11,812 | **304** | 39× | 303–305 | – |
| diagnostics after edit, 100k-line note | – | 46,497 | **698** | 67× | 632–1,080 | – |
| completion p50 | – | 12,094 | **280** | 43× | 277–402 | – |
| completion p95 | (< 50 ms at 10k) | 29,353 | **891** | 33× | 883–1,828 | no target at 50k; far above the 10k target |
| hover p50 / p95 | – | 7,865 / 8,344 | **0.25 / 0.79** | – | – | – |
| RSS after index | – | 5,012 | **3,097** | 0.62× | 2,843–3,359 | 38% less |
| peak RSS | ≤ main | 20,980 | **20,027** | 0.95× | 20,018–20,141 | yes |
| workspace/symbol "" count | proxy | 3,986,218 | 4,052,918 | – | – | differs by design |
| references to hub note | proxy | 55 | 55 | – | – | identical |

### e2e study vault (208 notes)

| metric | target | OLD | NEW | speedup |
|---|---|---:|---:|---:|
| `initialize` response | < 50 ms | 54.4 | **3.2** | 17× |
| cold init → first hover / completion | = full index | 66.1 / 108.8 | **11.5 / 13.7** | 5.8× / 7.9× |
| cold full index | – | 54.4 | **11.4** (server-side 7) | 4.8× |
| re-index, typical / largest note (12k lines) | < 5 ms / – | 5.2 / 44.1 | **0.79 / 12.3** | 6.5× / 3.6× |
| diagnostics after edit, typical / largest | – | 309 / 367 | **302 / 324** | (both are the 300 ms debounce) |
| completion p50 / p95 | < 50 ms | 8.1 / 26.6 | **1.2 / 2.1** | 7× / 13× |
| hover p50 / p95 | – | 4.9 / 6.8 | **0.13 / 0.69** | – |
| RSS after index / peak RSS | ≤ main | 29.4 / 47.8 | **22.7 / 36.1** | 0.77× / 0.76× |
| workspace/symbol count / hub refs | proxy | 1,618 / 30 | 1,623 / 30 | – |

One NEW pass-3 rep had a completion p95 of 71 ms on this vault, at load 116→137. The other reps were about 2 ms.

### Index completeness (both servers indexed the same vault)

The counts differ only where `main`'s 10,000-line cap (`MAX_INDEXED_LINES`) applies, and the differences match exactly:

- **hub refs, 10k: 53 vs 59.** The hub note `Space morphism 1461` is linked 3 + 1 + 2 = 6 times after line 10,000 in `huge/Huge note 0/1/2.md` (checked with `tail -n +10001 | grep -ci`). 53 + 6 = 59.
- **hub refs, 50k: 55 vs 55.** The 50k hub note is never linked after line 10,000.
- **workspace/symbol, 10k: +66,583; 50k: +66,700.** Both vaults have the same layout of huge notes (2 × 100k lines + 1 × 20k lines), so 2 × 90k + 10k lines exist only for v2. That is about 0.35 symbols per line, matching the generator's heading/tag/block density. The two deltas agree to within 0.2%.
- **workspace/symbol, study: 1,618 vs 1,623.** `Exercise log.md` has 12,005 lines and some symbol lines after line 10,000.

## In-process index timing (phase breakdown)

Command, three runs each: `cargo test --release --lib index::tests::timing -- --nocapture`, with `MOXIDE_BENCH_DIR` set and `CARGO_TARGET_DIR=$PWD/target-bench`. Run under load 105–173.

Vaults:
- "generated" is the test's own generator, 10,000 notes × 200 lines, 79 MB, in scratch.
- "vault-10k" and "vault-50k" are byte copies of the bench vaults, with `note0.md` added as a copy of the typical note because the test re-indexes `note0.md`. The test's "build N notes" label prints the default N when the directory is reused; ignore it.

| vault | discover | read+parse (parallel) | merge (serial) | total build | re-index 1 note | re-index 100k-line note (parse alone) | `all_targets` |
|---|---:|---:|---:|---:|---:|---:|---:|
| generated 10k | 14 ms | 90–101 ms | 94–116 ms | **205–221 ms** | 0.3–2.0 ms | 57–59 ms (59–68 ms) | 14–17 ms, 620k targets |
| vault-10k copy | 17–19 ms | 284–315 ms (2,212 in a load spike) | 297–309 ms (797 in a spike) | **599–642 ms** (3,028) | 0.4–0.7 ms | 68–120 ms | 32–68 ms, 895k targets |
| vault-50k copy | 95–229 ms | 1,196–2,526 ms | 1,771–2,363 ms | **3,066–4,984 ms** | 0.4–0.6 ms | 53–70 ms | 158–174 ms, 4.13M targets |

The LSP server's own build times (598–629 ms at 10k in quiet-ish reps, 3.8–5.4 s at 50k) match the vault copies. REWRITE.md's "about 0.2 s at 10k notes, about 1.4 s at 50k" comes from the lighter generated vault. The bench vaults have more links, tags and blocks per note and the huge notes, and cost about 3× that.

## Target misses and likely causes

1. **Cold full index, 10k (< 1 s): median 1.58 s, best 0.60 s. 50k (< 5 s): median 5.4 s, best 3.0 s.**
   - In-process, the 10k bench vault builds in 0.6 s and the 50k vault in 3.1–5.0 s, so both targets are met only when the box is not oversubscribed. The LSP numbers move with load (0.6 s at load about 85, 3.2 s at about 190).
   - The structural cause is the **serial merge phase**, `index/walk.rs::assemble` → `Vault::insert_with_contrib` → `add_contrib`. It takes about 50% of the build: 300 ms of 600 ms at 10k, 1.8–2.4 s of 3–5 s at 50k. It also grows faster than linearly, about 6–8× for 5× the notes.
   - It runs on one thread. For every file it moves every contribution into std-SipHash `HashMap<String, Vec<RefLoc>>` (`link_refs`, `by_key`, `by_rel`, `linkref_counts`, `odd_groups`) and `BTreeMap<String, …>` (`tag_refs`, `tag_defs`). That is about one SipHash plus probe per link, and one O(log n) string-comparison descent per tag occurrence, over millions of entries with cache-missing tables.
   - Options:
     - a faster hasher (FxHash or ahash) for the string-keyed maps;
     - building per-chunk partial maps in the rayon phase and merging them, or sharding by key hash;
     - for the BTreeMaps, collect and sort once at the end, which is cheap because file IDs are monotonic in bulk mode.
   - The parallel read+parse phase is the other half. It scales with the cores the box actually gives it.
2. **Re-index of a 100k-line note (< 100 ms): median 122 ms at 10k, 89 ms at 50k (range 62–193).**
   - In-process `upsert` is 53–120 ms, and almost all of it is `parse::parse` of the 100k-line text on a single thread (parse alone 59–68 ms). The LSP path adds the full-text didChange JSON, about 5 MB here, plus the definition round trip.
   - This is borderline under load. Options: a faster parser on huge files, or incremental sync.
3. **Completion p95 (< 50 ms at 10k): 160 ms; p50 61 ms (50k: p50 280 ms, p95 891 ms).**
   - Per-prefix medians (pass 3, `completion_by_prefix` in `bench.json`) at 10k:
     - `[[zzqx`, which matches nothing: 57–79 ms;
     - `[[Fun`, `[[alpha be`, `[[Huge`, `[[Functor#`: 58–98 ms;
     - `[[a`, a single char that matches almost everything: 141–201 ms;
     - `#`: 41–47 ms; `[[` (recent files only): about 1 ms.
   - At 50k the same pattern is about 4.5× higher (`[[zzqx` 268–400 ms, `[[a` 880–1,513 ms).
   - Because even a needle that matches nothing costs about 60 ms, the cost floor is **building the candidate list**, not the matching. `features/completion/link.rs::link_completions` runs on **every** completion request:
     - It walks all ~895k targets (4.1M at 50k) of the cached `query::all_targets`.
     - For each target it calls `LinkCompletion::new`, which allocates a `Vec` and `format!`s a `"{stem}#{heading}"` / `"{stem}#^{id}"` match string. It also calls `DailyNote::from_target`, which tries to parse the daily-note date format against every file stem.
     - Then it builds a `HashSet` of all refnames.
     - Then `matcher.rs::fuzzy_match` scores everything (parallel above 4,096 items) and does a full stable `sort_by_key` of all matches, about 1M for `[[a`, only to `take(20)`.
   - Fixes:
     - cache the `Vec<LinkCompletion>` (or just the match strings plus targets) per `vault.generation()`, as `all_targets` already is;
     - select the top 20 with a bounded heap or `select_nth_unstable_by` instead of a full sort;
     - stop date-parsing every stem (match against the ±7-day set instead).
   - `main` used the same algorithm, which is why it took about 2 s. v2 is 32× faster but still O(vault) per keystroke.
4. **`initialize` < 50 ms:** met in 26 of 27 NEW reps. The exception was 127 ms (10k, pass 2 rep 1) during a load spike, while the server was idle-waiting with nothing to compute. It is noise, not a code path.
5. **Peak RSS ≤ main:** met, but only just: 4.32 vs 4.32 GB at 10k and 20.0 vs 21.0 GB at 50k.
   - The peak in both servers is the proxy query `workspace/symbol ""`, which builds 867k (4.05M) `SymbolInformation` values and serializes them in one response.
   - The index itself is 32–38% smaller in v2: 728 MB vs 1,067 MB at 10k, 3.1 vs 5.0 GB at 50k.
   - A real client never sends `""` on a vault this size. Still, capping or streaming workspace-symbol results (or ranking and truncating them, as completion does) would remove a 16 GB transient at 50k.

## Correctness issue in the benchmarked build: stale reads after didChange (fixed since)

`bench/read_after_write.py BINARY VAULT NOTE` sends didChange (appending a `[[a` line at a new line index) and then immediately a completion on that line:

| server | vault | delay | empty completions |
|---|---|---|---|
| v2 @ `66026d83` (the benchmarked binary) | study | none | **16–19 / 20** |
| v2 @ `66026d83` | 10k | none | **20 / 20** |
| v2 @ `66026d83` | study | 0.3 s sleep before the completion | 0 / 20 |
| `main` | study | none | 0 / 20 |
| v2, `target-release` build of 04:16 (≈ `c24e1eba` "didChange ordering") | study (twice), 10k | none | 0 / 20 each |

The benchmarked build often answered a request sent right after a didChange from the **previous** text, which is exactly the type-then-complete pattern editors produce.

- **Cause:** it parsed in `spawn_blocking` before queueing for the vault write lock. tower-lsp runs handlers concurrently, so the request's read lock could win.
- **Fix:** `c24e1eba` was committed by another worker during this run. It makes `write_owned().await` the first await of `update_document`, and the FIFO tokio RwLock then orders the reads behind it. With it, the check gives 0/20.
- **Cost of the fix:** readers now also wait while a huge note parses, since the parse runs under the write lock. That is about 60 ms for a 100k-line note.
- **Effect on the benchmark:** none on re-index latency, which was always measured as "didChange → first definition that resolves" (definition is re-sent), so it includes the time until the new text is visible. Completion latency is protected by the new barrier in `bench.py` (below).

### Sanity run of the fixed build (1 rep each, `target-harness/bench-v2-new0416/`)

This is the 04:16 `target-release` build (copied to `target-harness/new-bin-0416/`), run at the highest load of the session: 1-minute load 246→195 for 10k and 187→250 for 50k.

| vault | `initialize` | full index | first hover | re-index typical / 100k-line | completion p50 / p95 | RSS after index / peak | ws_symbols / hub refs |
|---|---:|---:|---:|---:|---:|---:|---:|
| 10k | 51 ms | 2,271 ms | 2,271 ms | 1.9 / 233 ms | 62 / 309 ms | 726 / 4,315 MB | 866,681 / 59 |
| 50k | 7 ms | 3,565 ms | 3,566 ms | 2.7 / 257 ms | 287 / 1,530 ms | 3,360 / 20,131 MB | 4,052,918 / 55 |

- The index counts and memory are identical to the benchmarked build.
- The 100k-line re-index came out about 2× slower: 233–257 ms, against a median of 89–122 ms and a maximum of 193 ms before.
  - Load is the likely cause. In both builds the didChange → resolving-definition time is about one parse of the note: before the fix, definitions were re-sent until the insert landed; now they queue behind the write lock.
  - One rep cannot rule out a regression. A quiet-machine rerun of both builds on `reindex_huge_ms` is the cheap way to tell.

## Harness changes in this run (`bench/**`, `tests/parity/lsp_client.py`)

- **Deadlock fix:** `LspClient._lock` is now an `RLock`. `wait_for` evaluates its predicate while holding the condition lock, and the index-progress predicate called `progress_end_time`, which takes the same lock. Any server that sends "Indexing vault" progress, meaning v2, therefore hung the bench forever at "wait index end". `main` sends no such progress and never hit it.
- **Completion barrier:** after the didChange that appends the completion lines, the bench now polls completion on the appended `#` line until it returns items. The old barrier was a single hover. Without this, v2's first completion samples sometimes ran against the stale text and returned null fast.
  - Passes 1–2 have a few such samples. Their completion p50/p95 (10k: 62–111 / 142–361 ms) are close to pass 3's, but the table uses pass 3 only.
- **New metrics:**
  - `rss_after_index_mb`: VmHWM after index and first diagnostics, before `workspace/symbol ""`;
  - `server_index_ms`: the server's own "Vault Construction took N ms" log. v2 logs it; `main`'s line was never seen by the client;
  - `completion_by_prefix` (json only): per-line p50/max latency and item count;
  - per-rep `load_before` / `load_after`, also listed in `bench.md`.
- **New script:** `bench/read_after_write.py`, the stale-read check above.
- Already present, no change needed: the client advertises `window.workDoneProgress: true` (in `CLIENT_CAPABILITIES`) and answers `window/workDoneProgress/create`. The largest note in 10k/50k is a 100,000-line note, so `reindex_huge_ms` is the 100k-line edit. Its edit goes at line 2, inside `main`'s cap.

## Reproduce

```bash
cd ~/src/markdown-oxide-rewrite
mkdir -p target-harness/new-bin && cp target-release/release/markdown-oxide target-harness/new-bin/
python3 bench/bench.py --bin new=target-harness/new-bin/markdown-oxide \
    --vault e2e-study=tests/e2e/vaults/study --vault 10k=target-harness/vault-10k \
    --vault 50k=target-harness/vault-50k --reps 3 --verbose --out target-harness/bench-v2-pass3-new
python3 bench/bench.py --bin old=target-harness/old-target/release/markdown-oxide \
    --vault 10k=target-harness/vault-10k --reps 1 --out target-harness/bench-v2-pass2-old
python3 bench/read_after_write.py target-harness/new-bin/markdown-oxide tests/e2e/vaults/study Limits/Coequalizer.md
```
