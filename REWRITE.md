# markdown-oxide v2 rewrite

Branch `rewrite/v2`, worktree `~/src/markdown-oxide-rewrite`. Felix asked to "rewrite all of
Markdown Oxide". This file is the plan and the contract that the parallel workers build against.

## Goals and ground rules

- **Drop-in replacement.** Same binary name (`markdown-oxide`), CLI (`daily`, `config`), `.moxide.toml`
  and `~/.config/moxide/settings.toml` keys and defaults, Obsidian config import, LSP capabilities,
  trigger characters, command names and response shapes.
- **Behaviour parity is the acceptance bar.** Anything that differs from `main` has to be on purpose:
  either one of the known bugs listed below, or a written entry in "Behaviour differences".
- **Written from scratch.** General crates are fine (tower-lsp fork, tokio, serde, serde_yaml, regex,
  nucleo-matcher, rayon, walkdir, chrono, fuzzydate, clap, config). **No Markdown-specific crates**:
  no pulldown-cmark, comrak or markdown-rs. The CommonMark-aware scanner is our own.
- **Much faster on new vaults.** One read and one parse pass per file, done in parallel. No rope.
  Inverted indexes so that queries never scan the whole vault. Re-index one file per change.
- **Testable without stdio.** `markdown_oxide::api::Workspace` drives every feature in-process.
- Positions use **Unicode scalar (char) columns**, the same as `main` (it uses ropey char offsets).
  This is not UTF-16, but switching would change every response for non-ASCII text, so we keep it.

## Performance requirements (hard, from Felix: "Make the rewrite way faster on new vaults and use reasonable indexers")

**Cold start on a vault never seen before** is the primary target:

- **Non-blocking `initialize`.** Reply right away with an empty vault, then build the index on a
  background thread with work-done progress (`$/progress` begin/report/end, "Indexing vault").
  Documents opened during indexing go into the live vault at once, so the current file answers
  straight away. The background build runs without holding any lock (parallel read+parse, then
  per-file results are merged into a fresh `Vault`), then takes the write lock once: it
  re-applies the open editor buffers on top and swaps the vault in. Diagnostics are held back
  until the first full index exists, so nothing flashes as falsely unresolved. Then diagnostics
  are published and semantic tokens refreshed.
- **Requests during the startup index wait for it, up to 5 s** (`INDEX_GRACE`), and then
  answer from the partial vault. Decision: a partial vault gives wrong answers (links show as
  unresolved, completions are missing), and clients like the e2e harness assume the index is
  ready after `initialize`, as on `main`. A 250 ms grace made results depend on machine load.
  Because the full cold index is so fast (0.23 s at 10k notes, 0.84 s at 50k, measured end to end), the
  first complete answer still arrives an order of magnitude sooner than `main`'s synchronous
  `initialize` (5.5 s at 10k notes). Only vaults that take longer than 5 s to index fall back
  to partial answers.
- One read and one parse per file, in parallel. No per-element position rebuilding (the
  LineIndex is built once per file). Allocation stays low: the text is an `Arc<str>` shared by
  the doc, and name keys are computed once per file.
- Reasonable indexers: hash maps keyed on normalized link keys, a BTreeMap for tag prefixes, and
  per-file contribution lists so updates are O(file). Crates are chosen on their merits: `walkdir`
  + `rayon` are enough for discovery and parsing (parallel `read_dir` showed no measured need
  for anything heavier), `nucleo-matcher` for fuzzy matching. No Markdown crates.
- **Warm-start cache: deferred, decided by measurement.** If the cold index of a 10k-note vault
  stays well under a second, an on-disk cache adds invalidation risk (files changing while the
  server is down) for little gain. We revisit only if the benchmarks miss the targets.

Targets (this machine: 32 cores), checked by `bench/`:

| metric | target |
|---|---|
| `initialize` response, any vault size | < 50 ms |
| cold initialize → first hover/completion (complete answer) | = full index time (< 1 s at 10k notes) |
| cold full index, 10k notes × ~200 lines | < 1 s |
| cold full index, 50k notes | < 5 s |
| re-index on edit, typical note / 100k-line note | < 5 ms / < 100 ms |
| completion p95, 10k-note vault | < 50 ms |
| peak RSS | no worse than `main` |

Benchmarks: a generated vault (10k and 50k notes plus a few 100k+ line files) and the e2e vault,
measuring cold initialize → first answer, cold full index, re-index on edit, completion/hover
latency and peak memory, all against `main`.

## Architecture

```
src/
  main.rs            thin: CLI dispatch or start the LSP server
  lib.rs             module tree; exposes api for tests and benches
  config.rs          Settings (ported as-is: same keys/defaults/Obsidian import)
  cli.rs             `daily`, `config` subcommands
  daily.rs           date-directive parsing + daily-note paths (shared by CLI and LSP commands)
  text.rs            LineIndex: byte offset <-> Position (char columns), line access
  model.rs           parser output types (ParsedDoc and friends) -- the parser/index contract
  parse/             one-pass CommonMark-aware scanner producing ParsedDoc
    mod.rs           parse(text, file_stem, &ParseOptions) -> ParsedDoc
    block.rs         line scanner: frontmatter, fenced code (``` and ~~~, indented, in lists and
                     blockquotes, unclosed), ATX headings (1-6 #, container prefixes), link reference
                     definitions (multi-line CommonMark 4.7), footnote definitions
    inline.rs        wikilinks, md links, tags, footnote refs, link refs, block ids, code spans
    frontmatter.rs   YAML aliases/tags with source ranges
  index/             incremental vault index
    mod.rs           Vault: files, path interning, inverted indexes, upsert/remove/rename
    walk.rs          vault discovery (hidden dirs, `logseq`, excluded_folders), parallel build
  query/             semantic layer: link resolution and backlinks, built on index lookups only
    mod.rs           Target, resolve, references_to, unresolved, target_at, refname, preview
  features/          one module per LSP feature; pure functions of (Ctx, params) -> lsp result
    mod.rs           Ctx + re-exports
    completion/      mod.rs (dispatch), link.rs (wiki + md + daily notes), block.rs (unindexed
                     block refs), tag.rs, footnote.rs, callout.rs, matcher.rs (nucleo + sortText)
    hover.rs  definition.rs  references.rs  rename.rs  diagnostics.rs  code_actions.rs
    code_lens.rs  symbols.rs  semantic_tokens.rs  inlay_hints.rs  ui.rs (preview markdown)
  server/            tower-lsp Backend: state, handlers, debounced diagnostics, file watching
    mod.rs           LanguageServer impl, capabilities
    commands.rs      executeCommand: apply_edits, jump, moxide.findReferences, date commands
    uri.rs           file: URI -> path, rejects untitled:/file:// without a file name (#536)
  api.rs             Workspace: in-process facade (open/change/remove + every request)
```

Layering is one-way: `parse` knows nothing about the vault; `index` stores parsed docs and the
inverted indexes; `query` holds the Obsidian linking rules; `features` turn queries into LSP
types; `server` does transport, locking and scheduling only.

## Data model (`model.rs`)

`ParsedDoc` is everything we keep about a file: the text (`Arc<str>`), a `LineIndex`, and
vectors of `Heading`, `BlockId`, `TagDef`, `FootnoteDef`, `LinkRefDef`, `Reference`, plus
`Option<Metadata>` and `code_ranges`. See the doc comments in `src/model.rs`; they are normative.

The reference text keeps `main`'s conventions, because diagnostics counts, unresolved targets,
completion labels and tests all depend on them:

| kind | `text` | `file` | `infile` |
|---|---|---|---|
| WikiFile / MdFile | `file` (url-decoded, no `.md`) | same | None |
| WikiHeading / MdHeading | `file#Heading` | `file` | `Heading` |
| WikiBlock / MdBlock | `file#^id` | `file` | `id` (no `^`) |
| Tag | `#tag/sub` | "" | None |
| Footnote | `^1` | "" | None |
| LinkRef | `label` | "" | None |

A link with an empty file part (`[[#Heading]]`) uses the current file's stem as `file`.

## Index (`index/`)

`Vault` owns `Vec<Option<FileEntry>>` addressed by `FileId(u32)` (slots are reused), with
`HashMap<PathBuf, FileId>`. Each `FileEntry` holds `path`, `rel` (relative path without `.md`,
`/` separators), `key` (lowercased stem), `mtime` (cached at index time), and `Arc<ParsedDoc>`.

Inverted indexes, all updated per file (remove the old contributions, add the new ones):

- `by_key: HashMap<String, Vec<FileId>>`: lowercased stem to files (link `[[name]]` lookup)
- `by_rel: HashMap<String, FileId>`: relative path (lowercased) for path-style links (`a/b`)
- `link_refs: HashMap<String, Vec<RefLoc>>`: lowercased last segment of a link's file part to
  the link references that point there. Backlinks for a file, heading or block are one
  lookup plus a filter.
- `tag_refs: BTreeMap<String, Vec<RefLoc>>`: tag name (no `#`) to tag references. A prefix
  query (`a` matches `a` and `a/b`) is a range scan.
- `ref_text_counts: HashMap<(RefClass, String), u32>`: how many times each reference text is
  used (for "used N times" diagnostics and for unresolved targets).

The derived unresolved-target list is cached and invalidated by a generation counter that
every mutation bumps.

**Incremental updates.** `upsert(path, text)` parses outside the lock (callers can use
`parse` first and then `insert_parsed`), swaps the entry, and patches the indexes in
O(references in the file). `remove` and `rename` do the same. Nothing rebuilds the whole vault
after startup: `didChangeWatchedFiles`, `didCreate`, `didRename` and `didDelete` each touch
only the files they name. A full rebuild happens only at `initialize`.

**Startup.** `walk` collects `.md` paths (skipping hidden dirs, `logseq` and
`excluded_folders` by directory name, but always allowing the root). A rayon pool reads and
parses each file in one task, and then a serial pass builds the indexes. There is no line cap.

## Query (`query/`)

`Target` is owned (ids and strings, no borrows): `File`, `Heading`, `Block`, `Tag`,
`Footnote`, `LinkRefDef` (file id + index into that doc's vec), and `UnresolvedFile`,
`UnresolvedHeading`, `UnresolvedBlock` (text only).

Matching rules (ported exactly from `main`'s `matches_path_or_file`, `Reference::references`
and `Referenceable::matches_reference`):

- File part with `/`: replace `%20` and `\ ` with a space, strip a leading `./` or `/`, then compare
  exactly to the target's relative path. Without `/`: compare case-insensitively to the stem.
- Heading/block: the file matches AND `slug(lower(link infile)) == slug(lower(target text))`, where
  slug replaces spaces with `-`.
- A file's backlinks are every link kind whose file part matches the file (heading and block
  links included). Resolving a file link only returns a File target.
- Tags: a reference resolves to tag targets with exactly the same name. A tag target's
  backlinks are all tag references whose `/`-segments start with the target's segments.
- Footnote: same file and same index. LinkRef: same file and the label matches
  case-insensitively, with whitespace collapsed.
- A link is unresolved when no resolved target matches it. Its unresolved target is built from
  the reference text. Tags, footnotes and link refs are never unresolved.
- `references_to` returns references sorted by file mtime, newest first (as on `main`).
  Hover re-sorts them for display.

## Feature mapping

| `main` | v2 | notes |
|---|---|---|
| completion/* | features/completion/* | same dispatch order: block(md), block(wiki), md link, wiki link, tag, footnote, callout; top 20; `isIncomplete: true` |
| hover.rs + ui.rs | features/hover.rs + ui.rs | backlinks grouped by note, oldest first, hovered link excluded (fix) |
| gotodef.rs | features/definition.rs | |
| references.rs | features/references.rs | |
| rename.rs | features/rename.rs | fixes: md-link display text, md heading links |
| diagnostics.rs | features/diagnostics.rs | per-file index lookups instead of a vault-wide scan |
| codeactions.rs | features/code_actions.rs | dotted names keep their dots (#540) |
| codelens.rs | features/code_lens.rs | |
| symbol.rs | features/symbols.rs | |
| tokens.rs | features/semantic_tokens.rs | |
| main.rs inlay_hint | features/inlay_hints.rs | |
| commands.rs / daily.rs | server/commands.rs + daily.rs | |
| vault/* | parse/* + index/* + query/* | |

## Known `main` bugs fixed by design

- #536 untitled/unnamed buffers panic: `server::uri` rejects them; no `expect`/`unwrap` on paths.
- #540 dotted names: a single helper appends `.md`; we never use `set_extension` on note names.
- #535 wrapped link reference definitions: block scanner follows CommonMark 4.7.
- #487 headings with 7+ `#` are not headings; ATX headings need line start + up to 3 spaces of
  indentation, optionally inside `>`/list containers. The range starts at the `#` run.
- #471 list-item / blockquote / `~~~` / unclosed fences are code: line-by-line fence state machine.
- #480/#490 the 10k-line cap and quadratic indexing: there is no rope, the LineIndex is built
  once per file, and there is no cap.
- completion `sortText`: zero-padded inverted score, so the best match sorts first.
- hover backlinks: grouped by note, oldest first, hovered link excluded.
- `main` heading regex matched `# ` mid-line ("a # b" was a heading); v2 doesn't.
- tag completion excluded tags at the same line/column in *other* files; v2 excludes only the
  current file's tag under the cursor.

## Migration and test strategy

1. Port `main`'s unit tests to the new modules (parser tests become `parse::tests`, and so on).
2. Feature tests run through `api::Workspace` on in-memory vaults.
3. Parity harness (`tests/parity/`): spawn the old `main` binary and the new one over stdio
   against the same vault, send every request type at a grid of positions, and diff the
   normalized JSON. Every difference is either a listed fix or a bug to fix.
4. The e2e suite from `test/e2e-lsp` (copied read-only once it has commits) runs against our binary.
5. Benchmarks on a generated large vault: startup index, re-index on edit, completion, hover.

## Milestones

1. Contract skeleton (this file, model, signatures) - compiles with stubs.
2. Parser + ported parser tests.
3. Index + query + tests.
4. Features + LSP server + CLI.
5. Integration: `cargo test` green, release build.
6. Parity diff + e2e + benchmarks + report (`REWRITE_REPORT.md`).

## Behaviour differences

Every intentional deviation from `main`. The parity harness classifies each old-vs-new
difference against this list (`tests/parity/RESULTS.md`, 0 unexplained). Items marked **(e2e)**
make a non-ignored test in the vendored e2e suite fail; all other e2e tests pass.

**Indexing and parsing**
- No 10,000-line cap per file (#480/#490); huge notes are fully indexed.
- Code: `~~~`, fences in list items/blockquotes and unclosed fences are code (#471); links that
  straddle an inline code span are not references (#269).
- Headings: 1–6 `#` at line start only, text trimmed both ends, empty headings dropped (#487).
- Link reference definitions may wrap lines and labels may contain spaces (#535); `[text][label]`
  resolves through `label`; `[x]` is a link reference only if `x` is defined (main made every
  `[x]`, including `[!note]`, a reference once a file had any definition). Labels normalized per
  CommonMark (case-fold, collapse whitespace).
- Md-link anchors are percent-decoded (`[t](a#Old%20Name)` resolves); md links with a URI scheme
  (`tel:`, `mailto:`) are not references (#413).
- Heading links and block links don't cross-match (#153).
- A tag `#a/b` no longer makes `[[b]]` count as resolved.
- Folder create/delete/rename events are handled (main ignored directory events).

**Completion**
- `sortText` is a zero-padded inverted score, so clients show the best match first.
- 27 callout types instead of the first 20 **(e2e: `callout_completion`,
  `callout_completion_nested`, `callout_completions_false` – they assert the count 20)**.
- Wikilink completion's edit ends at the cursor plus any auto-paired `]]`; main's `cursor + 2`
  swallowed following text and broke at end of file without a newline.
- Tag and block completion exclude the item under the cursor only in the current file (main
  excluded matching positions in every file); tag completion works on lines with non-ASCII text.
- A resolving `./path` link is not also offered as unresolved.

**Hover**
- Backlinks section grouped by note, oldest first, hovered link excluded (same output as Felix's
  `feat/backlinks-oldest-first` branch); previews are byte-identical to main **(e2e: the four
  `navigation::hover_*` tests, `patterns::obsidian_display_text_links`,
  `editing::backlinks_references_and_lens_follow_interactive_edits` – they pin main's flat list)**.
- A wrapped link reference definition previews all its lines.

**Rename and code actions**
- Md-link rename writes `[display](new)` (main: `[|display](new)`), keeps `<...>` destinations,
  and heading rename also rewrites md heading links.
- Tag rename keeps the frontmatter form (`tags: [new]`, no `#`).
- Dotted names keep their dots (#540).
- Create File puts folder-qualified links at their vault path and base-name daily links into the
  nested daily folder (#541 layout).

**Semantic tokens**
- A link wrapping lines gets a token clamped to its first line (main sent a length of ~2^32, #466).

**Server**
- `initialize` returns at once; the vault is indexed in the background with `$/progress`
  ("Indexing vault", only if the client advertises `window.workDoneProgress`). Requests wait up to
  5 s for the first index, diagnostics are published after it.
- Requests after a `didChange`/watched-files notification always see it (both servers had a race;
  v2 queues for the vault lock first).
- `shutdown` replies `null`; the process exits on `exit` (2 s fallback) instead of exiting inside
  the `shutdown` handler.
- An invalid daily-note date format returns an error instead of panicking; untitled buffers are
  rejected instead of panicking (#536).
- File mtimes (backlink order) are cached in the index, but backlink sorting (references, code
  lens, hover) stats each distinct source note at request time like `main` (which stat'ed every
  backlink), so an unreported `touch` is seen; the cached mtime is only the fallback when the
  stat fails (unsaved new buffer; `main` used the epoch / "newest" there).
- Order: within a file, backlinks keep main's reversed order; where main used HashMap order
  (several definitions, workspace symbols, files with equal mtimes) v2 is deterministic.

**Kept as on `main` on purpose** (an ignored known-bug test contradicts a non-ignored one):
folder-qualified wikilink typing (`[[Projects/`), Zettelkasten filename-only block links,
`link_filenames_only` for wikilinks, relative daily labels (#541 completion).

**Ported from `main` #625** (the fixes for its known-bug tests): `./`/`../` links resolve from
the linking note's folder, strictly (#46); a link text is unresolved only when it resolves by
no matching rule (a relative text counts as unresolved if any link with it fails, listed once
where `main` lists it once per folder); "used N times" counts wiki and markdown links
together; Append Heading appends to the resolved note at an empty end-of-file range; file
rename keeps block-link carets; heading / block-id hover previews with backlinks;
`tags_in_codeblocks` also governs tag uses; `partial = N` keeps N chars; `didClose` falls
back to the file on disk (or drops the note); `max_indexed_lines`; code lenses over 500
locations omit them (with `kind`) and `moxide.referenceLocations` resolves them.
