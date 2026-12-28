#!/usr/bin/env python3
"""Deterministic generator for the `patterns` e2e fixture vault.

Writes `tests/e2e/vaults/patterns/`: one small note (or a small group) per
usage pattern that users reported upstream (Feel-ix-343/markdown-oxide
issues), a few target notes the patterns link to, and a map of content
(`Patterns MOC.md`) linking to every pattern note. Each pattern note starts
with a line citing the issue number(s); the content is synthetic (cooking,
gardening, astronomy).

The tests in `tests/e2e/patterns.rs` make exact assertions against these
files. There is no randomness and no dependency outside the standard library:
re-running the script reproduces the committed tree byte for byte.

Usage: python3 tests/e2e/generate_patterns.py
"""

from __future__ import annotations

import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent / "vaults" / "patterns"

FENCE = "```"

NOTES: dict[str, str] = {}

# Pattern notes listed in the MOC, in MOC order: (file stem, issue numbers).
PATTERNS: list[tuple[str, str]] = []


def pattern(name: str, issues: str, body: str, frontmatter: str = "") -> None:
    """A pattern note: optional frontmatter, then the citation line, then body."""
    cite = f"Upstream: {issues}.\n"
    NOTES[name] = frontmatter + cite + body
    PATTERNS.append((name, issues))


# ---------------------------------------------------------------------------
# Target notes
# ---------------------------------------------------------------------------

NOTES["Basil"] = """Target note for the pattern notes.

# Basil

Sweet, peppery leaves; pinch the tips often.

## Harvest time

Harvest in the morning, just before the plant flowers.

## Pinching

Pinch just above a pair of leaves.
"""

NOTES["Sweet basil"] = """Target note whose file name contains a space.

# Sweet basil

A milder basil for pesto.

## Pinching

Pinch weekly once the plant has six leaves.
"""

NOTES["Tomato seedlings"] = """Target note whose file name contains a space.

# Tomato seedlings

Pot on when the first true leaves appear.
"""

NOTES["Sourdough starter"] = """Target note for the code pattern notes.

# Sourdough starter

Feed once a day with equal weights of flour and water.
"""

NOTES["Orion nebula"] = """Target note for the long-file pattern notes.

# Orion nebula

A bright nebula below the belt of Orion.
"""

NOTES["Garden/Raised beds"] = """Target note in a folder, with a space in its name.

# Raised beds

Top up with compost every spring.
"""

NOTES["moon.phases.table"] = """Target note whose file name contains dots.

# Moon phases

New, first quarter, full, last quarter.
"""

NOTES["Recipe v1.2 notes"] = """Target note whose file name contains a dot and spaces.

# Recipe v1.2 notes

Less salt than version 1.1.
"""

NOTES["TECH.51.03-Orbit planner"] = """Target note with a Johnny Decimal style dotted id.

# Orbit planner

Plan the next viewing window.
"""

for i in range(1, 6):
    NOTES[f"Seeds/Seed tray {i}"] = f"""Target note for the long checklist.

# Seed tray {i}

Tray {i} of the spring sowing.
"""

# ---------------------------------------------------------------------------
# Code blocks and links in code
# ---------------------------------------------------------------------------

pattern(
    "Code in list items",
    "#471",
    f"""
# Code in list items

1. Prepare the brine.

   {FENCE}toml
   [[brine_settings]]
   salt = "3%"
   {FENCE}

2. Pack the jar, then read [[Sourdough starter]].
""",
)

pattern(
    "Tilde code fences",
    "#471 (tilde fences)",
    """
# Tilde code fences

~~~toml
# jar settings, not a heading
[[jar_settings]]
size = "1l"
~~~

## After the fence

Back to prose with [[Sourdough starter]].
""",
)

pattern(
    "Fenced code blocks",
    "#251",
    f"""
# Fenced code blocks

{FENCE}toml
[[cellar_settings]]
temperature = 12
{FENCE}

Back to prose with [[Sourdough starter]].
""",
)

pattern(
    "Inline code with brackets",
    "#269",
    """
* Do not use the square bracket `[[` and `]]` markers in a recipe title.
* Real link after the code: [[Sourdough starter]].
""",
)

pattern(
    "Inline code links",
    "#251",
    """
* Write a wikilink as `[[Feeding schedule]]`.
* Write a markdown link as `[schedule](Feeding schedule)`.
* Real link after the code: [[Sourdough starter]].
""",
)

pattern(
    "Comments in code blocks",
    "#41",
    f"""
# Kneading notes

{FENCE}python
# rest the dough for an hour
hydration = 0.75
{FENCE}

## Shaping

{FENCE}bash
## shape into a boule
echo done
{FENCE}
""",
)

pattern(
    "YAML frontmatter comments",
    "#261",
    """
# Herb drying

Hang bunches upside down.

## Racks

Use a mesh rack in a dark room.
""",
    frontmatter="""---
title: "Herb drying"
# drying temperature is in celsius
aliases: [drying herbs]
---
""",
)

pattern(
    "TOML frontmatter",
    "#257",
    """
# Seed catalogue

Order more seeds for [[Tomato seedlings]].
""",
    frontmatter="""+++
title = "Seed catalogue"
tags = ["botany", "seeds"]
+++
""",
)

# ---------------------------------------------------------------------------
# Long lists, long files, long lines
# ---------------------------------------------------------------------------

checklist = ["", "# Long checklist", ""]
for i in range(1, 301):
    depth = (i - 1) % 3
    box = "x" if i % 4 == 0 else " "
    if i % 25 == 0:
        target = f"Seed order {i:03}"
    else:
        target = f"Seed tray {(i - 1) % 5 + 1}"
    checklist.append(f"{'  ' * depth}- [{box}] Item {i:03}: check [[{target}]]")
pattern("Long checklist", "#480", "\n".join(checklist) + "\n")

# 10,600 lines: the early link is on line 4, the late links after line 10,000.
long_lines = ["", "# Very long file", "", "Early sighting: [[Orion nebula]]."]
while len(long_lines) < 10_299:
    long_lines.append(f"log {len(long_lines) + 1}: clear sky")
long_lines.append("Late sighting: [[Orion nebula]].")
long_lines.append("")
long_lines.append("Late plan: [[Late observing plan]].")
while len(long_lines) < 10_599:
    long_lines.append(f"log {len(long_lines) + 1}: clear sky")
pattern("Very long file", "#480 and #490", "\n".join(long_lines) + "\n")

pattern(
    "Very long line",
    "#480",
    "\nStart [[Seed tray 1]] " + "twinkle " * 4000 + "end [[Orion nebula]].\n",
)

# ---------------------------------------------------------------------------
# Dots
# ---------------------------------------------------------------------------

pattern(
    "Dotted file names",
    "#292, #344 and #540",
    """
- Version note: [[Recipe v1.2 notes]]
- Dotted id: [[moon.phases.table]]
- Two links in a row: [[moon.phases.table]][[Basil]]
- Johnny Decimal: [[TECH.51.03-Orbit planner]]
- Markdown link: [phases](moon.phases.table.md)
- Encoded markdown link: [recipe](Recipe%20v1.2%20notes.md)

## Not written yet

- [[TECH.51.04-Pruning schedule]]
""",
)

pattern(
    "Headings with dots",
    "#213",
    """
# Version 2.0 release

# Heading that ends with a dot.

- [[#Version 2.0 release]]
- [[#Heading that ends with a dot.]]
- [[Headings with dots#Heading that ends with a dot.]]
""",
)

pattern(
    "Display text with dots",
    "#293",
    """
- [Basil notes.](Basil)
- [[Basil|Basil notes.]]
- [Basil, v2.](Basil.md)
- [[Basil#Harvest time|harvest, etc.]]
""",
)

# ---------------------------------------------------------------------------
# Headings
# ---------------------------------------------------------------------------

pattern(
    "Emoji headings",
    "#267",
    """
## 📚 Modules

- [📚 Modules](#📚 Modules)
- [[#📚 Modules]]
""",
)

pattern(
    "Multi-word heading links",
    "#412 and #323",
    """
## Watering schedule for herbs

- [[#Watering schedule for herbs]]
- [[#Watering-schedule-for-herbs]]
- [water](#watering-schedule-for-herbs)
- [harvest](Basil#harvest-time)
- [[Basil#Harvest time]]
- [harvest](<Basil#Harvest time>)
""",
)

pattern(
    "Seven hashes",
    "#487",
    """
# Night sky

####### Seven hashes are plain text, not a heading
""",
)

pattern(
    "Mid-line hash",
    "#487 (unanchored heading regex)",
    """
# Compilers

The C# compiler and the F# compiler both ship with the toolkit.
""",
)

pattern(
    "Headings in containers",
    "#487 (anchoring must keep blockquote, callout and list-item headings)",
    """
# Field notes

> # Quoted heading

> [!tip] Callout
> ## Callout heading

- # List heading

- > # Quote in list

- Parent
  - Child

    ## Continuation heading
""",
)

pattern(
    "Same-file heading links",
    "#60, #193 and #489",
    """
# Telescope setup

## Collimation

- [[#Collimation]]
- [collimation](#collimation)
- [collimation](#Collimation)
- [collimation](<#Collimation>)
""",
)

# ---------------------------------------------------------------------------
# Links
# ---------------------------------------------------------------------------

pattern(
    "External links",
    "#30",
    """
- [Planting guide](https://example.org/planting-guide)
- [Plain http](http://example.org/almanac)
- Autolink: <https://example.org/autolink>
""",
)

pattern(
    "Tel and mailto links",
    "#413",
    """
- [+1 (234) 567 8901](tel:+12345678901)
- [Write to the club](mailto:club@example.org)
""",
)

pattern(
    "Percent-encoded links",
    "#225",
    """
- [Sweet basil](Sweet%20basil.md)
- [Sweet basil](Sweet%20basil)
- [Sweet basil](<Sweet basil.md>)
- [Raised beds](Garden/Raised%20beds.md)
""",
)

pattern(
    "Block id equals heading",
    "#153",
    """
# moonrise

The moon rose late tonight. ^moonrise

- [[#^moonrise]]
- [[#moonrise]]
""",
)

pattern(
    "Adjacent footnotes",
    "#211",
    """
Three almanacs agree on the date [^1][^2][^3].

[^1]: The farmers' almanac.
[^2]: The lunar calendar.
[^3]: The observatory bulletin.
""",
)

pattern(
    "Reference links with spaces",
    "#145",
    """
1. [spaceless-reference]
2. [reference link with spaces]

[spaceless-reference]: https://example.org/one
[reference link with spaces]: https://example.org/two
""",
)

pattern(
    "Wrapped reference definition",
    "#535",
    """
See the [starchart] before going out, and the [almanac].

[starchart]:
  https://example.org/a-really-long-destination-for-the-monthly-star-chart

[almanac]: https://example.org/almanac
""",
)

pattern(
    "Wrapped link in parentheses",
    "#466",
    """
# Proofing

The dough rises slowly (see [proofing
times](#Proofing)) before it goes in the oven.
""",
)

pattern(
    "Parenthesis after link",
    "#260",
    """
# Buggy heading

Cross [reference](Parenthesis after link#Buggy heading):

(this aside sits on its own line)

Another [link](Basil#Harvest time)
(an aside directly on the next line)
""",
)

pattern(
    "Obsidian display text",
    "#418",
    """
- [[Basil|the basil note]]
- [[Basil#Harvest time|when to harvest]]
- [[Sweet basil#Pinching|pinch tips]]
- [[Sweet basil|the sweet one]]
""",
)

pattern(
    "Spaces in wikilinks",
    "#426",
    """
- [[Sweet basil]]
- [[Tomato seedlings]]
- [[Sweet basil#Pinching]]
- [[Garden/Raised beds]]
""",
)

pattern(
    "Relative links",
    "#46",
    """
- [seedlings](./Tomato%20seedlings.md)
- [beds](./Garden/Raised%20beds.md)
- [beds](Garden/Raised%20beds.md)
- [beds](<./Garden/Raised beds.md>)
- ![tray](img/seedling-tray.png)
- ![tray](./img/seedling-tray.png)
""",
)

pattern(
    "Image and attachment links",
    "#46 (attachments)",
    """
- ![[seedling-tray.png]]
- ![tray](img/seedling-tray.png)
- [planting guide](docs/planting-guide.pdf)
- ![sky](https://example.org/sky.jpg)
- ![[Basil]]
""",
)

# ---------------------------------------------------------------------------
# Tags
# ---------------------------------------------------------------------------

pattern(
    "Unicode tags",
    "#164",
    """
Evening #reflexões after the walk.
A plain #reflex is a different tag.
More #reflexões on the #café terrace.
""",
)

pattern(
    "Tag after tag",
    "#31",
    """
#garden-chores #weekly-review
""",
)

pattern(
    "Nested tags",
    "no single issue (nested tags as documented)",
    """
Notes on #garden/herbs/basil today.
Everything under #garden/herbs is watered.
The whole #garden is mulched.
""",
)

pattern(
    "Frontmatter tags",
    "#161 and #347",
    """
A body mention of #astronomy.
""",
    frontmatter="""---
tags:
  - astronomy
  - night-sky
---
""",
)

pattern(
    "Dotted tags",
    "#187 (feature request)",
    """
Catalogued under #messier.objects.m42 tonight.
""",
)

# ---------------------------------------------------------------------------
# Map of content
# ---------------------------------------------------------------------------

moc = ["Map of content: one link per pattern note.", "", "# Patterns MOC", ""]
for name, issues in PATTERNS:
    moc.append(f"- [[{name}]] ({issues})")
NOTES["Patterns MOC"] = "\n".join(moc) + "\n"

# A 1x1 transparent PNG, so the attachment links point at a real file.
PNG = bytes.fromhex(
    "89504e470d0a1a0a0000000d4948445200000001000000010806000000"
    "1f15c4890000000d49444154789c6360000002000154a24f5d0000000049454e44ae426082"
)


def main() -> None:
    if ROOT.exists():
        shutil.rmtree(ROOT)
    for name in sorted(NOTES):
        path = ROOT / f"{name}.md"
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(NOTES[name])
    img = ROOT / "img" / "seedling-tray.png"
    img.parent.mkdir(parents=True, exist_ok=True)
    img.write_bytes(PNG)
    print(f"wrote {len(NOTES)} notes to {ROOT}")


if __name__ == "__main__":
    main()
