#!/usr/bin/env python3
"""Parity diff: run two markdown-oxide binaries over stdio against copies of the same vault,
send every (side-effect-free) request type at a grid of positions, normalize, and diff.

    python3 tests/parity/diff.py --old OLD_BIN --new NEW_BIN --vault VAULT [--out DIR]
        [--files GLOB ...] [--max-positions 30] [--no-edits] [--timeout 30]

Writes OUT/report.json (every differing request with both normalized results), OUT/summary.md
(grouped by request type and difference pattern), OUT/old.json / OUT/new.json (all normalized
results, keyed). Exit status 0 when there are no differences, 1 otherwise.

Sanity check: --old X --new X must give zero differences.
"""

from __future__ import annotations

import argparse
import datetime as dt
import fnmatch
import json
import re
import shutil
import sys
import tempfile
import threading
import time
from collections import Counter, defaultdict
from pathlib import Path
from urllib.parse import unquote

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lsp_client import (CLIENT_CAPABILITIES, LspClient, LspTimeout, isolated_env,  # noqa: E402
                        path_to_uri)

WORKSPACE_SYMBOL_QUERIES = ["", "func", "Def", "cafe", "v2.0", "Examples", "limit", "#", "zzzz"]
TRIGGER_CHARS = {"[", " ", "(", "#", ">"}

# Text appended (on a new last line) to an existing note; completion is requested at the end of
# the line, and hover/definition at a few points. Exercises didChange + completion while typing.
EDIT_SCENARIOS = [
    "[[", "[[Fun", "[[functor", "[[Functor#", "[[Functor#Def", "[[Functor#^", "[[Functor#^func",
    "[[ universal", "[[ ", "[[people/", "[[v2", "[[Caf", "[[2024-03-0", "[[Category|", "![[Mon",
    "[](", "[x](Fun", "[x](Functor.md#", "[x](<Natural Tra", "[](people/Sam",
    "#", "#ma", "#math/", "#math/algebra/h", "#ct/", "text #id",
    "[^", "Footnote[^", "[^1", "> [!", "> [!no", "> ", ">",
    "[Ref", "[two][", "- [ ] task [[Lim", "```\n[[Fun", "`[[Fun", "[[Edge Cases#Heading w",
]

REL_WEEKDAY = re.compile(r"\b(next|last) (Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)\b")
NANOID = re.compile(r"\^([a-g1-9]{5})\b")
BLOCK_ID_IN_SRC = re.compile(r"\^([A-Za-z0-9-]+)")

# Methods whose list results have no defined order (compared sorted; order-only diffs reported apart).
UNORDERED = {"textDocument/references", "textDocument/definition", "workspace/symbol",
             "textDocument/codeLens", "textDocument/inlayHint", "textDocument/codeAction",
             "diagnostics", "textDocument/completion"}


# ---------------------------------------------------------------------------
# Position grid
# ---------------------------------------------------------------------------

PATTERNS = {
    # name: (regex, offsets into the match where we probe)
    "wikilink": (re.compile(r"!?\[\[[^\]\n]*\]\]"), "inner"),
    "mdlink": (re.compile(r"\[[^\]\n]*\]\([^)\n]*\)"), "inner"),
    "heading": (re.compile(r"^ {0,3}(?:> ?|[-*] )?#{1,7} .*$", re.M), "inner"),
    "tag": (re.compile(r"(?<![\w&])#[\w/\-À-￿]+"), "inner"),
    "footnote": (re.compile(r"\[\^[^\]\n]+\]"), "inner"),
    "blockid": (re.compile(r"\s\^[A-Za-z0-9-]+\s*$", re.M), "inner"),
    "linkref": (re.compile(r"\[[^\]\n^]+\](?:\[[^\]\n]*\])?(?![(:])"), "inner"),
    "linkrefdef": (re.compile(r"^\[[^\]\n^]+\]:", re.M), "inner"),
}


def line_col(text: str, offset: int) -> tuple[int, int]:
    """Char-column position (main counts Unicode scalars, not UTF-16)."""
    line = text.count("\n", 0, offset)
    start = text.rfind("\n", 0, offset) + 1
    return line, offset - start


def probe_positions(text: str, max_positions: int) -> list[tuple[str, int, int]]:
    """Symbol-ish positions for hover/definition/references/rename/codeAction."""
    out: list[tuple[str, int, int]] = [("start", 0, 0)]
    for name, (rx, _) in PATTERNS.items():
        for m in rx.finditer(text):
            a, b = m.start(), m.end()
            if name == "blockid":
                a = text.index("^", a)
            mid = a + max(1, (b - a) // 2) if b - a > 1 else a
            for off in sorted({min(a + 1, b - 1), mid}):
                out.append((name, *line_col(text, off)))
    out = sorted(set(out), key=lambda x: (x[1], x[2], x[0]))
    return _thin(out, max_positions)


def completion_positions(text: str, max_positions: int) -> list[tuple[str, int, int]]:
    out: list[tuple[str, int, int]] = []
    for m in re.finditer(r"!?\[\[", text):
        e = m.end()
        out.append(("after [[", *line_col(text, e)))
        close = text.find("]]", e)
        nl = text.find("\n", e)
        if close != -1 and (nl == -1 or close < nl) and close - e > 3:
            out.append(("inside [[", *line_col(text, e + 3)))
            h = text.find("#", e, close)
            if h != -1:
                out.append(("after [[x#", *line_col(text, h + 1)))
    for m in re.finditer(r"\]\(", text):
        e = m.end()
        out.append(("after ](", *line_col(text, e)))
        close = text.find(")", e)
        nl = text.find("\n", e)
        if close != -1 and (nl == -1 or close < nl) and close - e > 3:
            out.append(("inside ](", *line_col(text, e + 3)))
    for m in re.finditer(r"(?<![\w&#])#[\w/\-]+", text):
        out.append(("after #", *line_col(text, m.start() + 1)))
        if m.end() - m.start() > 3:
            out.append(("inside #tag", *line_col(text, m.start() + 3)))
    for m in re.finditer(r"\[\^", text):
        out.append(("after [^", *line_col(text, m.end())))
    for m in re.finditer(r"^>+ ?", text, re.M):
        out.append(("after >", *line_col(text, m.end())))
    for i, m in enumerate(re.finditer(r"[^\n]\n", text)):
        if i % 4 == 0:
            out.append(("line end", *line_col(text, m.start() + 1)))
    out = sorted(set(out), key=lambda x: (x[1], x[2], x[0]))
    return _thin(out, max_positions)


def _thin(items: list, n: int) -> list:
    if len(items) <= n:
        return items
    step = len(items) / n
    return [items[int(i * step)] for i in range(n)]


def trigger_context(text: str, line: int, col: int) -> dict:
    lines = text.split("\n")
    s = lines[line] if line < len(lines) else ""
    ch = s[col - 1] if 0 < col <= len(s) else ""
    if ch in TRIGGER_CHARS:
        return {"triggerKind": 2, "triggerCharacter": ch}
    return {"triggerKind": 1}


# ---------------------------------------------------------------------------
# Normalization
# ---------------------------------------------------------------------------

class Normalizer:
    def __init__(self, root: Path, known_block_ids: set[str]):
        r = str(root)
        uri = path_to_uri(root)
        self.repl = sorted({uri, uri.replace("file://", "file:"), r, r.replace("/", "%2F")},
                           key=len, reverse=True)
        self.known = known_block_ids
        today = dt.date.today()
        self.dates = {}
        for d in range(-8, 9):
            day = today + dt.timedelta(days=d)
            for fmt in ("%Y-%m-%d",):
                self.dates[day.strftime(fmt)] = f"<TODAY{d:+d}>"
        self.date_rx = re.compile("|".join(re.escape(k) for k in self.dates))

    def s(self, v: str, method: str) -> str:
        for x in self.repl:
            if x in v:
                v = v.replace(x, "<ROOT>")
        v = self.date_rx.sub(lambda m: self.dates[m.group(0)], v)
        if method == "textDocument/completion":
            v = REL_WEEKDAY.sub(lambda m: f"{m.group(1)} <WEEKDAY>", v)
            v = NANOID.sub(lambda m: m.group(0) if m.group(1) in self.known else "^<NANOID>", v)
        return v

    def norm(self, v, method: str):
        if isinstance(v, str):
            return self.s(v, method)
        if isinstance(v, list):
            return [self.norm(x, method) for x in v]
        if isinstance(v, dict):
            return {self.s(k, method): self.norm(x, method) for k, x in v.items()}
        return v


def canon(v) -> str:
    return json.dumps(v, sort_keys=True, ensure_ascii=False)


COMPLETION_CUT = 20  # main returns the top 20 completables (ties at the cut are arbitrary)


def sort_unordered(method: str, v):
    """Order-insensitive canonical form for methods whose list order is unspecified.

    Completion: items are sorted by (sortText, label). When the server returned >= COMPLETION_CUT
    items, the items sharing the sortText of the *last returned* item are the tie class at the
    truncation cut; which of them make it into the list is arbitrary (main's fuzzy matcher sorts
    a par_iter/HashMap-ordered input, so it varies run to run), so that class is collapsed to a
    placeholder carrying its sortText only."""
    if isinstance(v, dict) and method == "textDocument/rename":
        v = dict(v)
        if isinstance(v.get("changes"), dict):
            v["changes"] = {k: sorted(e, key=canon) for k, e in v["changes"].items()}
        if isinstance(v.get("documentChanges"), list):
            v["documentChanges"] = sorted(
                ({**d, "edits": sorted(d["edits"], key=canon)} if isinstance(d, dict) and "edits" in d else d
                 for d in v["documentChanges"]), key=canon)
        return v
    if method == "textDocument/completion":
        items = v.get("items") if isinstance(v, dict) else v if isinstance(v, list) else None
        if not isinstance(items, list):
            return v
        if len(items) >= COMPLETION_CUT and isinstance(items[-1], dict) and "sortText" in items[-1]:
            cut = items[-1]["sortText"]
            kept = [it for it in items if it.get("sortText") != cut]
            items = kept + [{"__tied_at_cut__": True, "sortText": cut}]
        items = sorted(items, key=lambda it: (str(it.get("sortText", it.get("label"))),
                                             str(it.get("label")), canon(it)))
        return {**v, "items": items} if isinstance(v, dict) else items
    if method == "diagnostics" and v in ("<none published>", None):
        return []  # never publishing for a clean file == publishing [] (soft difference)
    if method in UNORDERED and isinstance(v, list):
        return sorted(v, key=canon)
    return v


# ---------------------------------------------------------------------------
# --accept-intentional: normalize only the decided, format-level v2 changes
# ---------------------------------------------------------------------------

# main cut its callout list at 20 (take(20) in completion/mod.rs); v2 offers all 27. These are the
# 7 types past main's cut.
CALLOUT_EXTRAS = {"missing", "danger", "error", "bug", "example", "quote", "cite"}
# Hover / completion-doc backlinks section (v2: grouped by note, oldest first, hovered link
# excluded). Compared up to the heading only, i.e. previews only.
BACKLINKS_RX = re.compile(r"(?:\n+---\n+)?(?:^|\n)# Backlinks(?:\n[\s\S]*)?\Z")


def strip_backlinks(md):
    if isinstance(md, dict) and isinstance(md.get("value"), str):
        return {**md, "value": BACKLINKS_RX.sub("", md["value"])}
    if isinstance(md, str):
        return BACKLINKS_RX.sub("", md)
    return md


def is_extra_callout(it) -> bool:
    if not isinstance(it, dict) or it.get("kind") != 15 or it.get("label") not in CALLOUT_EXTRAS:
        return False
    nt = (it.get("textEdit") or {}).get("newText", "")
    return f"[!{it['label']}]" in nt


# rel path -> mtime_ns of the vault's files (set by main(); used for ordering normalization).
MTIMES: dict[str, int] = {}


def load_mtimes(vault: Path) -> None:
    MTIMES.clear()
    for f in vault.rglob("*.md"):
        MTIMES[str(f.relative_to(vault))] = f.stat().st_mtime_ns


def mtime_of_uri(uri) -> int | None:
    if isinstance(uri, str) and uri.startswith("<ROOT>/"):
        return MTIMES.get(unquote(uri[len("<ROOT>/"):]))
    return None


def canon_equal_mtime_runs(locs, uri_of=lambda x: x.get("uri")):
    """main orders backlinks by file mtime (newest first) and files with the *same* mtime in
    HashMap order (random per process). Within each maximal run of consecutive items whose
    files share one mtime, order the files by URI (stable: the order inside a file is kept).
    Runs stay where they are, so a real mtime-order or within-file-order difference remains."""
    if not isinstance(locs, list) or not all(isinstance(x, dict) for x in locs):
        return locs
    run, last, keyed = 0, object(), []
    for i, x in enumerate(locs):
        uri = uri_of(x)
        m = mtime_of_uri(uri)
        if m is None or m != last:
            run += 1
            last = m
        keyed.append(((run, uri if m is not None else "", i), x))
    return [x for _, x in sorted(keyed, key=lambda kv: kv[0])]


def accept_intentional(method: str, v):
    """Applied to both sides before comparing (only with --accept-intentional).

    - hover: drop everything from "# Backlinks" on (previews are still compared exactly).
    - completion: the tie class at the top-20 cut is collapsed per side using that side's own
      sortText (main: raw score string; v2: zero-padded inverted score), then `sortText` is
      dropped, documentation backlinks are stripped as for hover, the 7 callout types past main's
      20-item cut are dropped, and items are compared as a set (sorted canonically). Items present
      on one side only are listed in the report (`only_old` / `only_new`).
    - references / codeLens locations / rename documentChanges: files with equal mtimes are put in URI order inside
      their run (main: HashMap order; see canon_equal_mtime_runs).
    Nothing else is touched."""
    if method == "textDocument/references":
        return canon_equal_mtime_runs(v)
    if method == "textDocument/rename" and isinstance(v, dict) and isinstance(v.get("documentChanges"), list):
        return {**v, "documentChanges": canon_equal_mtime_runs(
            v["documentChanges"], lambda d: (d.get("textDocument") or {}).get("uri"))}
    if method == "textDocument/codeLens" and isinstance(v, list):
        out = []
        for lens in v:
            try:
                arg = lens["command"]["arguments"][0]
                lens = {**lens, "command": {**lens["command"], "arguments": [
                    {**arg, "locations": canon_equal_mtime_runs(arg["locations"])}]
                    + lens["command"]["arguments"][1:]}}
            except (KeyError, IndexError, TypeError):
                pass
            out.append(lens)
        return out
    if method == "textDocument/hover" and isinstance(v, dict) and "contents" in v:
        return {**v, "contents": strip_backlinks(v["contents"])}
    if method == "textDocument/completion":
        items = v.get("items") if isinstance(v, dict) else v if isinstance(v, list) else None
        if not isinstance(items, list):
            return v
        if len(items) >= COMPLETION_CUT and isinstance(items[-1], dict) and "sortText" in items[-1]:
            cut = items[-1]["sortText"]
            items = [it for it in items if it.get("sortText") != cut] + [{"__tied_at_cut__": True}]
        out = []
        for it in items:
            if is_extra_callout(it):
                continue
            it = {k: x for k, x in it.items() if k != "sortText"}
            if "documentation" in it:
                it["documentation"] = strip_backlinks(it["documentation"])
            out.append(it)
        out.sort(key=canon)
        return {**v, "items": out} if isinstance(v, dict) else out
    return v


def item_sets(old, new):
    """Completion labels present on one side only: (only in old, only in new). The tie class at
    the top-20 cut shows up as "<tie>"."""
    def labels_of(v):
        it = v.get("items") if isinstance(v, dict) else v if isinstance(v, list) else []
        return {"<tie>" if x.get("__tied_at_cut__") else str(x.get("label"))
                for x in (it or []) if isinstance(x, dict)}
    a, b = labels_of(old), labels_of(new)
    return sorted(a - b), sorted(b - a)


def decode_tokens(res):
    """Semantic tokens: relative ints -> [[line, char, len, type, mods], ...] (easier to read diffs)."""
    if not isinstance(res, dict) or not isinstance(res.get("data"), list):
        return res
    d = res["data"]
    out, line, char = [], 0, 0
    for i in range(0, len(d) - 4, 5):
        dl, dc, ln, ty, mo = d[i:i + 5]
        line += dl
        char = char + dc if dl == 0 else dc
        out.append([line, char, ln, ty, mo])
    return {**{k: v for k, v in res.items() if k != "data"}, "tokens": out}


# ---------------------------------------------------------------------------
# Running one server
# ---------------------------------------------------------------------------

def collect(binary: str, vault_src: Path, workdir: Path, files: list[str], args, known_ids: set[str],
            log=print) -> dict:
    root = workdir / "vault"
    shutil.copytree(vault_src, root, symlinks=True)  # copy2 keeps mtimes (reference order)
    root = root.resolve()
    home = workdir / "home"
    home.mkdir()
    N = Normalizer(root, known_ids)
    results: dict[str, object] = {}
    client = LspClient([binary], cwd=str(root), env=isolated_env(str(home)),
                       stderr_path=str(workdir / "stderr.log"))

    def rec(key: str, method: str, params):
        if client.closed:
            results[key] = {"__error__": "server exited"}
            return
        try:
            msg = client.request(method, params, timeout=args.timeout, raw=True)
        except LspTimeout:
            results[key] = {"__error__": "timeout"}
            return
        except EOFError:
            results[key] = {"__error__": "server exited"}
            return
        if "error" in msg:
            e = msg["error"]
            results[key] = {"__error__": {"code": e.get("code"), "message": N.norm(e.get("message"), method)}}
            return
        r = msg.get("result")
        if method == "textDocument/semanticTokens/full":
            r = decode_tokens(r)
        results[key] = N.norm(r, method)

    try:
        _, init = client.initialize(str(root), CLIENT_CAPABILITIES, timeout=600)
        results["initialize"] = N.norm(init.get("result", init.get("error")), "initialize")
        client.notify("initialized", {})
        texts = {}
        uris = []
        for rel in files:
            p = root / rel
            texts[rel] = p.read_text(encoding="utf-8")
            uris.append(client.did_open(str(p), texts[rel]))
        if not client.wait_diagnostics_quiet(uris, quiet=args.quiet, timeout=120):
            log(f"  [{binary}] warning: diagnostics not quiet / missing for some files")
        for rel, uri in zip(files, uris):
            results[f"diagnostics {rel}"] = N.norm(client.diagnostics.get(uri, "<none published>"), "diagnostics")

        for rel, uri in zip(files, uris):
            text = texts[rel]
            td = {"uri": uri}
            nlines = text.count("\n") + 1
            rec(f"textDocument/documentSymbol {rel}", "textDocument/documentSymbol", {"textDocument": td})
            rec(f"textDocument/codeLens {rel}", "textDocument/codeLens", {"textDocument": td})
            rec(f"textDocument/semanticTokens/full {rel}", "textDocument/semanticTokens/full", {"textDocument": td})
            rec(f"textDocument/inlayHint {rel}", "textDocument/inlayHint",
                {"textDocument": td, "range": {"start": {"line": 0, "character": 0},
                                               "end": {"line": nlines, "character": 0}}})
            for kind, line, col in probe_positions(text, args.max_positions):
                pos = {"line": line, "character": col}
                tdp = {"textDocument": td, "position": pos}
                tag = f"{rel} {line}:{col} ({kind})"
                rec(f"textDocument/hover {tag}", "textDocument/hover", tdp)
                rec(f"textDocument/definition {tag}", "textDocument/definition", tdp)
                rec(f"textDocument/references {tag}", "textDocument/references",
                    {**tdp, "context": {"includeDeclaration": True}})
                rec(f"textDocument/rename {tag}", "textDocument/rename", {**tdp, "newName": "Renamed Target"})
                rec(f"textDocument/codeAction {tag}", "textDocument/codeAction",
                    {"textDocument": td, "range": {"start": pos, "end": pos},
                     "context": {"diagnostics": [], "triggerKind": 1}})
            for kind, line, col in completion_positions(text, args.max_positions):
                rec(f"textDocument/completion {rel} {line}:{col} ({kind})", "textDocument/completion",
                    {"textDocument": td, "position": {"line": line, "character": col},
                     "context": trigger_context(text, line, col)})

        for q in WORKSPACE_SYMBOL_QUERIES:
            rec(f"workspace/symbol {q!r}", "workspace/symbol", {"query": q})

        if not args.no_edits and files:
            rel = args.edit_file if args.edit_file in files else files[0]
            uri = uris[files.index(rel)]
            base = texts[rel].rstrip("\n")
            version = 2
            for sc in EDIT_SCENARIOS:
                new = base + "\n\n" + sc
                client.did_change(uri, new, version)
                version += 1
                last = new.split("\n")
                pos = {"line": len(last) - 1, "character": len(last[-1])}
                tag = f"{rel} +{sc!r}"
                rec(f"textDocument/completion [edit] {tag}", "textDocument/completion",
                    {"textDocument": {"uri": uri}, "position": pos,
                     "context": trigger_context(new, pos["line"], pos["character"])})
                if len(last[-1]) > 2:
                    pos2 = {"line": pos["line"], "character": 2}
                    rec(f"textDocument/hover [edit] {tag}", "textDocument/hover",
                        {"textDocument": {"uri": uri}, "position": pos2})
            client.did_change(uri, texts[rel], version)
            client.wait_diagnostics_quiet([uri], quiet=args.quiet, timeout=60)
            results[f"diagnostics [after edits restored] {rel}"] = N.norm(client.diagnostics.get(uri), "diagnostics")
    finally:
        client.close()
    return results


# ---------------------------------------------------------------------------
# Diffing
# ---------------------------------------------------------------------------

def method_of(key: str) -> str:
    return key.split(" ", 1)[0]


def json_paths(a, b, path="") -> list[str]:
    """Paths (list indices collapsed to []) where a and b differ."""
    if type(a) is not type(b):
        return [path or "<root>"]
    if isinstance(a, dict):
        out = []
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                out.append(f"{path}.{k}" + (" (only new)" if k not in a else " (only old)"))
            else:
                out += json_paths(a[k], b[k], f"{path}.{k}")
        return out
    if isinstance(a, list):
        if len(a) != len(b):
            return [f"{path}[] (len {len(a)} vs {len(b)})"]
        out = []
        for x, y in zip(a, b):
            out += json_paths(x, y, path + "[]")
        return out
    return [] if a == b else [path or "<root>"]


def labels(res):
    items = res.get("items") if isinstance(res, dict) else res if isinstance(res, list) else None
    if not isinstance(items, list):
        return None
    return [it.get("label") for it in items if isinstance(it, dict)]


def classify(method: str, old, new) -> str:
    def is_err(v):
        return isinstance(v, dict) and "__error__" in v
    if is_err(old) or is_err(new):
        return f"error: old={old.get('__error__') if is_err(old) else 'ok'} new={new.get('__error__') if is_err(new) else 'ok'}"[:160]
    def shape(v):
        return ("null" if v is None else "empty" if v == [] else
                "nothing published" if v == "<none published>" else "non-empty")
    if {shape(old), shape(new)} & {"null", "empty", "nothing published"}:
        o, n = shape(old), shape(new)
        if o != n:
            return f"old {o} / new {n}"
    if canon(sort_unordered(method, old)) == canon(sort_unordered(method, new)):
        return "order/tie only"
    if type(old) is not type(new):
        return f"old {type(old).__name__} / new {type(new).__name__}"
    if method == "textDocument/completion":
        lo, ln = labels(old), labels(new)
        if lo is not None and ln is not None and set(lo) != set(ln):
            miss, extra = set(lo) - set(ln), set(ln) - set(lo)
            kind = "new lacks some" if miss and not extra else "new adds some" if extra and not miss else "both"
            return f"completion labels differ ({kind})"
    if method.startswith("diagnostics") and isinstance(old, list) and isinstance(new, list):
        def kinds(ds):
            return Counter(re.sub(r"\d+", "N", str(d.get("message"))) for d in ds if isinstance(d, dict))
        ko, kn = kinds(old), kinds(new)
        if ko != kn:
            only_o = sorted((ko - kn).keys())
            only_n = sorted((kn - ko).keys())
            return f"diagnostic messages: fewer in new {only_o} / more in new {only_n}"[:200]
    paths = json_paths(sort_unordered(method, old), sort_unordered(method, new))
    uniq = sorted(set(re.sub(r" \(len \d+ vs \d+\)", " (len differs)", p) for p in paths))
    return "fields: " + ", ".join(uniq[:6]) + (" ..." if len(uniq) > 6 else "")


def short(v, n=600) -> str:
    s = json.dumps(v, ensure_ascii=False)
    return s if len(s) <= n else s[:n] + f"... ({len(s)} chars)"


def diff_results(old: dict, new: dict, strict: bool = False,
                 accept: bool = False) -> tuple[list[dict], dict, dict]:
    """Returns (diffs, totals per method, order/tie-only counts per method)."""
    diffs, totals, soft = [], Counter(), Counter()
    for key in sorted(set(old) | set(new)):
        m = method_of(key)
        totals[m] += 1
        a, b = old.get(key, {"__error__": "missing"}), new.get(key, {"__error__": "missing"})
        if accept:
            a, b = accept_intentional(m, a), accept_intentional(m, b)
        if canon(a) == canon(b):
            continue
        if not strict and canon(sort_unordered(m, a)) == canon(sort_unordered(m, b)):
            soft[m] += 1
            continue
        d = {"key": key, "method": m, "pattern": classify(m, a, b), "old": a, "new": b}
        if m == "textDocument/completion":
            d["only_old"], d["only_new"] = item_sets(a, b)
        diffs.append(d)
    return diffs, dict(totals), dict(soft)


def write_report(out: Path, diffs: list[dict], totals: dict, soft: dict, meta: dict) -> None:
    out.mkdir(parents=True, exist_ok=True)
    sfx = "-accepted" if meta.get("accept_intentional") else ""
    (out / f"report{sfx}.json").write_text(json.dumps({"meta": meta, "totals": totals, "order_or_tie_only": soft, "diffs": diffs},
                                                indent=1, ensure_ascii=False))
    by_method: dict[str, list] = defaultdict(list)
    for d in diffs:
        by_method[d["method"]].append(d)
    L = ["# markdown-oxide parity diff", "",
         f"- old: `{meta['old']}`", f"- new: `{meta['new']}`", f"- vault: `{meta['vault']}` "
         f"({meta['files']} files opened)", f"- date: {meta['date']}", f"- requests compared: "
         f"{sum(totals.values())}, differing: {len(diffs)}",
         f"- --accept-intentional: {'on (backlinks sections, completion sortText/order, callouts 21-27 normalized)' if meta.get('accept_intentional') else 'off'}",
         "",
         "Lists with unspecified order are compared sorted; completion ties at the top-20 cut are",
         "collapsed (see diff.py `sort_unordered`). Such order/tie-only differences are counted, not listed.",
         "", "| request | compared | differing | order/tie-only |", "|---|---:|---:|---:|"]
    for m in sorted(totals):
        L.append(f"| {m} | {totals[m]} | {len(by_method.get(m, []))} | {soft.get(m, 0)} |")
    for m in sorted(by_method):
        L += ["", f"## {m} ({len(by_method[m])} differing)", ""]
        pats = defaultdict(list)
        for d in by_method[m]:
            pats[d["pattern"]].append(d)
        for p, ds in sorted(pats.items(), key=lambda kv: -len(kv[1])):
            L += [f"### {len(ds)} x {p}", ""]
            if m == "textDocument/completion" and any("only_old" in d for d in ds):
                co, cn = Counter(), Counter()
                for d in ds:
                    co.update(d.get("only_old", []))
                    cn.update(d.get("only_new", []))
                L += [f"- items only in old (label x requests): {short(co.most_common(12), 400)}",
                      f"- items only in new (label x requests): {short(cn.most_common(12), 400)}", ""]
            for d in ds[:3]:
                L += [f"- `{d['key']}`", ""]
                if "only_old" in d:
                    L += [f"  only old: {d['only_old'][:10]}; only new: {d['only_new'][:10]}", ""]
                L += ["  ```", f"  old: {short(d['old'])}", f"  new: {short(d['new'])}", "  ```"]
            if len(ds) > 3:
                L.append(f"- ... and {len(ds) - 3} more (see report.json)")
            L.append("")
    (out / f"summary{sfx}.md").write_text("\n".join(L) + "\n")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--old", required=True)
    ap.add_argument("--new", required=True)
    ap.add_argument("--vault", required=True, type=Path)
    ap.add_argument("--out", type=Path, default=Path("target-harness/parity-out"))
    ap.add_argument("--files", nargs="*", help="glob(s) of vault-relative files to open (default: all .md)")
    ap.add_argument("--max-positions", type=int, default=30, help="per file, per grid (probe / completion)")
    ap.add_argument("--edit-file", default="Functor.md", help="note used for the typing scenarios")
    ap.add_argument("--no-edits", action="store_true")
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--quiet", type=float, default=1.0, help="diagnostics quiet window (s)")
    ap.add_argument("--strict-order", action="store_true", help="report order/tie-only differences too")
    ap.add_argument("--rediff", action="store_true", help="re-diff OUT/old.json and OUT/new.json without running servers")
    ap.add_argument("--keep", action="store_true", help="keep temp vault copies + stderr logs")
    ap.add_argument("--accept-intentional", action="store_true",
                    help="normalize decided format-level v2 changes (backlinks sections, completion sortText "
                         "and order, callouts past main's 20); writes summary-accepted.md / report-accepted.json")
    args = ap.parse_args()

    load_mtimes(args.vault.resolve())
    if args.rediff:
        old, new = (json.loads((args.out / f"{s}.json").read_text()) for s in ("old", "new"))
        diffs, totals, soft = diff_results(old, new, args.strict_order, args.accept_intentional)
        meta = {"old": args.old, "new": args.new, "vault": str(args.vault), "files": "?",
                "date": dt.datetime.now().isoformat(timespec="seconds"),
                "accept_intentional": args.accept_intentional}
        write_report(args.out, diffs, totals, soft, meta)
        sfx = "-accepted" if args.accept_intentional else ""
        print(f"{sum(totals.values())} requests compared, {len(diffs)} differ -> {args.out}/summary{sfx}.md")
        return 0 if not diffs else 1

    vault = args.vault.resolve()
    md = sorted(str(p.relative_to(vault)) for p in vault.rglob("*.md")
                if not any(part.startswith(".") for part in p.relative_to(vault).parts))
    if args.files:
        md = [f for f in md if any(fnmatch.fnmatch(f, g) for g in args.files)]
    known = set()
    for f in vault.rglob("*.md"):
        known |= set(BLOCK_ID_IN_SRC.findall(f.read_text(encoding="utf-8", errors="replace")))

    tmp = Path(tempfile.mkdtemp(prefix="moxide-parity-"))
    res: dict[str, dict] = {}
    errs: dict[str, BaseException] = {}

    def run(side: str, binary: str):
        try:
            d = tmp / side
            d.mkdir()
            t0 = time.monotonic()
            res[side] = collect(str(Path(binary).resolve()), vault, d, md, args, known)
            print(f"[{side}] {len(res[side])} results in {time.monotonic() - t0:.1f}s")
        except BaseException as e:  # noqa: BLE001
            errs[side] = e

    threads = [threading.Thread(target=run, args=("old", args.old)),
               threading.Thread(target=run, args=("new", args.new))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    if errs:
        for side, e in errs.items():
            print(f"[{side}] failed: {e!r}", file=sys.stderr)
        print(f"temp dir kept: {tmp}", file=sys.stderr)
        return 2

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "old.json").write_text(json.dumps(res["old"], indent=1, ensure_ascii=False))
    (args.out / "new.json").write_text(json.dumps(res["new"], indent=1, ensure_ascii=False))
    meta = {"old": args.old, "new": args.new, "vault": str(args.vault), "files": len(md),
            "date": dt.datetime.now().isoformat(timespec="seconds")}
    diffs, totals, soft = diff_results(res["old"], res["new"], args.strict_order)
    write_report(args.out, diffs, totals, soft, meta)
    if args.accept_intentional:  # raw summary.md is always written; the accepted one alongside
        diffs, totals, soft = diff_results(res["old"], res["new"], args.strict_order, True)
        write_report(args.out, diffs, totals, soft, {**meta, "accept_intentional": True})
    for side in ("old", "new"):
        err = (tmp / side / "stderr.log")
        if err.exists() and "panicked" in err.read_text(errors="replace"):
            print(f"[{side}] server panicked; see {err}", file=sys.stderr)
            args.keep = True
    if args.keep:
        print(f"temp dir kept: {tmp}")
    else:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"{sum(totals.values())} requests compared, {len(diffs)} differ -> {args.out}/summary.md")
    return 0 if not diffs else 1


if __name__ == "__main__":
    sys.exit(main())
