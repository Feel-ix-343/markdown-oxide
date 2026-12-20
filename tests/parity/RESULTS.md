# Parity results (final triage, 2026-12-20)

`main` (`target-harness/old-target/release/markdown-oxide`) vs v2 (`target-release/release/markdown-oxide`,
branch `rewrite/v2` with the fixes below), over the parity sample vault and the e2e `study` and
`patterns` vaults. Outputs: `target-harness/parity-final/{sample,study,patterns}/` (`summary.md`
raw, `summary-accepted.md` after `--accept-intentional`, `triage.md` / `triage.json` cause per
request). Reproduce:

```bash
OLD=target-harness/old-target/release/markdown-oxide NEW=target-release/release/markdown-oxide
python3 tests/parity/diff.py --old $OLD --new $NEW --vault target-harness/vault-sample \
    --out target-harness/parity-final/sample --accept-intentional
python3 tests/parity/triage.py --out target-harness/parity-final/sample --vault target-harness/vault-sample
# same for --vault tests/e2e/vaults/study and tests/e2e/vaults/patterns
```

First run (before this pass and several earlier fixes): sample vault 4,117 / 11,252 requests
differed (`target-harness/parity-v2-1`). Final: **0 unexplained differences** in all three vaults;
every remaining difference is an intentional fix, a `main` bug fixed, or accepted ordering.

## What `--accept-intentional` normalizes (and nothing else)

- hover contents and completion `documentation`: everything from `# Backlinks` on (backlinks are
  grouped by note, oldest first, hovered link excluded; previews are still compared exactly);
- completion: `sortText` dropped (v2: zero-padded inverted score), items compared as a set, the
  tie class at the top-20 cut collapsed per side, the 7 callout types past `main`'s 20 dropped;
  labels present on one side only are reported;
- references / codeLens locations / rename `documentChanges`: inside a run of files with the
  same mtime, files are put in URI order (`main` used HashMap order there; the e2e vaults in this
  worktree have identical mtimes). Order across different mtimes and inside a file is compared.

"order/tie-only" below = differences that vanish when the list is sorted; after the mtime-run
normalization the only ones left are `definition` (several targets in `main`'s HashMap order)
and `workspace/symbol` (rayon order); old-vs-old shows the same.

## Counts per request type (final binary)

### sample

| request | compared | differing (raw) | differing (--accept-intentional) | order/tie-only (accepted) |
|---|---:|---:|---:|---:|
| diagnostics | 66 | 11 | 11 | 0 |
| initialize | 1 | 0 | 0 | 0 |
| textDocument/codeAction | 1819 | 17 | 17 | 0 |
| textDocument/codeLens | 65 | 41 | 41 | 0 |
| textDocument/completion | 1787 | 1505 | 909 | 0 |
| textDocument/definition | 1819 | 46 | 46 | 193 |
| textDocument/documentSymbol | 65 | 1 | 1 | 0 |
| textDocument/hover | 1853 | 1137 | 35 | 0 |
| textDocument/inlayHint | 65 | 0 | 0 | 0 |
| textDocument/references | 1819 | 150 | 150 | 0 |
| textDocument/rename | 1819 | 1336 | 1336 | 0 |
| textDocument/semanticTokens/full | 65 | 41 | 41 | 0 |
| workspace/symbol | 9 | 3 | 3 | 4 |
| **total** | 11252 | 4288 | 2590 | 197 |

### study

| request | compared | differing (raw) | differing (--accept-intentional) | order/tie-only (accepted) |
|---|---:|---:|---:|---:|
| diagnostics | 209 | 1 | 1 | 0 |
| initialize | 1 | 0 | 0 | 0 |
| textDocument/codeAction | 5875 | 1 | 1 | 0 |
| textDocument/codeLens | 208 | 206 | 22 | 0 |
| textDocument/completion | 3925 | 1942 | 1283 | 0 |
| textDocument/definition | 5875 | 24 | 24 | 562 |
| textDocument/documentSymbol | 208 | 2 | 2 | 0 |
| textDocument/hover | 5909 | 3135 | 5 | 0 |
| textDocument/inlayHint | 208 | 0 | 0 | 0 |
| textDocument/references | 5875 | 140 | 140 | 0 |
| textDocument/rename | 5875 | 2026 | 2026 | 0 |
| textDocument/semanticTokens/full | 208 | 2 | 2 | 0 |
| workspace/symbol | 9 | 3 | 3 | 4 |
| **total** | 34385 | 7482 | 3509 | 566 |

### patterns

| request | compared | differing (raw) | differing (--accept-intentional) | order/tie-only (accepted) |
|---|---:|---:|---:|---:|
| diagnostics | 53 | 5 | 5 | 0 |
| initialize | 1 | 0 | 0 | 0 |
| textDocument/codeAction | 582 | 19 | 19 | 0 |
| textDocument/codeLens | 52 | 12 | 4 | 0 |
| textDocument/completion | 490 | 166 | 72 | 0 |
| textDocument/definition | 582 | 38 | 38 | 0 |
| textDocument/documentSymbol | 52 | 3 | 3 | 0 |
| textDocument/hover | 616 | 280 | 32 | 0 |
| textDocument/inlayHint | 52 | 0 | 0 | 0 |
| textDocument/references | 582 | 118 | 118 | 0 |
| textDocument/rename | 582 | 102 | 102 | 0 |
| textDocument/semanticTokens/full | 52 | 7 | 7 | 0 |
| workspace/symbol | 9 | 4 | 4 | 0 |
| **total** | 3705 | 754 | 404 | 0 |

## Every remaining difference pattern

Rows are cause combinations as assigned by `triage.py` (each cause is checked against the vault
text at the probe position and at each differing location/item/edit). Counts are requests.

| causes | sample | study | patterns | requests (by type) | example | classification |
|---|---:|---:|---:|---|---|---|
| MD_RENAME_DISPLAY | 587 | 1243 | 52 | rename 1882 | `sample: textDocument/rename 2-Category.md 0:0 (start)` | intentional fix |
| WIKI_EDIT_END | 790 | 940 | 45 | completion 1775 | `sample: textDocument/completion 2-Category.md 10:32 (after [[)` | intentional fix |
| ANGLE_KEPT+MD_RENAME_DISPLAY | 538 | 359 | 27 | rename 924 | `sample: textDocument/rename Abelian Category.md 10:26 (linkref)` | intentional fix |
| FM_TAG_FORM | 179 | 354 | 2 | rename 535 | `sample: textDocument/rename 2-Category.md 17:15 (tag)` | intentional fix |
| TAGPOS | 14 | 300 | 0 | completion 314 | `sample: textDocument/completion misc/Café Kategorie.md 6:10 (inside #tag)` | intentional fix |
| CAP10K | 0 | 211 | 41 | references 111, completion 36, rename 32, definition 31, codeLens 22, hover 12, codeAction 4, semanticTokens/full 2, documentSymbol 1, diagnostics 1 | `study: textDocument/codeLens 2025-01-08.md` | main bug fixed |
| CODE471 | 126 | 55 | 46 | references 81, completion 36, definition 34, codeAction 25, hover 25, diagnostics 14, rename 6, semanticTokens/full 3, codeLens 1, workspace/symbol 1, documentSymbol 1 | `sample: diagnostics Category.md` | intentional fix |
| DUP_PHANTOM | 103 | 0 | 59 | references 162 | `sample: textDocument/references 2-Category.md 10:31 (wikilink)` | main bug fixed |
| LINKREF535 | 113 | 0 | 23 | codeLens 32, references 28, semanticTokens/full 25, definition 23, hover 23, rename 5 | `sample: textDocument/codeLens 2-Category.md` | intentional fix |
| H487 | 69 | 0 | 14 | completion 72, documentSymbol 3, rename 3, workspace/symbol 3, references 2 | `sample: textDocument/completion 2-Category.md 14:23 (inside [[)` | intentional fix |
| MD_HEADING_RENAME | 21 | 0 | 12 | rename 33 | `sample: textDocument/rename Abelian Category.md 4:1 (heading)` | intentional fix |
| H153 | 0 | 0 | 23 | references 12, definition 8, hover 2, codeLens 1 | `patterns: textDocument/codeLens Block id equals heading.md` | intentional fix |
| CODE471+LINKREF535 | 20 | 0 | 0 | codeLens 11, semanticTokens/full 9 | `sample: textDocument/codeLens Category.md` | intentional fix |
| CODE471+MD_RENAME_DISPLAY | 0 | 20 | 0 | rename 20 | `study: textDocument/rename Monad.md 0:0 (start)` | intentional fix |
| CAP10K+FM_TAG_FORM | 0 | 19 | 0 | rename 19 | `study: textDocument/rename 2025-01-08.md 18:46 (tag)` | intentional fix / main bug fixed |
| CODESPAN | 0 | 0 | 18 | codeAction 4, definition 4, hover 4, references 4, diagnostics 1, semanticTokens/full 1 | `patterns: diagnostics Inline code with brackets.md` | intentional fix |
| URI_SCHEME | 0 | 0 | 16 | definition 4, hover 4, references 4, completion 2, diagnostics 1, semanticTokens/full 1 | `patterns: diagnostics Tel and mailto links.md` | intentional fix |
| PHANTOM_PATH | 1 | 0 | 8 | completion 9 | `sample: textDocument/completion misc/Café Kategorie.md 2:54 (after ]()` | main bug fixed |
| CODE471+TIE_CUT | 7 | 1 | 0 | completion 8 | `sample: textDocument/completion Category.md 37:2 (after [[)` | accepted ordering / intentional fix |
| CODE471+H487 | 2 | 3 | 2 | completion 4, workspace/symbol 2, documentSymbol 1 | `sample: textDocument/completion Edge Cases.md 24:34 (inside [[)` | intentional fix |
| MULTILINE466 | 0 | 0 | 7 | definition 2, hover 2, references 2, semanticTokens/full 1 | `patterns: textDocument/definition Wrapped link in parentheses.md 5:11 (tag)` | main bug fixed |
| LINKREF535+LINKREF_UNDEF | 6 | 0 | 0 | semanticTokens/full 6 | `sample: textDocument/semanticTokens/full Cartesian Closed Category.md` | intentional fix / main bug fixed |
| CODE471+MD_HEADING_RENAME | 5 | 0 | 0 | rename 5 | `sample: textDocument/rename Colimit.md 28:23 (tag)` | intentional fix |
| DOTTED540 | 1 | 0 | 3 | codeAction 4 | `sample: textDocument/codeAction Edge Cases.md 24:54 (wikilink)` | intentional fix |
| LINKREF_UNDEF | 4 | 0 | 0 | definition 2, references 2 | `sample: textDocument/definition Cartesian Closed Category.md 24:5 (linkref)` | main bug fixed |
| H487+TIE_CUT+URI_SCHEME | 0 | 0 | 3 | completion 3 | `patterns: textDocument/completion Dotted file names.md 3:18 (inside [[)` | accepted ordering / intentional fix |
| CODE471+LINKREF535+LINKREF_UNDEF | 2 | 0 | 0 | semanticTokens/full 2 | `sample: textDocument/semanticTokens/full Category.md` | intentional fix / main bug fixed |
| CODE471+H487+LINKREF535 | 1 | 0 | 1 | workspace/symbol 2 | `sample: workspace/symbol ''` | intentional fix |
| MAIN_RACE | 0 | 2 | 0 | completion 2 | `study: textDocument/completion [edit] Functor.md +'[[Functor#Def'` | main bug fixed |
| CAP10K+CODE471+H487 | 0 | 2 | 0 | workspace/symbol 2 | `study: workspace/symbol '#'` | intentional fix / main bug fixed |
| PHANTOM_PATH+TIE_CUT | 1 | 0 | 0 | completion 1 | `sample: textDocument/completion [edit] Functor.md +'[[Caf'` | accepted ordering / main bug fixed |
| H487+PHANTOM_PATH | 0 | 0 | 1 | completion 1 | `patterns: textDocument/completion Tel and mailto links.md 3:25 (inside ]()` | intentional fix / main bug fixed |
| UNICODE_COLS | 0 | 0 | 1 | completion 1 | `patterns: textDocument/completion Unicode tags.md 4:24 (after #)` | main bug fixed |

### Causes

| cause | classification | root cause |
|---|---|---|
| ANGLE_KEPT | intentional fix | rename keeps `<...>` md-link destinations |
| CAP10K | main bug fixed | #480/#490: main indexed only the first 10,000 lines of a file; v2 has no cap |
| CODE471 | intentional fix | #471: `~~~` fences, fences in list items / blockquotes and unclosed fences are code; links/tags/headings inside are not indexed (main only knew top-level ``` fences) |
| CODESPAN | intentional fix | #269: links straddling a code span are not references |
| DOTTED540 | intentional fix | #540: dotted names keep their dots (Create File, rename) |
| DUP_PHANTOM | main bug fixed | main listed the same location twice: a link whose text is not one of main's exact refname strings although it resolves (heading in another case or slug form, e.g. `[x](Note.md#definition)` for `# Definition`) also created a phantom unresolved target, and every link to the real target matched both |
| FM_TAG_FORM | intentional fix | tag rename keeps the frontmatter form (`tags: [new]`, no `#`) |
| H153 | intentional fix | #153: heading links and block links don't cross-match (`[[#x]]` vs `^x`) |
| H487 | intentional fix | #487: ATX headings are 1-6 `#` at line start (<= 3 spaces, optional `>`/list container); 7+ hashes, 4-space indent and mid-line `#` are not headings |
| LINKREF535 | intentional fix | #535 / CommonMark 4.7: link reference definitions may wrap lines and labels may contain spaces; `[text][label]` resolves through `label` |
| LINKREF_UNDEF | main bug fixed | main made every `[x]` a link reference once a file had any definition (e.g. the `[!note]` callout marker); v2 only for labels that have a definition |
| MAIN_RACE | main bug fixed | main's didChange logged before taking the vault lock, so under load a request sent right after it could answer from the previous text (here: the cursor lies past the end of the previous scenario's line -> null). v2 had the same race and now queues for the lock first (fixed in this pass) |
| MD_HEADING_RENAME | intentional fix | heading rename also renames md heading links `[x](Note.md#heading)` |
| MD_RENAME_DISPLAY | intentional fix | md-link rename writes `[display](new)`, not `[\|display](new)` |
| MULTILINE466 | main bug fixed | #466: a link wrapping lines has a proper multi-line range: the semantic token is clamped (main sent length 2^32-11) and the cursor on its second line finds it |
| PHANTOM_PATH | main bug fixed | a path link written `./dir/Note` that resolves is not also offered as an unresolved completion (main compared raw text) |
| TAGPOS | intentional fix | tag completion excludes only the tag under the cursor in the current file (main excluded tags at the same line/column in every file) |
| TIE_CUT | accepted ordering | completion top-20 cut: when one side has >= 20 items its tie class at the cut is collapsed; a count change elsewhere in the list (another cause) moves the cut |
| UNICODE_COLS | main bug fixed | main's tag completer matched its regex on byte offsets but compared char columns, so on a line with non-ASCII text before the cursor it found no tag |
| URI_SCHEME | intentional fix | md links with a URI scheme (`tel:`, `mailto:`) are not references |
| WIKI_EDIT_END | intentional fix | wikilink completion edit ends at the cursor instead of swallowing the next characters |

Notes on combined rows: `TIE_CUT` only appears together with another cause (a candidate removed or
added by that cause moves `main`'s top-20 cut, so other items cross it). `CAP10K+FM_TAG_FORM` etc.
are requests where both apply (e.g. a tag rename touching a frontmatter tag and a tag past line
10,000).

## Fixed in this pass (v2 bugs found by the diff)

| bug | symptom in the diff | fix |
|---|---|---|
| didChange race | edit scenarios answered from the *previous* text (completion after `[[` = null, results shifted by one scenario: 21 completions on the sample vault) | `server/mod.rs` `update_document`: queue for the vault write lock as the first `.await` (tokio RwLock is FIFO), then log/parse/insert under it; didOpen's "Added file" log moved inside |
| backlink order inside a file | 761 references + codeLens/rename lists in a different order on the sample vault | `query::sort_newest_first`: within one file, reverse reference order (`main` stable-sorted by mtime then reversed the whole list) |
| full reference links `[text][label]` | `[2-Category ref][2-category]` not a reference (semantic tokens, references, hover of every topic note) | `parse/inline.rs` `link_refs`: when `[text]` is not a defined label, the following `[label]` is the reference (`main` matched it because its labels can't contain spaces) |
| wrapped link ref def preview | hover on `[the book][mac lane]` showed only `[mac lane]:` | `query::preview`: a link reference definition previews all its lines |
| phantom unresolved heading under the cursor | `[x](Note.md#definition)` (heading `# Definition`) offered `Note#definition` as a completion while typing it | `query::unresolved_target_of_link` + `completion/link.rs`: exclude the unresolved target `main` associated with the link under the cursor, also when the link resolves but its text isn't one of `main`'s refname strings |

Tests: `cargo test --lib` 223 passed (new `parse_full_reference_link_label`; four query tests
updated to the reversed within-file order). e2e (`cargo test --test 'e2e_*' -- --include-ignored`):
208/224, exactly the 16 expected failures.
