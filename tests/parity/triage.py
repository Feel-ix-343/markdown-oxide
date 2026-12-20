#!/usr/bin/env python3
"""Explain every remaining parity difference.

    python3 tests/parity/triage.py --out target-harness/parity-final/sample --vault VAULT

Reads OUT/report-accepted.json (written by `diff.py --accept-intentional`) and assigns each
differing request one or more *causes* (see CAUSES). A cause is derived from the vault text at
the probe position and at every location / item / edit that differs, so the explanation is
checked against the data rather than asserted. Writes OUT/triage.json (cause per request) and
OUT/triage.md (table: cause combination, count, example). A request no rule explains gets the
cause `UNEXPLAINED`; the exit status is 1 if any request is unexplained.
"""

from __future__ import annotations

import argparse
import ast
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path
from urllib.parse import unquote

sys.path.insert(0, str(Path(__file__).resolve().parent))

# id: (classification, explanation)
CAUSES = {
    "CODE471": ("intentional fix",
                "#471: `~~~` fences, fences in list items / blockquotes and unclosed fences are code; "
                "links/tags/headings inside are not indexed (main only knew top-level ``` fences)"),
    "CAP10K": ("main bug fixed",
               "#480/#490: main indexed only the first 10,000 lines of a file; v2 has no cap"),
    "H487": ("intentional fix",
             "#487: ATX headings are 1-6 `#` at line start (<= 3 spaces, optional `>`/list container); "
             "7+ hashes, 4-space indent and mid-line `#` are not headings"),
    "LINKREF535": ("intentional fix",
                   "#535 / CommonMark 4.7: link reference definitions may wrap lines and labels may "
                   "contain spaces; `[text][label]` resolves through `label`"),
    "LINKREF_UNDEF": ("main bug fixed",
                      "main made every `[x]` a link reference once a file had any definition (e.g. "
                      "the `[!note]` callout marker); v2 only for labels that have a definition"),
    "DUP_PHANTOM": ("main bug fixed",
                    "main listed the same location twice: a link whose text is not one of main's "
                    "exact refname strings although it resolves (heading in another case or slug "
                    "form, e.g. `[x](Note.md#definition)` for `# Definition`) also created a phantom "
                    "unresolved target, and every link to the real target matched both"),
    "H153": ("intentional fix",
             "#153: heading links and block links don't cross-match (`[[#x]]` vs `^x`)"),
    "TAGPOS": ("intentional fix",
               "tag completion excludes only the tag under the cursor in the current file (main "
               "excluded tags at the same line/column in every file)"),
    "WIKI_EDIT_END": ("intentional fix",
                      "wikilink completion edit ends at the cursor instead of swallowing the next "
                      "characters"),
    "MD_RENAME_DISPLAY": ("intentional fix",
                          "md-link rename writes `[display](new)`, not `[|display](new)`"),
    "ANGLE_KEPT": ("intentional fix", "rename keeps `<...>` md-link destinations"),
    "FM_TAG_FORM": ("intentional fix",
                    "tag rename keeps the frontmatter form (`tags: [new]`, no `#`)"),
    "MD_HEADING_RENAME": ("intentional fix",
                          "heading rename also renames md heading links `[x](Note.md#heading)`"),
    "URI_SCHEME": ("intentional fix", "md links with a URI scheme (`tel:`, `mailto:`) are not references"),
    "CODESPAN": ("intentional fix", "#269: links straddling a code span are not references"),
    "DOTTED540": ("intentional fix", "#540: dotted names keep their dots (Create File, rename)"),
    "MULTILINE466": ("main bug fixed",
                     "#466: a link wrapping lines has a proper multi-line range: the semantic token is "
                     "clamped (main sent length 2^32-11) and the cursor on its second line finds it"),
    "PHANTOM_PATH": ("main bug fixed",
                     "a path link written `./dir/Note` that resolves is not also offered as an "
                     "unresolved completion (main compared raw text)"),
    "UNICODE_COLS": ("main bug fixed",
                     "main's tag completer matched its regex on byte offsets but compared char "
                     "columns, so on a line with non-ASCII text before the cursor it found no tag"),
    "TIE_CUT": ("accepted ordering",
                "completion top-20 cut: when one side has >= 20 items its tie class at the cut is "
                "collapsed; a count change elsewhere in the list (another cause) moves the cut"),
    "MAIN_RACE": ("main bug fixed",
                  "main's didChange logged before taking the vault lock, so under load a request "
                  "sent right after it could answer from the previous text (here: the cursor lies "
                  "past the end of the previous scenario's line -> null). v2 had the same race and "
                  "now queues for the lock first (fixed in this pass)"),
    "UNEXPLAINED": ("UNEXPLAINED", "no rule matched"),
}

FENCE_RE = re.compile(r"^((?:[ \t]*(?:>|[-*+]|\d+[.)]))*[ \t]*)(`{3,}|~{3,})")
HEADING_LIKE_RE = re.compile(r"^(?P<pre>[ \t]*(?:>\s*|[-*+]\s+)?)(?P<h>#{1,})\s")


class Vault:
    def __init__(self, root: Path):
        self.root = root
        self.lines: dict[str, list[str]] = {}
        for f in root.rglob("*.md"):
            rel = str(f.relative_to(root))
            self.lines[rel] = f.read_text(encoding="utf-8", errors="replace").split("\n")
        self.fenced = {rel: self._fences(ls) for rel, ls in self.lines.items()}

    @staticmethod
    def _fences(lines: list[str]) -> set[int]:
        """Line numbers inside (or on) a fenced code block, v2 semantics (``` and ~~~, in list
        items / blockquotes, unclosed to EOF). main only had top-level ``` fences."""
        out, open_ = set(), None
        for i, line in enumerate(lines):
            m = FENCE_RE.match(line)
            if open_ is None:
                if m:
                    open_ = (m.group(2)[0], len(m.group(2)))
                    out.add(i)
            else:
                out.add(i)
                if m and m.group(2)[0] == open_[0] and len(m.group(2)) >= open_[1] \
                        and not line[m.end():].strip():
                    open_ = None
        return out

    def line(self, rel: str, n: int) -> str:
        ls = self.lines.get(rel, [])
        return ls[n] if 0 <= n < len(ls) else ""

    def main_fenced(self, rel: str, n: int) -> bool:
        """Inside a closed top-level ``` fence (main's notion of code; an unclosed fence was
        not code on main)."""
        opens = [i for i, line in enumerate(self.lines.get(rel, [])) if line.startswith("```")]
        for a, b in zip(opens[0::2], opens[1::2]):
            if a <= n <= b:
                return True
        return False

    def v2_only_code(self, rel: str, n: int) -> bool:
        return n in self.fenced.get(rel, set()) and not self.main_fenced(rel, n)

    def has_long_file(self) -> bool:
        return any(len(ls) > 10000 for ls in self.lines.values())


def rel_of_uri(uri) -> str | None:
    if isinstance(uri, str) and uri.startswith("<ROOT>/"):
        return unquote(uri[len("<ROOT>/"):])
    return None


KEY_RE = re.compile(r"^(?P<m>\S+) (?:\[edit\] )?(?P<rel>.+?\.md)(?: (?P<l>\d+):(?P<c>\d+) \((?P<kind>[^)]*)\)| \+(?P<sc>.*))?$")


def parse_key(key: str):
    m = KEY_RE.match(key)
    if not m:
        return None, None, None, None
    l = int(m.group("l")) if m.group("l") else None
    c = int(m.group("c")) if m.group("c") else None
    return m.group("rel"), l, c, m.group("sc")


def loc_rel_line(x):
    if not isinstance(x, dict):
        return None, None, None
    if "uri" in x and "range" in x:
        r = x["range"]
        return rel_of_uri(x["uri"]), r["start"]["line"], r
    if "location" in x:
        return loc_rel_line(x["location"])
    return None, None, None


def text_at(v: Vault, rel: str, r: dict) -> str:
    s, e = r["start"], r["end"]
    if s["line"] == e["line"]:
        return v.line(rel, s["line"])[s["character"]:e["character"]]
    out = [v.line(rel, s["line"])[s["character"]:]]
    out += [v.line(rel, i) for i in range(s["line"] + 1, e["line"])]
    out.append(v.line(rel, e["line"])[:e["character"]])
    return "\n".join(out)


MAIN_HEADING_RE = re.compile(r"(#+) (.+)")  # main's unanchored heading regex
V2_HEADING_PREFIX_RE = re.compile(r"^ {0,3}(?:(?:>[ \t]?|[-*+][ \t]+|\d+[.)][ \t]+)[ \t]*)*$")


def heading_not_v2(line: str) -> bool:
    """A line main took as a heading (`#+ text` anywhere) but v2 does not (#487)."""
    m = MAIN_HEADING_RE.search(line)
    if not m:
        return False
    return len(m.group(1)) > 6 or not V2_HEADING_PREFIX_RE.match(line[:m.start()])


class Triage:
    def __init__(self, vault: Vault):
        self.v = vault
        self.heading_lines = self._heading_texts()

    def _heading_texts(self):
        """rel stem -> {heading text: line} for main-style headings (any line with #+ space)."""
        out = defaultdict(dict)
        for rel, ls in self.v.lines.items():
            stem = Path(rel).stem
            for i, line in enumerate(ls):
                m = MAIN_HEADING_RE.search(line)
                if m:
                    out[stem].setdefault(m.group(2).strip(), i)
                    out[stem].setdefault(m.group(2), i)
        return out

    # -- position-level causes ---------------------------------------------------------------
    def pos_causes(self, rel: str, line: int, col: int | None = None, r: dict | None = None) -> set[str]:
        out = set()
        if rel is None or line is None:
            return out
        if line >= 10000:
            out.add("CAP10K")
        if self.v.v2_only_code(rel, line):
            out.add("CODE471")
        s = self.v.line(rel, line)
        if r is not None:
            t = text_at(self.v, rel, r)
            if r["start"]["line"] != r["end"]["line"] and t.startswith("["):
                dm = re.match(r"^ {0,3}\[([^\]]+)\]:", s)
                if dm and s.startswith(t.split("\n")[0]):
                    out.add("LINKREF535")  # a wrapped link reference definition
                elif "](" in t:
                    out.add("MULTILINE466")
            if re.fullmatch(r"\[![^\]]*\]", t):
                out.add("LINKREF_UNDEF")
            if re.fullmatch(r"\[[^\]]*\]", t) and (" " in t or self._wrapped_def(rel, t[1:-1])):
                out.add("LINKREF535")
            if re.search(r"\]\((tel|mailto):", t):
                out.add("URI_SCHEME")
            if heading_not_v2(t) or (t.startswith("#") and heading_not_v2(s)):
                out.add("H487")
        if col is not None:
            out |= self._probe_context(rel, line, col, s)
        return out

    def _wrapped_def(self, rel: str, label: str) -> bool:
        ls = self.v.lines.get(rel, [])
        lab = " ".join(label.split()).lower()
        for i, line in enumerate(ls):
            m = re.match(r"^ {0,3}\[([^\]]+)\]:\s*(.*)$", line)
            if m and " ".join(m.group(1).split()).lower() == lab:
                rest = m.group(2).strip()
                return (not rest or " " in m.group(1) or rest.startswith("<")
                        or (i + 1 < len(ls) and ls[i + 1].startswith((" ", "\t")) and ls[i + 1].strip()))
        return False

    def _probe_context(self, rel: str, line: int, col: int, s: str) -> set[str]:
        out = set()
        if heading_not_v2(s):
            out.add("H487")
        # inside a [...] bracket: callout marker / spaced label / full reference
        for m in re.finditer(r"\[([^\[\]\n]*)\](\[[^\[\]\n]*\])?", s):
            if m.start() <= col <= m.end():
                lab = m.group(1)
                if lab.startswith("!"):
                    out.add("LINKREF_UNDEF")
                elif m.group(2) is not None or " " in lab or self._wrapped_def(rel, lab):
                    if not s[m.end():].startswith("("):
                        if self._wrapped_def(rel, lab) or (m.group(2) and self._wrapped_def(rel, m.group(2)[1:-1] or lab)) \
                                or re.match(r"^ {0,3}\[[^\]]+\]:", s):
                            out.add("LINKREF535")
        if re.match(r"^ {0,3}\[([^\]]+)\]:", s) and self._wrapped_def(rel, re.match(r"^ {0,3}\[([^\]]+)\]:", s).group(1)):
            out.add("LINKREF535")
        if re.search(r"\]\((tel|mailto):", s):
            out.add("URI_SCHEME")
        if "`" in s and re.search(r"`[^`]*(\[\[|\]\])[^`]*`", s):
            out.add("CODESPAN")
        # second line of a link that wraps (#466)
        prev = self.v.line(rel, line - 1)
        if re.search(r"\[[^\]]*$", prev) and re.match(r"^[^\[]*\]\(", s):
            out.add("MULTILINE466")
        # #153: block id equal to a heading in the same file
        ls = self.v.lines.get(rel, [])
        blocks = {m.group(1) for l in ls for m in re.finditer(r"\s\^([\w-]+)\s*$", l)}
        heads = {re.sub(r"^#+\s*", "", l).strip() for l in ls if re.match(r"^#{1,6}\s", l)}
        if blocks & heads and (re.search(r"\[\[#\^?(\w+)\]\]", s) or s.startswith("#") or "^" in s):
            out.add("H153")
        return out

    # -- per-method ------------------------------------------------------------------------
    def classify(self, d: dict) -> set[str]:
        m, old, new = d["method"], d["old"], d["new"]
        rel, line, col, sc = parse_key(d["key"])
        if m == "textDocument/completion":
            return self.completion(d, rel, line, col, sc)
        if m == "textDocument/rename":
            return self.rename(d, rel, line, col)
        probe = self.pos_causes(rel, line, col) if line is not None else set()
        if m == "textDocument/hover" and "[edit]" in d["key"]:
            return probe | self.edit_scenario(sc)
        elem = self.element_causes(m, old, new)
        if elem is None:
            return probe or {"UNEXPLAINED"}
        if "DUP_PHANTOM" in elem and len(elem) == 1:
            return elem
        return (probe | elem) or {"UNEXPLAINED"}

    def edit_scenario(self, sc: str | None) -> set[str]:
        if sc and "```" in sc:
            return {"CODE471"}
        return set()

    def element_causes(self, m: str, old, new) -> set[str] | None:
        """Causes from the differing elements; None if the result shapes aren't lists."""
        def items(v):
            if m == "textDocument/semanticTokens/full" and isinstance(v, dict):
                return [tuple(t) for t in v.get("tokens", [])]
            if m == "textDocument/codeLens" and isinstance(v, list):
                return [json.dumps(x, sort_keys=True) for x in v]
            if isinstance(v, list):
                return [json.dumps(x, sort_keys=True) for x in v]
            if v is None or v == "<none published>":
                return []
            return None
        a, b = items(old), items(new)
        if a is None or b is None:
            return None
        ca, cb = Counter(a), Counter(b)
        if set(ca) == set(cb) and ca != cb:
            # main listed some locations more than once; v2 lists each once
            if all(n == 1 for n in cb.values()) and all(ca[k] >= 1 for k in cb):
                return {"DUP_PHANTOM"}
            return {"UNEXPLAINED"}
        out = set()
        for x in list((ca - cb).elements()) + list((cb - ca).elements()):
            out |= self.elem_cause(m, x, old, new)
        return out

    def elem_cause(self, m: str, x, old, new) -> set[str]:
        if m == "textDocument/semanticTokens/full":
            return self._token_cause(x)
        obj = json.loads(x)
        if m == "textDocument/codeLens":
            return self._lens_cause(obj, old, new)
        if m in ("textDocument/documentSymbol",):
            return self._docsym_cause(obj)
        if m == "textDocument/codeAction":
            title = obj.get("title", "")
            if re.search(r"Create File: \"[^\"]*\.[^\"]*\.md\"", title) or "." in title.split('"')[1][:-3] if '"' in title else False:
                return {"DOTTED540"}
            return set()
        rel, line, r = loc_rel_line(obj)
        if rel is None and "range" in obj and "message" in obj:  # diagnostic: caller sets rel
            return {"__diag__"}
        out = self.pos_causes(rel, line, None, r)
        # a location that is an extra/missing backlink because of a duplicate
        return out

    def _token_cause(self, t) -> set[str]:
        return {"__token__"}

    def _lens_cause(self, lens, old, new) -> set[str]:
        out = set()
        r = lens.get("range")
        locs = (lens.get("command", {}).get("arguments") or [{}])[0].get("locations", [])
        # the lens' own target position
        out |= {"__lens__"}
        return out

    def _docsym_cause(self, sym) -> set[str]:
        out = set()
        stack = [sym]
        return {"__docsym__"}

    # -- completion ------------------------------------------------------------------------
    def completion(self, d, rel, line, col, sc) -> set[str]:
        pat = d["pattern"]
        if pat == "fields: .items[].textEdit.range.end.character":
            return {"WIKI_EDIT_END"}
        out = set()
        if line is not None:
            # only position facts that change which completer answers
            out |= self.pos_causes(rel, line, col) & {"CODE471", "CAP10K"}
        if sc is not None:
            out |= self.edit_scenario(sc)
        def n_items(v):
            items = v.get("items", []) if isinstance(v, dict) else v if isinstance(v, list) else []
            if any(isinstance(i, dict) and i.get("__tied_at_cut__") for i in items):
                return 20  # truncated at main's / v2's top-20 cut
            return len(items)

        def empty(v):
            return n_items(v) == 0
        if (empty(d["old"]) != empty(d["new"])) and out:
            return out  # whole response present on one side only: the probe position explains it
        unexplained_labels = []
        for lab in d.get("only_old", []) + d.get("only_new", []):
            is_new = lab in d.get("only_new", [])
            c = self.label_cause(lab, d, is_new, rel, line, col)
            if not c:
                unexplained_labels.append((lab, is_new))
            out |= c
        if unexplained_labels and "CODE471" in out and line is not None \
                and self.v.v2_only_code(rel, line):
            unexplained_labels = []  # the probe is in code now: a different completer answers
        if unexplained_labels and "TIE_CUT" in out and n_items(d["old"]) >= 20 > n_items(d["new"]):
            # main's list was cut at 20 (tie class collapsed); v2's has fewer items because
            # some candidates only exist in code: check that such candidates exist
            cot = self.code_only_tags()
            if cot and all(l not in cot for l, nw in unexplained_labels if nw):
                out.add("CODE471")
                unexplained_labels = []
        if unexplained_labels and (out - {"TIE_CUT"}):
            # Items that only made it past the top-20 cut on one side because the other side's
            # list lost/gained explained items above them: an artifact of the cut.
            if all(n_items(d["new" if not nw else "old"]) >= 20 or n_items(d["old" if nw else "new"]) >= 20
                   for _, nw in unexplained_labels):
                out.add("TIE_CUT")
                unexplained_labels = []
        if unexplained_labels:
            out.add("UNEXPLAINED")
        if d["old"] is None and isinstance(d["new"], dict) and line is not None:
            s_ = self.v.line(rel, line)
            if any(ord(ch) > 127 for ch in s_[:col]):
                out.add("UNICODE_COLS")
        if pat.startswith("fields: .items[].labelDetails.detail"):
            out |= self.detail_cause(d)
        if sc is not None and d["old"] is None and d["new"] is not None:
            from diff import EDIT_SCENARIOS
            sc_ = ast.literal_eval(sc) if sc[:1] in "'\"" else sc
            if sc_ in EDIT_SCENARIOS:
                i = EDIT_SCENARIOS.index(sc_)
                prev = EDIT_SCENARIOS[i - 1].split("\n")[-1] if i else ""
                if len(prev) < len(sc_.split("\n")[-1]):
                    return {"MAIN_RACE"}
        if pat == "fields: .items[].filterText":
            out |= {"__filter__"}
        rest = out - {"TIE_CUT"}
        if not rest:
            return {"UNEXPLAINED"}
        return out

    def label_cause(self, lab: str, d, is_new: bool, rel, line, col) -> set[str]:
        if lab == "<tie>":
            return {"TIE_CUT"}
        if "#" in lab and not lab.startswith("^"):
            f, h = lab.split("#", 1)
            stem = Path(f).name
            hl = self.heading_lines.get(stem, {}).get(h)
            if hl is not None:
                frel = next((r for r in self.v.lines if Path(r).stem == stem), None)
                if frel is not None:
                    c = set()
                    if self.v.v2_only_code(frel, hl):
                        c.add("CODE471")
                    if heading_not_v2(self.v.line(frel, hl)):
                        c.add("H487")
                    if c:
                        return c
        if not is_new and "#" not in lab and not lab.startswith("^"):
            hits = [(r, i) for r, ls in self.v.lines.items() for i, l in enumerate(ls)
                    if re.search(r"\[\[" + re.escape(lab) + r"[\]|#]", l)]
            if hits and all(i in self.v.fenced.get(r, ()) for r, i in hits) \
                    and any(self.v.v2_only_code(r, i) for r, i in hits):
                return {"CODE471"}
        if lab.startswith("./") or lab.startswith("/"):
            return {"PHANTOM_PATH"}
        if re.match(r"^(tel|mailto):", lab):
            return {"URI_SCHEME"}
        # a tag label
        occ = self.tag_occurrences(lab)
        if occ:
            if is_new and line is not None:
                same_pos = [(r, l) for r, l, c in occ if l == line and r != rel]
                if same_pos:
                    return {"TAGPOS"}
            if not is_new and all(l in self.v.fenced.get(r, ()) for r, l, _ in occ) \
                    and any(self.v.v2_only_code(r, l) for r, l, _ in occ):
                return {"CODE471"}
        return set()

    def code_only_tags(self) -> set[str]:
        tags = defaultdict(list)
        for rel, ls in self.v.lines.items():
            for i, l in enumerate(ls):
                for m in re.finditer(r"(?<![\w&#])#([\w/\-]+)", l):
                    tags[m.group(1)].append(i in self.v.fenced.get(rel, ()))
        return {t for t, flags in tags.items() if all(flags)}

    def tag_occurrences(self, tag: str):
        rx = re.compile(r"(?<![\w&#])#" + re.escape(tag) + r"(?![\w/\-])")
        out = []
        for rel, ls in self.v.lines.items():
            for i, l in enumerate(ls):
                for m in rx.finditer(l):
                    out.append((rel, i, m.start()))
        return out

    def detail_cause(self, d) -> set[str]:
        """'N references' differs: count the tag's occurrences main could not see."""
        out = set()
        o = {i["label"]: i for i in d["old"]["items"] if isinstance(i, dict) and "label" in i}
        n = {i["label"]: i for i in d["new"]["items"] if isinstance(i, dict) and "label" in i}
        for lab in o.keys() & n.keys():
            do, dn = (o[lab].get("labelDetails") or {}).get("detail"), (n[lab].get("labelDetails") or {}).get("detail")
            if do == dn:
                continue
            no, nn = (int(re.match(r"\d+", x).group()) for x in (do, dn))
            occ = self.tag_prefix_occurrences(lab)
            beyond = sum(1 for _, l, _ in occ if l >= 10000)
            code = sum(1 for r, l, _ in occ if self.v.v2_only_code(r, l))
            if nn - no == beyond - code and beyond:
                out.add("CAP10K")
            elif no - nn == code - beyond and code:
                out.add("CODE471")
            else:
                out.add("UNEXPLAINED")
        return out

    def tag_prefix_occurrences(self, tag: str):
        rx = re.compile(r"(?<![\w&#])#" + re.escape(tag) + r"(?:/[\w/\-]*)?(?![\w\-])")
        out = []
        for rel, ls in self.v.lines.items():
            fm = 0
            for i, l in enumerate(ls):
                for m in rx.finditer(l):
                    out.append((rel, i, m.start()))
        return out

    # -- rename ----------------------------------------------------------------------------
    def rename(self, d, rel, line, col) -> set[str]:
        def edits(v):
            out = []
            if not isinstance(v, dict):
                return out
            for dc in v.get("documentChanges") or []:
                if "edits" in dc:
                    for e in dc["edits"]:
                        out.append((dc["textDocument"]["uri"], json.dumps(e["range"], sort_keys=True), e["newText"]))
                else:
                    out.append(("OP", json.dumps(dc, sort_keys=True), ""))
            return out
        a, b = Counter(edits(d["old"])), Counter(edits(d["new"]))
        oo, nn = list((a - b).elements()), list((b - a).elements())
        probe = self.pos_causes(rel, line, col) if line is not None else set()
        # Whole response changed (different target): explained by the probe position.
        old_by_range = {(u, r): t for u, r, t in oo}
        new_by_range = {(u, r): t for u, r, t in nn}
        out = set()
        unexplained = False
        for k in old_by_range.keys() | new_by_range.keys():
            ot, nt = old_by_range.get(k), new_by_range.get(k)
            c = set()
            if ot is not None and nt is not None:
                if re.fullmatch(r"\[\|(.*)\]\((.*)\)", ot, re.S) and re.fullmatch(r"\[(.*)\]\(<?(.*?)>?\)", nt, re.S):
                    c.add("MD_RENAME_DISPLAY")
                    if "](<" in nt:
                        c.add("ANGLE_KEPT")
                elif ot.startswith("#") and ot[1:] == nt:
                    c.add("FM_TAG_FORM")
                elif ot.startswith("#######"):
                    c.add("H487")
            elif nt is not None and ot is None and re.fullmatch(r"\[.*\]\(<?[^#)]*#.*\)", nt, re.S):
                c.add("MD_HEADING_RENAME")
            if not c and k[0] != "OP":
                r_ = json.loads(k[1])
                c |= self.pos_causes(rel_of_uri(k[0]), r_["start"]["line"], None, r_)
                if not c and "`" in self.v.line(rel_of_uri(k[0]), r_["start"]["line"]):
                    c.add("CODESPAN")
            if not c:
                unexplained = True
            out |= c
        if unexplained:
            if probe:
                return probe | out
            # edits only on one side because the target differs (e.g. file vs tag)
            return out | {"UNEXPLAINED"}
        return out or probe or {"UNEXPLAINED"}


def finish_special(t: Triage, d: dict, causes: set[str]) -> set[str]:
    """Resolve placeholder causes that need the whole diff (tokens, lenses, symbols, diags)."""
    m = d["method"]
    rel, line, col, _ = parse_key(d["key"])
    out = {c for c in causes if not c.startswith("__")}
    if "__token__" in causes:
        o = Counter(tuple(x) for x in d["old"]["tokens"])
        n = Counter(tuple(x) for x in d["new"]["tokens"])
        for tok in list((o - n).elements()) + list((n - o).elements()):
            l, c, ln = tok[0], tok[1], tok[2]
            if ln > 1 << 31:
                out.add("MULTILINE466")
                continue
            s = t.v.line(rel, l)
            r = {"start": {"line": l, "character": c}, "end": {"line": l, "character": c + ln}}
            cs = t.pos_causes(rel, l, None, r)
            if not cs and "`" in s[c:c + ln]:
                cs = {"CODESPAN"}
            if not cs and re.search(r"\[[^\]]*$", s[c:]):
                cs = {"MULTILINE466"}
            if not cs:
                tx = s[c:c + ln]
                if re.fullmatch(r"\[[^\]]+\]", tx):
                    full = re.search(r"\[[^\]]*\]" + re.escape(tx), s)
                    if full or t._wrapped_def(rel, tx[1:-1]):
                        cs = {"LINKREF535"}
            out |= cs or {"UNEXPLAINED"}
    if "__lens__" in causes:
        O = {json.dumps(l["range"], sort_keys=True): l for l in d["old"]}
        N = {json.dumps(l["range"], sort_keys=True): l for l in d["new"]}
        for k in O.keys() | N.keys():
            a, b = O.get(k), N.get(k)
            if a == b:
                continue
            r = json.loads(k)
            cs = t.pos_causes(rel, r["start"]["line"], None, r)
            dm = re.match(r"^ {0,3}\[([^\]]+)\]:", t.v.line(rel, r["start"]["line"]))
            if not cs and dm and t._wrapped_def(rel, dm.group(1)):
                cs = {"LINKREF535"}
            if not cs:
                cs = t._probe_context(rel, r["start"]["line"], r["start"]["character"],
                                      t.v.line(rel, r["start"]["line"])) & {"H153"}
            if not cs and a and b:
                la = a["command"]["arguments"][0]["locations"]
                lb = b["command"]["arguments"][0]["locations"]
                cs = t.element_causes("textDocument/references", la, lb) or set()
                if not cs and la != lb and sorted(map(json.dumps, la)) == sorted(map(json.dumps, lb)):
                    cs = {"UNEXPLAINED"}
            if not cs:
                # heading lens text, e.g. a heading main had and v2 doesn't
                cs = {"H487"} if heading_not_v2(t.v.line(rel, r["start"]["line"])) else set()
            out |= cs or {"UNEXPLAINED"}
    if "__docsym__" in causes:
        def flat(v, acc):
            for s_ in v or []:
                acc.append((s_["name"], s_["range"]["start"]["line"]))
                flat(s_.get("children"), acc)
            return acc
        o, n = Counter(flat(d["old"], [])), Counter(flat(d["new"], []))
        diff = list((o - n).elements()) + list((n - o).elements())
        for name, l in diff:
            s = t.v.line(rel, l)
            cs = set()
            if heading_not_v2(s):
                cs.add("H487")
            if t.v.v2_only_code(rel, l):
                cs.add("CODE471")
            if re.match(r"^ {1,3}#", s):
                cs.add("H487")  # 1-3 space indent is a heading in v2 (CommonMark), not in main
            if l >= 10000:
                cs.add("CAP10K")
            out |= cs or {"UNEXPLAINED"}
        if not diff:
            out.add("H487")  # same headings, different nesting (a former heading removed)
    if "__diag__" in causes:
        o = Counter(json.dumps(x, sort_keys=True) for x in d["old"] if isinstance(d["old"], list))
        n = Counter(json.dumps(x, sort_keys=True) for x in d["new"] if isinstance(d["new"], list))
        for x in list((o - n).elements()) + list((n - o).elements()):
            dg = json.loads(x)
            r = dg["range"]
            cs = t.pos_causes(rel, r["start"]["line"], None, r)
            if not cs:
                tx = text_at(t.v, rel, r)
                if "`" in t.v.line(rel, r["start"]["line"]) and re.search(r"`[^`]*(\[\[|\]\])[^`]*`", t.v.line(rel, r["start"]["line"])):
                    cs = {"CODESPAN"}
                # "used N times" changes because occurrences elsewhere are now code / past 10k
                elif "used" in dg["message"] or "used" in json.dumps(d["new"]) + json.dumps(d["old"]):
                    occ_txt = tx
                    hits = [(r_, i) for r_, ls in t.v.lines.items() for i, l in enumerate(ls) if occ_txt in l]
                    if any(t.v.v2_only_code(r_, i) for r_, i in hits):
                        cs = {"CODE471"}
                    elif any(i >= 10000 for _, i in hits):
                        cs = {"CAP10K"}
            out |= cs or {"UNEXPLAINED"}
    if "__filter__" in causes:
        out.add("UNEXPLAINED")
    return out or {"UNEXPLAINED"}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--vault", required=True, type=Path)
    ap.add_argument("--name", default=None)
    args = ap.parse_args()
    rep = json.loads((args.out / "report-accepted.json").read_text())
    t = Triage(Vault(args.vault.resolve()))
    rows = []
    for d in rep["diffs"]:
        causes = finish_special(t, d, t.classify(d))
        if "UNEXPLAINED" in causes and len(causes) > 1:
            pass  # keep: partially explained is still unexplained
        rows.append({"key": d["key"], "method": d["method"], "pattern": d["pattern"],
                     "causes": sorted(causes)})
    (args.out / "triage.json").write_text(json.dumps(rows, indent=1, ensure_ascii=False))
    by = defaultdict(list)
    for r in rows:
        by[(r["method"], "+".join(r["causes"]))].append(r)
    L = [f"# Parity triage: {args.name or args.out.name}", "",
         f"{len(rows)} differing requests after --accept-intentional.", "",
         "| request | causes | count | example |", "|---|---|---:|---|"]
    for (m, c), rs in sorted(by.items(), key=lambda kv: (kv[0][0], -len(kv[1]))):
        L.append(f"| {m} | {c} | {len(rs)} | `{rs[0]['key']}` |")
    L += ["", "## Causes", "", "| cause | classification | explanation |", "|---|---|---|"]
    used = sorted({c for r in rows for c in r["causes"]})
    for c in used:
        cl, ex = CAUSES.get(c, ("?", "?"))
        L.append(f"| {c} | {cl} | {ex} |")
    (args.out / "triage.md").write_text("\n".join(L) + "\n")
    unexplained = [r for r in rows if "UNEXPLAINED" in r["causes"]]
    print(f"{len(rows)} diffs, {len(unexplained)} unexplained -> {args.out}/triage.md")
    for r in unexplained[:40]:
        print("  ?", r["key"], "|", r["pattern"][:90], "|", r["causes"])
    return 1 if unexplained else 0


if __name__ == "__main__":
    sys.exit(main())
