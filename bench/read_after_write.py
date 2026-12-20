#!/usr/bin/env python3
"""Read-after-write check: is a request sent right after didChange answered from the new text?

    python3 bench/read_after_write.py BINARY VAULT NOTE [--n 20] [--delay 0]

Opens NOTE, waits for the index, then N times: didChange that appends a `[[a` line at a new
line index (i + 2 blank lines after the original text), and immediately (or after --delay s) a
completion at the end of that line. A server that answers from the previous text finds no such
line and returns null / no items. Prints how many of the N completions came back empty.
"""

from __future__ import annotations

import argparse
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tests" / "parity"))
from lsp_client import CLIENT_CAPABILITIES, LspClient, isolated_env  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("vault")
    ap.add_argument("note", help="note path relative to the vault")
    ap.add_argument("--n", type=int, default=20)
    ap.add_argument("--delay", type=float, default=0.0, help="sleep between didChange and completion")
    args = ap.parse_args()
    vault = Path(args.vault).resolve()
    with tempfile.TemporaryDirectory(prefix="moxide-raw-home-") as home:
        c = LspClient([str(Path(args.binary).resolve())], cwd=str(vault), env=isolated_env(home))
        try:
            c.initialize(str(vault), CLIENT_CAPABILITIES)
            c.notify("initialized", {})
            p = vault / args.note
            text = p.read_text(encoding="utf-8")
            uri = c.did_open(str(p), text)
            c.request("workspace/symbol", {"query": "zzzz"}, timeout=600)  # waits for the index
            time.sleep(2)
            empty = []
            for i in range(args.n):
                doc = text.rstrip("\n") + "\n" * (i + 2) + f"[[a{i % 3}\n"
                c.did_change(uri, doc, i + 2)
                if args.delay:
                    time.sleep(args.delay)
                line = doc.count("\n") - 1
                r = c.request("textDocument/completion", {
                    "textDocument": {"uri": uri},
                    "position": {"line": line, "character": len(f"[[a{i % 3}")}}, timeout=600)
                items = r.get("items", []) if isinstance(r, dict) else (r or [])
                if not items:
                    empty.append(i)
                time.sleep(0.4)
            print(f"{len(empty)}/{args.n} completions sent right after didChange came back empty "
                  f"(iterations {empty})")
        finally:
            c.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
