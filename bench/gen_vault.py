#!/usr/bin/env python3
"""Deterministic vault generator for the markdown-oxide parity harness and benchmarks.

    gen_vault.py sample OUT                 # ~60-note parity vault (category theory + daily notes)
    gen_vault.py large OUT --notes 10000    # performance vault (scale-parameterized)
            [--avg-lines 200] [--huge 3] [--huge-lines 100000] [--seed 1] [--jobs N]

Same arguments -> byte-identical files and identical mtimes (mtimes are set explicitly, so
"newest first" orderings such as references are deterministic across copies made with
shutil.copy2). OUT must not exist or must be empty (use --force to wipe it).

Stdlib only.
"""

from __future__ import annotations

import argparse
import os
import random
import shutil
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

MTIME_BASE = 1_700_000_000  # 2023-11-14; each file gets MTIME_BASE + index * 60


def _write(root: Path, rel: str, text: str, idx: int) -> None:
    p = root / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    with open(p, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    t = MTIME_BASE + idx * 60
    os.utime(p, (t, t))


def _prepare(out: Path, force: bool) -> None:
    if out.exists() and any(out.iterdir()):
        if not force:
            sys.exit(f"{out} is not empty (use --force)")
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)


# ---------------------------------------------------------------------------
# Sample parity vault
# ---------------------------------------------------------------------------

TOPICS = [
    "Category", "Functor", "Natural Transformation", "Adjunction", "Monad", "Yoneda Lemma",
    "Limit", "Colimit", "Product", "Coproduct", "Pullback", "Pushout", "Equalizer",
    "Initial Object", "Terminal Object", "Monoidal Category", "Topos", "Presheaf", "Sheaf",
    "Kan Extension", "Representable Functor", "Comma Category", "Slice Category",
    "Abelian Category", "Exact Sequence", "Monoid", "Opposite Category", "Isomorphism",
    "Epimorphism", "Monomorphism", "Cartesian Closed Category", "Lambda Calculus",
    "Enriched Category", "2-Category", "Fibration", "Operad", "String Diagrams",
    "Duality", "Galois Connection", "Free Object",
]
# Notes in subfolders (path-style links exercise by_rel lookups).
FOLDER_NOTES = {
    "people/Saunders Mac Lane": "Saunders Mac Lane",
    "people/Samuel Eilenberg": "Samuel Eilenberg",
    "people/Alexander Grothendieck": "Alexander Grothendieck",
    "projects/v2.0 Release": "v2.0 Release",
    "projects/notes.v1.2": "notes.v1.2",
    "misc/Café Kategorie": "Café Kategorie",
    "misc/Über Funktoren": "Über Funktoren",
}
TAGS = ["math", "math/algebra", "math/algebra/homological", "math/logic", "category-theory",
        "todo", "reading/book", "reading/paper", "idea", "ct/limits", "ct/limits/finite"]
DAILY = [f"2024-03-{d:02d}" for d in range(1, 15)]


def slug(name: str) -> str:
    return "".join(c.lower() if c.isalnum() else "-" for c in name).strip("-")


def bid(name: str) -> str:
    """Block id for a topic's definition paragraph. Most are \\w-only (main's block regex is
    `\\^\\w+`); every third one is hyphenated, which main truncates at the first '-'."""
    i = TOPICS.index(name) if name in TOPICS else 0
    if i % 3 == 2:
        return slug(name)[:20].strip("-") + "-def"
    return "".join(c for c in slug(name) if c.isalnum())[:16] + "def"


def md_target(name: str) -> str:
    return name.replace(" ", "%20") + ".md"


def topic_note(i: int, name: str, rng: random.Random) -> str:
    others = [t for t in TOPICS if t != name]
    picks = rng.sample(others, 8)
    L: list[str] = []
    if i % 3 == 0:
        L += ["---", f"aliases: [{name} (CT), {name}s]", f"tags: [{rng.choice(TAGS)}, {rng.choice(TAGS)}]", "---"]
    elif i % 3 == 1:
        L += ["---", "tags:", f"  - {rng.choice(TAGS)}", f"  - {rng.choice(TAGS)}", "aliases:", f"  - The {name}", "---"]
    L += [f"# {name}", ""]
    L += [f"A **{name.lower()}** relates to [[{picks[0]}]] and [[{picks[1]}|{picks[1].lower()}s]]; "
          f"see also [{picks[2]}]({md_target(picks[2])}) and #{rng.choice(TAGS)}.", ""]
    L += ["## Definition", "",
          f"The {name} is defined via [[{picks[3]}#Definition]] and [[{picks[4]}#^{bid(picks[4])}]]. "
          f"It satisfies a universal property.[^1] ^{bid(name)}", ""]
    L += ["### Examples", "",
          f"- In **Set**, see [[{picks[5]}#Examples]] and [the dual]({md_target(picks[6])}#definition).",
          f"- A link with angle brackets: [{picks[7]}](<{picks[7]}.md>).",
          f"- Unresolved: [[Missing {name}]] and [[{picks[0]}#No Such Heading]] and [[{picks[1]}#^nosuchblock]].",
          f"- Tag in list #ct/limits/finite and nested #math/algebra/homological.",
          f"- Item with block id ^ex{i}", ""]
    L += ["#### Details", "", f"See [{name} ref][{slug(name)}] and [the book][mac lane]. ^detail-{i}", ""]
    if i % 4 == 0:
        L += [f"![[{picks[2]}#^{bid(picks[2])}]]", ""]
    if i % 5 == 0:
        L += ["> [!note] Remember", f"> The {name} is unique up to [[Isomorphism|unique iso]].", ">", "> More text #idea", ""]
    if i % 6 == 0:
        L += ["```haskell", f"-- [[Not A Link]] #not-a-tag", "fmap :: (a -> b) -> f a -> f b", "```", ""]
    if i % 7 == 0:
        L += ["~~~", "[[Also Not A Link]] #nottag", "~~~", ""]
    if i % 8 == 0:
        L += ["- list with code:", "  ```", "  [[Inside List Fence]] #listfence", "  ```", ""]
    L += ["## Related", ""]
    L += [f"- [[{p}]]" for p in rng.sample(others, 3)]
    L += [f"- [[people/Saunders Mac Lane]] wrote about it on [[{rng.choice(DAILY)}]].", ""]
    L += [f"[^1]: Footnote for {name}, compare [[{picks[3]}]].", ""]
    L += [f"[{slug(name)}]: https://ncatlab.org/nlab/show/{slug(name)}", ""]
    L += ["[mac lane]:", "  https://example.org/cwm", '  "Categories for the Working Mathematician"', ""]
    return "\n".join(L)


def daily_note(i: int, day: str, rng: random.Random) -> str:
    L = [f"# {day}", "", "## Log", ""]
    for t in rng.sample(TOPICS, 3):
        L.append(f"- Read about [[{t}]] #reading/book")
    if i > 0:
        L.append(f"- Yesterday: [[{DAILY[i - 1]}]]")
    if i + 1 < len(DAILY):
        L.append(f"- Tomorrow: [[{DAILY[i + 1]}]]")
    L.append(f"- Today's date as md link: [{day}]({day}.md)")
    L += ["", "## Tasks", "", "- [ ] review [[Yoneda Lemma#Definition]] #todo",
          f"- [x] write [[Daily Summary {day}]] ^task{i}", ""]
    if i % 3 == 0:
        L += [f"Quote: ![[Functor#^{bid('Functor')}]]", ""]
    return "\n".join(L)


EDGE_CASES = """---
tags: [edge, edge/cases]
aliases: [Edges]
---
# Edge Cases

####### Seven hashes is not a heading

####### Not a heading either #tag-after-seven

   ### Indented heading (3 spaces)

    #### Four spaces is code, not a heading

a # b is not a heading

> ## Heading in a blockquote

- ## Heading in a list item

## Heading with [[Functor]] link and #tag

Unicode: [[Café Kategorie]] and [[Über Funktoren]] and naïve text 日本語 #日本 #émoji-tag.

Dotted: [[v2.0 Release]] and [[notes.v1.2]] and [[v3.0 Plan]] (unresolved, dotted).

Path links: [[people/Samuel Eilenberg]] [[projects/v2.0 Release]] [md](people/Alexander%20Grothendieck.md) [md2](./misc/Caf%C3%A9%20Kategorie.md).

Empty-file links: [[#Edge Cases]] [[#^edge-block]] [self](#heading-with-functor-link-and-tag).

Code span: `[[Not A Link]]` and `#notatag` and real [[Monad]].

Footnotes[^a] and[^long-note] and an undefined one[^missing].

[^a]: First footnote.
[^long-note]: A longer
    footnote continued.

Link refs: [one][Ref One], [two][], [Ref Three], [unknown][nope].

[Ref One]: https://example.org/one
[two]:
  https://example.org/two
[Ref Three]: <https://example.org/three>
  'with title'

This paragraph has a block id. ^edge-block

Embed: ![[Topos#^topos-def]] and ![[Monad]] and ![[Edge Cases#^edge-block]].

- [ ] task with #todo and [[Limit#Definition]]
  - nested [[Colimit]]
    - deeper #ct/limits

```
fenced [[No Link]] #notag
```

~~~python
tilde fence [[No Link]] #notag
~~~

1. ordered item
   ```
   [[List Fence Link]] #listfencetag
   ```

> ```
> [[Quote Fence Link]]
> ```

Trailing [[Functor
Broken link above. [[]] empty. [](nothing.md) [x]() #

```
unclosed fence until EOF [[Never Indexed]] #never
"""


def gen_sample(out: Path, seed: int) -> int:
    rng = random.Random(seed)
    files: list[tuple[str, str]] = []
    for i, t in enumerate(TOPICS):
        files.append((t + ".md", topic_note(i, t, rng)))
    for i, d in enumerate(DAILY):
        files.append((d + ".md", daily_note(i, d, rng)))
    for j, (rel, name) in enumerate(FOLDER_NOTES.items()):
        others = rng.sample(TOPICS, 3)
        text = (f"# {name}\n\nAbout [[{others[0]}]], [[{others[1]}#Definition]] and "
                f"[link]({md_target(others[2])}).\n\nBlock ^{slug(name)[:12].strip('-')}-b\n\n"
                f"Tagged #people #{rng.choice(TAGS)}\n")
        files.append((rel + ".md", text))
    files.append(("Edge Cases.md", EDGE_CASES))
    files.append(("Empty.md", ""))
    files.append(("No Headings.md", "Just a line with [[Functor]] and #idea.\nSecond line ^nh-1\n"))
    files.append(("Index.md", "# Index\n\n" + "\n".join(f"- [[{t}]]" for t in TOPICS) + "\n"))
    # Hidden dir and non-md files must be ignored by both servers.
    files.append((".hidden/Secret.md", "# Secret\n[[Functor]]\n"))
    files.append(("assets/readme.txt", "not markdown [[Functor]]\n"))
    for idx, (rel, text) in enumerate(files):
        _write(out, rel, text, idx)
    return len(files)


# ---------------------------------------------------------------------------
# Large performance vault
# ---------------------------------------------------------------------------

WORDS = ("alpha beta gamma delta epsilon zeta theta kappa lambda sigma omega functor monad "
         "sheaf limit colimit arrow object morphism topos fiber bundle group ring field module "
         "vector space map kernel image").split()
FOLDERS = [f"area{n:02d}" for n in range(40)]


def large_name(i: int) -> str:
    r = random.Random(i * 7919 + 13)
    return f"{r.choice(WORDS).capitalize()} {r.choice(WORDS)} {i}"


def large_rel(i: int) -> str:
    return f"{FOLDERS[i % len(FOLDERS)]}/{large_name(i)}"


def large_note(i: int, n_notes: int, lines: int, seed: int) -> str:
    r = random.Random(seed * 1_000_003 + i)
    name = large_name(i)
    L: list[str] = []
    if i % 4 == 0:
        L += ["---", f"tags: [{r.choice(WORDS)}, area/{i % 40}]", f"aliases: [{name} alias]", "---"]
    L += [f"# {name}", ""]
    sec = 0
    while len(L) < lines:
        k = r.random()
        if k < 0.06:
            sec += 1
            L += ["", f"{'#' * r.randint(2, 4)} Section {sec} {r.choice(WORDS)}", ""]
        elif k < 0.35:
            t = r.randrange(n_notes)
            kind = r.random()
            if kind < 0.5:
                link = f"[[{large_name(t)}]]"
            elif kind < 0.65:
                link = f"[[{large_name(t)}#Section 1 {WORDS[t % len(WORDS)]}]]"
            elif kind < 0.75:
                link = f"[[{large_name(t)}#^b{t}s1]]"
            elif kind < 0.9:
                link = f"[{large_name(t)}]({large_name(t).replace(' ', '%20')}.md)"
            else:
                link = f"[[Unresolved {r.choice(WORDS)} {t % 500}]]"
            L.append(f"{r.choice(WORDS)} {r.choice(WORDS)} {link} {r.choice(WORDS)} #{r.choice(WORDS)}/{r.choice(WORDS)}")
        elif k < 0.40:
            L.append(f"Paragraph with block id {r.choice(WORDS)}. ^b{i}s{sec}")
        elif k < 0.42:
            L += ["```", f"code {r.choice(WORDS)} [[not a link]]", "```"]
        elif k < 0.43:
            L.append(f"Footnote ref[^{sec}] here.")
            L.append(f"[^{sec}]: note {r.choice(WORDS)}")
        else:
            L.append(" ".join(r.choice(WORDS) for _ in range(r.randint(6, 14))))
    return "\n".join(L[:lines]) + "\n"


def _gen_chunk(args) -> int:
    out, lo, hi, n_notes, avg, seed = args
    root = Path(out)
    for i in range(lo, hi):
        r = random.Random(seed * 31 + i)
        lines = max(10, int(r.triangular(avg * 0.25, avg * 2.5, avg * 0.6)))
        _write(root, large_rel(i) + ".md", large_note(i, n_notes, lines, seed), i)
    return hi - lo


def gen_large(out: Path, notes: int, avg: int, huge: int, huge_lines: int, seed: int, jobs: int) -> int:
    step = 250
    chunks = [(str(out), lo, min(lo + step, notes), notes, avg, seed) for lo in range(0, notes, step)]
    with ProcessPoolExecutor(max_workers=jobs) as ex:
        total = sum(ex.map(_gen_chunk, chunks))
    # A few huge notes: half "huge_lines", others 20k lines (main's 10k cap applies to both).
    for h in range(huge):
        lines = huge_lines if h % 2 == 0 else 20_000
        i = notes + h
        _write(out, f"huge/Huge note {h}.md", large_note(i, notes, lines, seed), i)
        total += 1
    # A hub note that links to the huge notes and some regular notes.
    hub = ["# Hub", ""] + [f"- [[Huge note {h}]]" for h in range(huge)] + \
          [f"- [[{large_name(t)}]]" for t in range(0, notes, max(1, notes // 200))]
    _write(out, "Hub.md", "\n".join(hub) + "\n", notes + huge)
    return total + 1


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("kind", choices=["sample", "large"])
    ap.add_argument("out", type=Path)
    ap.add_argument("--notes", type=int, default=10_000)
    ap.add_argument("--avg-lines", type=int, default=200)
    ap.add_argument("--huge", type=int, default=3, help="number of huge notes (alternating huge-lines / 20k)")
    ap.add_argument("--huge-lines", type=int, default=100_000)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    ap.add_argument("--force", action="store_true")
    a = ap.parse_args()
    _prepare(a.out, a.force)
    if a.kind == "sample":
        n = gen_sample(a.out, a.seed)
    else:
        n = gen_large(a.out, a.notes, a.avg_lines, a.huge, a.huge_lines, a.seed, a.jobs)
    print(f"wrote {n} files to {a.out}")


if __name__ == "__main__":
    main()
