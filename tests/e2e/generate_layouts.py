#!/usr/bin/env python3
"""Deterministic generator for the vault-layout fixtures of the e2e suite.

Writes one small vault per common way of organising notes, under
`tests/e2e/vaults/`:

* `flat/`          gardening knowledge base: every note in the root, shortest-path
                   wikilinks, daily notes in the root, an `Archive/` folder that
                   `.moxide.toml` excludes (`excluded_folders`, #330).
* `nested/`        PARA folders (Projects/Areas/Resources), Johnny Decimal folders
                   with spaces and dashes (#160), several `index.md` files (#80),
                   full-path, shortest-path and relative links (#46, #274), and a
                   hidden `.hidden/` folder (#194).
* `zettelkasten/`  home-cooking zettels named by timestamp ID (`202501061200.md`),
                   titles as first H1 + frontmatter alias, markdown links with
                   `link_filenames_only = true` (#485), `[[ID|Title]]` wikilinks,
                   structure notes linking chains of zettels (#169, #421).
* `obsidian/`      woodworking vault with `.obsidian/daily-notes.json`
                   (`Journal`, `YYYY/MM/YYYY-MM-DD`, #541) and `.obsidian/app.json`
                   (new files go to `Inbox`).
* `obsidian_dots/` small vault with `dailynote = "%d.%m.%Y"` (#610).
* `obsidian_many/` 400 ISO-date daily notes in one `Journal/` folder (#154).

All text is synthetic. There is no randomness and no clock: re-running the script
reproduces the committed trees byte for byte (it deletes and rewrites them). The
tests in `tests/e2e/layouts.rs` make exact assertions against this content.

Usage: python3 tests/e2e/generate_layouts.py
"""

from __future__ import annotations

import datetime as dt
import shutil
from pathlib import Path

VAULTS = Path(__file__).resolve().parent / "vaults"
NAMES = ["flat", "nested", "zettelkasten", "obsidian", "obsidian_dots", "obsidian_many"]


def write(vault: str, rel: str, text: str) -> None:
    path = VAULTS / vault / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


# ---------------------------------------------------------------------------
# flat: gardening notes, all in the root
# ---------------------------------------------------------------------------

FLAT: dict[str, str] = {}

FLAT["Home"] = """# Garden home

Start here. The beds are planned in [[Raised beds]] and fed from [[Compost]].

## This season
- [[Tomatoes]] and [[Peppers]] go in after the [[Frost dates]].
- Sow [[Basil]] next to the tomatoes, see [[Companion planting#Good neighbours]].
- Plant [[Garlic]] in autumn and rotate beds by [[Crop rotation]].
- Hardening off seedlings: [[Seed starting#^hardenoff]].

## Journal
- [[2025-03-03]]
- [[2025-03-04]]
- [[2025-03-05]]
- [[2025-03-10]]
"""

FLAT["Tomatoes"] = """# Tomatoes

Tomatoes want full sun, deep watering and a sturdy stake.

## Varieties
- Cherry types for snacking.
- Paste types for sauce.

Feed with [[Compost]] at planting and mulch with straw, see [[Mulch]].
Watch for [[Aphids]] on new growth.
"""

FLAT["Peppers"] = """# Peppers

Peppers like warmth more than tomatoes do. Start them early, see [[Seed starting]].
They pair well with [[Basil]] and dislike cold nights before the [[Frost dates]].
"""

FLAT["Basil"] = """# Basil

Pinch the tips to keep it bushy. It is a classic companion for [[Tomatoes]].
#herbs
"""

FLAT["Garlic"] = """# Garlic

Plant cloves in autumn, pointy end up, a hand apart. Harvest when half the leaves
are brown. Garlic follows beans in the [[Crop rotation]].
"""

FLAT["Compost"] = """# Compost

Mix greens and browns roughly one to two by volume. Turn the heap every few weeks.

## Greens
Kitchen scraps, grass clippings, coffee grounds.

## Browns
Dry leaves, cardboard, straw.

Finished compost goes on the [[Raised beds]] in spring.
"""

FLAT["Mulch"] = """# Mulch

A layer of straw or wood chips keeps moisture in and weeds down.
Do not pile it against stems. Straw also feeds the [[Compost]] later.
"""

FLAT["Raised beds"] = """# Raised beds

Four beds, each 1.2 m by 2.4 m, filled with topsoil and [[Compost]].
The rotation between beds is in [[Crop rotation]].
"""

FLAT["Companion planting"] = """# Companion planting

Some plants help each other, some compete.

## Good neighbours
- [[Basil]] with [[Tomatoes]].
- Carrots with onions.

## Bad neighbours
- Fennel with almost everything.
"""

FLAT["Seed starting"] = """# Seed starting

Sow indoors six to eight weeks before the last frost, see [[Frost dates]].

Harden seedlings off over a week, a little longer outside each day. ^hardenoff

Use a fine seed mix, not garden soil.
"""

FLAT["Watering schedule"] = """# Watering schedule

Water deeply twice a week rather than a little every day. Morning is best.
Beds with [[Mulch]] need less.
"""

FLAT["Pests"] = """# Pests

#pests
- [[Aphids]]
- Slugs after rain.
- Cabbage white caterpillars.
"""

FLAT["Aphids"] = """# Aphids

Small sap-sucking insects. A strong spray of water knocks them off. #pests
Ladybirds eat them. Common on [[Tomatoes]] and [[Peppers]].
"""

FLAT["Soil testing"] = """# Soil testing

Test pH every other year. Most vegetables like 6.0 to 7.0.
Add lime to raise pH, sulfur to lower it.
"""

FLAT["Crop rotation"] = """# Crop rotation

Four groups move one bed each year: legumes, brassicas, roots, fruiting plants.
[[Garlic]] counts as a root crop here. Beds are described in [[Raised beds]].
"""

FLAT["Frost dates"] = """# Frost dates

Last spring frost is around mid April, first autumn frost around late October.
"""

FLAT["Harvest log"] = """# Harvest log

| Crop | Weight |
| --- | --- |
| [[Tomatoes]] | 14 kg |
| [[Peppers]] | 3 kg |
| [[Garlic]] | 2 kg |
"""

FLAT["Tool shed"] = """# Tool shed

Spade, fork, hoe, trowel, pruning shears. Oil the blades in winter, see [[Pruning]].
"""

FLAT["Pruning"] = """# Pruning

Cut just above an outward-facing bud. Clean the blades between plants.
[[Fruit trees]] are pruned in late winter.
"""

FLAT["Fruit trees"] = """# Fruit trees

Two apples and a plum along the fence. Thin fruit in early summer.
"""

FLAT["Herb spiral"] = """# Herb spiral

A spiral of stones gives dry spots at the top and damp spots at the bottom.
[[Basil]] goes near the bottom.
"""

FLAT["Garden history"] = """# Garden history

The old greenhouse plans live in [[Greenhouse 2023]].
An idea for next year: a small [[Pond]] by the fence.
"""

FLAT["2025-03-03"] = """# 2025-03-03

Sowed [[Tomatoes]] and [[Peppers]] indoors.
"""

FLAT["2025-03-04"] = """# 2025-03-04

Turned the [[Compost]]. Previous day: [[2025-03-03]].
"""

FLAT["2025-03-05"] = """# 2025-03-05

Tested soil in bed two, see [[Soil testing]].
"""

FLAT["2025-03-10"] = """# 2025-03-10

Seedlings are up. Started [[Seed starting#^hardenoff]] planning.
"""

FLAT_ARCHIVE = {
    "Archive/Greenhouse 2023": """# Greenhouse 2023

Old plans for a lean-to greenhouse. We grew [[Tomatoes]] in it that year.
""",
    "Archive/Tomatoes": """# Tomatoes (2023)

Notes from the greenhouse year. Superseded.
""",
}


def gen_flat() -> None:
    for name, text in FLAT.items():
        write("flat", f"{name}.md", text)
    for name, text in FLAT_ARCHIVE.items():
        write("flat", f"{name}.md", text)
    write("flat", ".moxide.toml", 'excluded_folders = ["Archive"]\n')


# ---------------------------------------------------------------------------
# nested: PARA + Johnny Decimal + duplicate index.md + hidden folder
# ---------------------------------------------------------------------------

NESTED: dict[str, str] = {}

NESTED["Home"] = """# Home

Shortest path: [[Roadmap]] and [[Ownership]] and [[Workbench build]].
Full path: [[Projects/Work/Roadmap]] and [[20-29 Computer Science/21 Rust/Borrowing]].
Heading in a subfolder note: [[Roadmap#Q2 goals]].
Ambiguous name: [[index]]. Disambiguated: [[Projects/Work/index]].
Relative from the root: [Release checklist](./Projects/Work/Release%20checklist.md).
Contracts: [[Lease]]. Kitchen: [[Kitchen renovation]] and [[Projects/Home/Kitchen renovation]].
Hidden: [[Secret plan]].
"""

NESTED["Projects/Work/index"] = """# Work projects

- [[Roadmap]]
- [[Release checklist]]
- [[Kickoff]]
"""

NESTED["Projects/Work/Roadmap"] = """# Roadmap

The plan for the parser rewrite.

## Q1 goals
Ship the new tokenizer.

## Q2 goals
Incremental reparsing and better error messages.

Back to [[Home]].
"""

NESTED["Projects/Work/Release checklist"] = """# Release checklist

1. Bump the version.
2. Update the changelog.
3. Tag and push. Goals are in [[Roadmap#Q1 goals]].
"""

NESTED["Projects/Work/Meetings/Kickoff"] = """# Kickoff

Agenda: [agenda](./Agenda.md)
Plan: [roadmap](../Roadmap.md)
Same folder by name: [[Agenda]]
"""

NESTED["Projects/Work/Meetings/Agenda"] = """# Agenda

1. Introductions.
2. Scope of the parser rewrite.
"""

NESTED["Projects/Home/index"] = """# Home projects

- [[Kitchen renovation]]
"""

NESTED["Projects/Home/Kitchen renovation"] = """# Kitchen renovation

New worktop and a tiled splashback. Budget in [[Budget]].
"""

NESTED["Areas/index"] = """# Areas

- [[Running]]
- [[Budget]]
"""

NESTED["Areas/Health/Running"] = """# Running

Three easy runs and one long run a week.
"""

NESTED["Areas/Finances/Budget"] = """# Budget

Monthly categories: rent, food, transport, savings.
"""

NESTED["Resources/index"] = """# Resources

- [[Sourdough]]
"""

NESTED["Resources/Recipes/Sourdough"] = """# Sourdough

Feed the starter the night before. Bake at 250 degrees for 40 minutes.
"""

NESTED["10-19 Admin/11 Contracts/Lease"] = """# Lease

The flat lease renews every two years.
"""

NESTED["20-29 Computer Science/21 Rust/Ownership"] = """# Ownership

Every value has a single owner; when the owner goes out of scope the value is dropped.
See also [[Borrowing]].
"""

NESTED["20-29 Computer Science/21 Rust/Borrowing"] = """# Borrowing

References borrow a value without taking ownership: many shared or one mutable.
"""

NESTED["20-29 Computer Science/22 Databases/Indexes"] = """# Indexes

A B-tree index speeds up lookups at the cost of slower writes.
"""

NESTED["30 - 39 Hobbies/31 Woodworking/Workbench build"] = """# Workbench build

A laminated beech top on a pine base. Notes on [[Ownership]] of tools are elsewhere.
"""

NESTED[".hidden/Secret plan"] = """# Secret plan

Surprise party planning.
"""

NESTED[".hidden/Draft"] = """# Draft

Links from inside the hidden folder: [[Roadmap]] and [[Secret plan]].
"""


def gen_nested() -> None:
    for name, text in NESTED.items():
        write("nested", f"{name}.md", text)


# ---------------------------------------------------------------------------
# zettelkasten: timestamp-ID zettels on home cooking
# ---------------------------------------------------------------------------

# (title, has_alias, body sentence). Chains: fermentation 0-5, bread 6-11,
# knife skills 12-16, stocks 17-19. Each zettel links to the next one in its chain.
ZETTELS = [
    ("Fermentation basics", True, "Microbes turn sugars into acids, gases or alcohol."),
    ("Lactic acid bacteria", True, "They thrive without oxygen and sour vegetables."),
    ("Salt ratio", True, "Two percent salt by weight keeps spoilage organisms away."),
    ("Brine for vegetables", True, "Submerge vegetables completely in brine."),
    ("Sauerkraut method", True, "Massage shredded cabbage with salt until it releases juice."),
    ("Kimchi variation", True, "Add chilli paste, garlic and ginger to the cabbage."),
    ("Bread dough hydration", True, "Hydration is water weight divided by flour weight."),
    ("Autolyse", True, "Rest flour and water before adding salt and yeast."),
    ("Stretch and fold", True, "Folds build strength without kneading."),
    ("Bulk fermentation", True, "The dough should grow by about half."),
    ("Shaping a boule", True, "Build surface tension by dragging the dough on the bench."),
    ("Baking in a dutch oven", True, "Trapped steam lets the loaf expand before the crust sets."),
    ("Knife grip", False, "Pinch the blade with thumb and forefinger."),
    ("Claw hand", False, "Curl the fingertips of the guiding hand."),
    ("Julienne cut", False, "Cut matchsticks about three millimetres wide."),
    ("Brunoise cut", False, "Turn julienne into tiny cubes."),
    ("Honing versus sharpening", False, "Honing realigns the edge, sharpening removes metal."),
    ("Chicken stock", True, "Simmer bones gently for several hours."),
    ("Skimming stock", True, "Skim foam early for a clear stock."),
    ("Reducing stock", True, "Reduce to concentrate flavour and body."),
]
CHAINS = [(0, 6), (6, 12), (12, 17), (17, 20)]


def zid(i: int) -> str:
    t = dt.datetime(2025, 1, 6, 12, 0) + dt.timedelta(minutes=15 * i)
    return t.strftime("%Y%m%d%H%M")


def chain_next(i: int) -> int | None:
    for start, end in CHAINS:
        if start <= i < end:
            return i + 1 if i + 1 < end else None
    return None


def gen_zettelkasten() -> None:
    for i, (title, alias, body) in enumerate(ZETTELS):
        lines = []
        if alias:
            lines += ["---", "aliases:", f"  - {title}", "tags: [cooking]", "---"]
        lines += [f"# {title}", "", f"{body} ^z{i:02d}" if i == 2 else body, ""]
        nxt = chain_next(i)
        if nxt is not None:
            ntitle = ZETTELS[nxt][0]
            if i % 2 == 0:
                lines.append(f"Next: [{ntitle}]({zid(nxt)}.md)")
            else:
                lines.append(f"Next: [[{zid(nxt)}|{ntitle}]]")
            lines.append("")
        write("zettelkasten", f"Zettels/{zid(i)}.md", "\n".join(lines))

    mocs = [
        ("Fermentation", 0, 6),
        ("Bread", 6, 12),
        ("Knife skills", 12, 17),
    ]
    for name, start, end in mocs:
        lines = [f"# {name} structure note", "", "Markdown links:", ""]
        for i in range(start, end):
            lines.append(f"- [{ZETTELS[i][0]}]({zid(i)}.md)")
        lines += ["", "Wikilinks:", ""]
        for i in range(start, end):
            lines.append(f"- [[{zid(i)}|{ZETTELS[i][0]}]]")
        lines.append("")
        write("zettelkasten", f"Structure/{name}.md", "\n".join(lines))

    write(
        "zettelkasten",
        "Index.md",
        "# Index\n\n"
        "- [Fermentation structure note](Structure/Fermentation.md)\n"
        "- [[Bread]]\n"
        "- [[Knife skills]]\n"
        f"- Stocks start at [Chicken stock]({zid(17)}.md)\n",
    )
    write("zettelkasten", ".moxide.toml", "link_filenames_only = true\n")


# ---------------------------------------------------------------------------
# obsidian: Obsidian config import, daily notes in Journal/YYYY/MM/
# ---------------------------------------------------------------------------

OBSIDIAN: dict[str, str] = {}

OBSIDIAN["Workshop"] = """# Workshop

Main projects: [[Bookshelf]], [[Cutting board]]. Tools: [[Chisels]], [[Hand plane]].
Finishes are in [[Finishing oils]].
"""

OBSIDIAN["Projects/Bookshelf"] = """# Bookshelf

Oak, five shelves, dados cut with a router. Sharpen [[Chisels]] first.
"""

OBSIDIAN["Projects/Cutting board"] = """# Cutting board

Edge grain maple and walnut, finished with [[Finishing oils#Mineral oil]].
"""

OBSIDIAN["Tools/Chisels"] = """# Chisels

Bevel-edge chisels from 6 to 25 mm. Hone after each session.
"""

OBSIDIAN["Tools/Hand plane"] = """# Hand plane

A number 4 smoother. Set the cap iron close to the edge for figured wood.
"""

OBSIDIAN["Finishing oils"] = """# Finishing oils

## Mineral oil
Food safe, needs frequent reapplication.

## Hardwax oil
Durable, two thin coats.
"""

OBSIDIAN["Inbox/Ideas"] = """# Ideas

- A wall-hung tool cabinet.
- A [[Router table]] insert.
"""

JOURNAL_DAYS = [dt.date(2025, 1, d) for d in (6, 7, 8, 9, 10)] + [dt.date(2025, 2, 3)]


def gen_obsidian() -> None:
    for name, text in OBSIDIAN.items():
        write("obsidian", f"{name}.md", text)
    write("obsidian", ".obsidian/daily-notes.json",
          '{\n  "folder": "Journal",\n  "format": "YYYY/MM/YYYY-MM-DD"\n}\n')
    write("obsidian", ".obsidian/app.json",
          '{\n  "newFileLocation": "folder",\n  "newFileFolderPath": "Inbox"\n}\n')
    topics = ["Bookshelf", "Cutting board", "Chisels", "Hand plane", "Finishing oils", "Workshop"]
    for i, day in enumerate(JOURNAL_DAYS):
        lines = [f"# {day.isoformat()}", "", f"Worked on [[{topics[i]}]]."]
        if i > 0:
            lines.append(f"Previous: [[{JOURNAL_DAYS[i - 1].isoformat()}]]")
        lines.append("")
        write("obsidian", f"Journal/{day:%Y}/{day:%m}/{day.isoformat()}.md", "\n".join(lines))

    # obsidian_dots: dotted daily-note format in .moxide.toml (#610)
    write("obsidian_dots", ".moxide.toml", 'dailynote = "%d.%m.%Y"\ndaily_notes_folder = "Daily"\n')
    write("obsidian_dots", "Home.md",
          "# Home\n\nYesterday: [[07.01.2025]]. Plans: [[Plans]].\n")
    write("obsidian_dots", "Plans.md", "# Plans\n\nRepaint the hallway.\n")
    for d in (6, 7, 8):
        day = dt.date(2025, 1, d)
        prev = f" Previous: [[{day - dt.timedelta(days=1):%d.%m.%Y}]]." if d > 6 else ""
        write("obsidian_dots", f"Daily/{day:%d.%m.%Y}.md",
              f"# {day:%d.%m.%Y}\n\nSee [[Plans]].{prev}\n")

    # obsidian_many: 400 ISO daily notes in one folder (#154)
    write("obsidian_many", ".obsidian/daily-notes.json",
          '{\n  "folder": "Journal",\n  "format": "YYYY-MM-DD"\n}\n')
    write("obsidian_many", "Home.md",
          "# Home\n\nFirst entry: [[2024-01-01]]. Last entry: [[2025-02-03]].\n")
    start = dt.date(2024, 1, 1)
    for i in range(400):
        day = start + dt.timedelta(days=i)
        lines = [f"# {day.isoformat()}", "", f"Entry {i + 1} of the journal."]
        if i > 0:
            lines.append(f"Previous: [[{(day - dt.timedelta(days=1)).isoformat()}]]")
        lines.append("")
        write("obsidian_many", f"Journal/{day.isoformat()}.md", "\n".join(lines))


def main() -> None:
    for name in NAMES:
        shutil.rmtree(VAULTS / name, ignore_errors=True)
    gen_flat()
    gen_nested()
    gen_zettelkasten()
    gen_obsidian()


if __name__ == "__main__":
    main()
