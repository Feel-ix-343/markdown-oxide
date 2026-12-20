#!/usr/bin/env python3
"""LSP-over-stdio benchmark for markdown-oxide binaries (stdlib only).

    python3 bench/bench.py --bin old=target-harness/old-target/release/markdown-oxide \\
        --bin new=target/release/markdown-oxide \\
        --vault 10k=target-harness/vault-10k [--vault e2e=PATH ...] [--reps 3] [--out DIR]

Per (binary, vault) it starts a fresh server `--reps` times (default 3) and reports the median of
each metric across runs. The OS page cache is warm (dropping caches needs root): the first run
of each vault is preceded by an untimed warm-up read of every file.

Metrics (all wall-clock, measured in this client):

  init_ms           initialize request -> initialize response. main indexes synchronously inside
                    initialize; v2 replies at once and indexes in the background.
  first_hover_ms    cold "first answer": initialize sent, then (without waiting for the index)
  first_completion_ms  initialized + didOpen(typical note) + hover + completion; time from the
                    initialize request to each response.
  full_index_ms     time from the initialize request to the end of the indexing work-done
                    progress (a `$/progress` begin whose title contains "Indexing vault", then
                    `end`). A server that sends no such progress (main) is taken to be fully indexed
                    when initialize returns, so full_index_ms = init_ms.
  server_index_ms   the server's own "Vault Construction took N ms" log line (if it logs one).
  ws_symbols / hub_refs   proxy check that the whole vault is indexed: workspace/symbol "" result
                    count, and references (from a link to it) to the most-linked note (main truncates files at 10,000
                    lines, so its counts can be lower on vaults with huge notes).
  reindex_typical_ms / reindex_huge_ms   didChange that inserts a new link near the top of the
                    typical / the largest note -> first textDocument/definition on that new link that
                    resolves (definition is re-sent until it resolves). Median over --edits edits.
  diag_after_edit_ms  didChange -> next publishDiagnostics for that file (main debounces 300 ms).
  completion_p50/p95_ms  completion at the end of `[[prefix` / `#prefix` lines (several prefixes),
                    on the fully indexed vault, --samples requests.
  hover_p50/p95_ms  hover on existing links of the typical note, --samples requests.
  rss_after_index_mb  VmHWM once the index is built and the first diagnostics have settled, before
                    the workspace/symbol "" proxy query (whose huge response dominates peak_rss_mb).
  peak_rss_mb       VmHWM of the server process at the end of the run.
  completion_by_prefix (json only)  per completion line: p50/max latency and item count.
  load_before/after os.getloadavg() at the start and end of each rep (the host is shared).
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import statistics
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tests" / "parity"))
from lsp_client import CLIENT_CAPABILITIES, LspClient, isolated_env, path_to_uri  # noqa: E402

INDEX_PROGRESS_TITLE = "Indexing vault"
COMPLETION_LINES = ["[[", "[[a", "[[Fun", "[[alpha be", "[[Sheaf limit 1", "[[Huge", "[[zzqx",
                    "[[Functor#", "#", "#alp", "#kappa/gr"]
WIKILINK = re.compile(r"\[\[([^\]\|#\n]+)[^\]\n]*\]\]")


def pct(xs: list[float], p: float) -> float | None:
    if not xs:
        return None
    xs = sorted(xs)
    k = (len(xs) - 1) * p
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def ms(x: float | None) -> float | None:
    return None if x is None else round(x * 1000, 2)


class VaultInfo:
    def __init__(self, root: Path):
        self.root = root.resolve()
        files = [p for p in self.root.rglob("*.md")
                 if not any(part.startswith(".") for part in p.relative_to(self.root).parts)]
        sizes = sorted((p.stat().st_size, str(p)) for p in files)
        self.n_files = len(files)
        self.total_bytes = sum(s for s, _ in sizes)
        # typical: the median-size note that contains at least one wikilink
        mid = len(sizes) // 2
        cands = sorted(range(len(sizes)), key=lambda i: abs(i - mid))
        self.typical = None
        for i in cands[:200]:
            p = Path(sizes[i][1])
            if WIKILINK.search(p.read_text(encoding="utf-8", errors="replace")):
                self.typical = p
                break
        self.typical = self.typical or Path(sizes[mid][1])
        self.huge = Path(sizes[-1][1])
        self.huge_lines = self.huge.read_text(encoding="utf-8", errors="replace").count("\n")
        # most-linked note name (for the references proxy) from a sample of files
        counts: dict[str, int] = {}
        stems = {p.stem.lower(): p for p in files}
        for p in files[:: max(1, len(files) // 2000)]:
            for m in WIKILINK.finditer(p.read_text(encoding="utf-8", errors="replace")):
                k = m.group(1).strip().split("/")[-1].lower()
                if k in stems:
                    counts[k] = counts.get(k, 0) + 1
        self.hub = stems[max(counts, key=counts.get)] if counts else self.typical
        # a link to the hub (file, position) to ask references from
        self.hub_link = None
        hk = self.hub.stem.lower()
        for p in files[:: max(1, len(files) // 2000)]:
            t = p.read_text(encoding="utf-8", errors="replace")
            for m in WIKILINK.finditer(t):
                if m.group(1).strip().split("/")[-1].lower() == hk:
                    line = t.count("\n", 0, m.start())
                    col = m.start() - (t.rfind("\n", 0, m.start()) + 1) + 3
                    self.hub_link = (p, {"line": line, "character": col})
                    break
            if self.hub_link:
                break
        # an existing note to link to in edits
        self.link_target = self.hub.stem

    def warm(self) -> None:
        for p in self.root.rglob("*.md"):
            try:
                p.read_bytes()
            except OSError:
                pass


def wait_index_end(c: LspClient, timeout: float) -> float | None:
    """Monotonic timestamp of the end of the "Indexing vault" progress, or None if the server never
    began one (checked briefly after initialize)."""
    began = c.wait_for(lambda: _progress_begun(c), 0.3)
    if not began:
        return None
    c.wait_for(lambda: c.progress_end_time(INDEX_PROGRESS_TITLE) is not None, timeout)
    return c.progress_end_time(INDEX_PROGRESS_TITLE)


def _progress_begun(c: LspClient) -> bool:
    for _, n in list(c.notifications):
        if n.get("method") == "$/progress":
            v = n["params"].get("value") or {}
            if v.get("kind") == "begin" and INDEX_PROGRESS_TITLE in v.get("title", ""):
                return True
    return False


def link_positions(text: str, limit: int) -> list[dict]:
    out = []
    for m in WIKILINK.finditer(text):
        line = text.count("\n", 0, m.start())
        col = m.start() - (text.rfind("\n", 0, m.start()) + 1) + 3
        out.append({"line": line, "character": col})
        if len(out) >= limit:
            break
    return out


def reindex_series(c: LspClient, path: Path, text: str, target: str, n: int, version0: int,
                   timeout: float, budget: float = 1e9,
                   req_timeout: float = 900.0) -> tuple[list[float], list[float], int]:
    """Insert a new line with a link at line 2 (inside main's 10k-line cap) n times; return
    (didChange -> resolving definition latencies, didChange -> diagnostics latencies, version)."""
    uri = path_to_uri(path)
    lines = text.split("\n")
    re_lat, diag_lat = [], []
    v = version0
    t_series = time.monotonic()
    for i in range(n):
        if i >= 3 and time.monotonic() - t_series > budget:
            break
        new_line = f"edit {i} [[{target}]] marker{i}"
        doc = "\n".join(lines[:2] + [new_line] + lines[2:])
        pos = {"line": 2, "character": len(f"edit {i} [[") + 1}
        v += 1
        n_diag = sum(1 for _, u, _ in c.diag_events if u == uri)
        t0 = time.monotonic()
        c.did_change(uri, doc, v)
        ok = False
        while time.monotonic() - t0 < timeout:
            # a slow server answers late rather than never: wait for the answer (req_timeout), and
            # only stop re-sending once `timeout` has passed
            r = c.request("textDocument/definition", {"textDocument": {"uri": uri}, "position": pos},
                          timeout=req_timeout, raw=True)
            if r.get("result"):
                ok = True
                break
        if ok:
            re_lat.append(time.monotonic() - t0)
        if c.wait_for(lambda: sum(1 for _, u, _ in c.diag_events if u == uri) > n_diag, timeout):
            first = [t for t, u, _ in c.diag_events if u == uri][n_diag]
            diag_lat.append(first - t0)
        time.sleep(0.05)
    # restore
    v += 1
    c.did_change(uri, text, v)
    return re_lat, diag_lat, v


def run_once(binary: str, vault: VaultInfo, args, home: str) -> dict:
    res: dict = {"load_before": [round(x, 1) for x in os.getloadavg()]}
    t_start = time.monotonic()

    def phase(name: str) -> None:
        if args.verbose:
            print(f"    [{time.monotonic() - t_start:8.2f}s] {name}", file=sys.stderr, flush=True)
    c = LspClient([binary], cwd=str(vault.root), env=isolated_env(home))
    try:
        typical_text = vault.typical.read_text(encoding="utf-8")
        phase("initialize")
        t_init0 = time.monotonic()
        init_rid = c.send_request("initialize", {
            "processId": os.getpid(), "clientInfo": {"name": "moxide-bench"},
            "rootUri": path_to_uri(vault.root), "rootPath": str(vault.root),
            "workspaceFolders": [{"uri": path_to_uri(vault.root), "name": vault.root.name}],
            "capabilities": CLIENT_CAPABILITIES})
        t_init1, init_msg = c.wait_response(init_rid, args.timeout)
        res["init_ms"] = ms(t_init1 - t_init0)
        if "error" in init_msg:
            raise RuntimeError(f"initialize failed: {init_msg['error']}")
        c.notify("initialized", {})
        uri = c.did_open(str(vault.typical), typical_text)
        pos = (link_positions(typical_text, 1) or [{"line": 0, "character": 1}])[0]
        hid = c.send_request("textDocument/hover", {"textDocument": {"uri": uri}, "position": pos})
        cid = c.send_request("textDocument/completion", {
            "textDocument": {"uri": uri}, "position": {"line": pos["line"], "character": pos["character"]},
            "context": {"triggerKind": 1}})
        th, _ = c.wait_response(hid, args.timeout)
        tc, _ = c.wait_response(cid, args.timeout)
        res["first_hover_ms"] = ms(th - t_init0)
        res["first_completion_ms"] = ms(tc - t_init0)

        phase("wait index end")
        t_end = wait_index_end(c, args.timeout)
        res["index_progress"] = t_end is not None
        res["full_index_ms"] = ms((t_end if t_end is not None else t_init1) - t_init0)

        # let the initial diagnostics pass (and any post-index work) settle
        c.wait_diagnostics_quiet([uri], quiet=0.5, timeout=args.timeout, settle=5)

        # the server's own log line ("Vault Construction took Nms", both servers), if any
        res["server_index_ms"] = None
        for _, n in list(c.notifications):
            if n.get("method") == "window/logMessage":
                m_ = re.search(r"Vault Construction took (\d+)\s*ms", n["params"].get("message", ""))
                if m_:
                    res["server_index_ms"] = float(m_.group(1))
        # memory of the index itself, before the proxy queries below (workspace/symbol "" builds a
        # response of every heading/tag/block in the vault, which dominates the final peak)
        rss = c.peak_rss_kb()
        res["rss_after_index_mb"] = round(rss / 1024, 1) if rss else None
        phase("workspace/symbol")
        r = c.request("workspace/symbol", {"query": ""}, timeout=args.timeout, raw=True)
        res["ws_symbols"] = len(r.get("result") or [])
        phase("references")
        if vault.hub_link:
            lp, lpos = vault.hub_link
            hub_uri = c.did_open(str(lp)) if lp != vault.typical else uri
            r = c.request("textDocument/references", {"textDocument": {"uri": hub_uri}, "position": lpos,
                                                      "context": {"includeDeclaration": False}},
                          timeout=args.timeout, raw=True)
            res["hub_refs"] = len(r.get("result") or [])
            if hub_uri != uri:
                c.wait_diagnostics_quiet([hub_uri], quiet=0.5, timeout=args.timeout, settle=3)
                c.notify("textDocument/didClose", {"textDocument": {"uri": hub_uri}})

        phase("reindex typical")
        # re-index on edit
        v = 1
        re_lat, d_lat, v = reindex_series(c, vault.typical, typical_text, vault.link_target,
                                          args.edits, v, args.edit_timeout, args.phase_budget, args.timeout)
        res["reindex_typical_n"] = len(re_lat)
        res["reindex_typical_ms"] = ms(statistics.median(re_lat)) if re_lat else None
        res["reindex_typical_p95_ms"] = ms(pct(re_lat, 0.95))
        res["diag_after_edit_ms"] = ms(statistics.median(d_lat)) if d_lat else None
        phase("open huge")
        huge_text = vault.huge.read_text(encoding="utf-8")
        huge_uri = c.did_open(str(vault.huge), huge_text)
        c.wait_diagnostics_quiet([huge_uri], quiet=0.5, timeout=args.timeout, settle=3)
        phase("reindex huge")
        re_h, d_h, _ = reindex_series(c, vault.huge, huge_text, vault.link_target,
                                      max(3, args.edits // 2), 1, args.edit_timeout, args.phase_budget, args.timeout)
        res["reindex_huge_n"] = len(re_h)
        res["reindex_huge_ms"] = ms(statistics.median(re_h)) if re_h else None
        res["diag_after_edit_huge_ms"] = ms(statistics.median(d_h)) if d_h else None
        c.notify("textDocument/didClose", {"textDocument": {"uri": huge_uri}})
        c.wait_diagnostics_quiet([uri], quiet=0.5, timeout=args.timeout, settle=2)

        phase("completion")
        # completion latency on the full index
        doc = typical_text.rstrip("\n") + "\n\n" + "\n\n".join(COMPLETION_LINES) + "\n"
        v += 1
        c.did_change(uri, doc, v)
        dl = doc.split("\n")
        cpos = [{"line": i, "character": len(s)} for i, s in enumerate(dl) if s in COMPLETION_LINES]
        # barrier: v2 may answer a request sent right after didChange from the previous text
        # (bench/read_after_write.py), so wait until the appended `#` line completes
        hash_pos = next(p for p in cpos if dl[p["line"]] == "#")
        t_bar = time.monotonic()
        while time.monotonic() - t_bar < 30:
            r = c.request("textDocument/completion", {"textDocument": {"uri": uri}, "position": hash_pos,
                                                      "context": {"triggerKind": 1}},
                          timeout=args.timeout, raw=True)
            r_ = r.get("result")
            if (r_.get("items") if isinstance(r_, dict) else r_):
                break
            time.sleep(0.02)
        lat = []
        by_prefix: dict = {}
        t_ph = time.monotonic()
        for k in range(args.samples):
            if k >= 5 and time.monotonic() - t_ph > args.phase_budget:
                break
            p = cpos[k % len(cpos)]
            ch = dl[p["line"]][-1]
            ctx = {"triggerKind": 2, "triggerCharacter": ch} if ch in "[#" else {"triggerKind": 1}
            dt_, msg = c.timed_request("textDocument/completion",
                                       {"textDocument": {"uri": uri}, "position": p, "context": ctx},
                                       args.timeout)
            lat.append(dt_)
            key = dl[p["line"]]
            r_ = msg.get("result")
            n_items = len(r_.get("items", []) if isinstance(r_, dict) else (r_ or []))
            by_prefix.setdefault(key, {"lat": [], "items": n_items})["lat"].append(dt_)
        res["completion_by_prefix"] = {k: {"p50_ms": ms(pct(v["lat"], 0.5)), "max_ms": ms(max(v["lat"])),
                                           "items": v["items"], "n": len(v["lat"])}
                                       for k, v in by_prefix.items()}
        res["completion_p50_ms"], res["completion_p95_ms"] = ms(pct(lat, 0.5)), ms(pct(lat, 0.95))
        res["completion_n"] = len(lat)
        phase("hover")
        hpos = link_positions(typical_text, 50) or [{"line": 0, "character": 1}]
        lat = []
        t_ph = time.monotonic()
        for k in range(args.samples):
            if k >= 5 and time.monotonic() - t_ph > args.phase_budget:
                break
            dt_, _ = c.timed_request("textDocument/hover", {"textDocument": {"uri": uri},
                                                            "position": hpos[k % len(hpos)]}, args.timeout)
            lat.append(dt_)
        res["hover_p50_ms"], res["hover_p95_ms"] = ms(pct(lat, 0.5)), ms(pct(lat, 0.95))
        res["hover_n"] = len(lat)
        rss = c.peak_rss_kb()
        res["peak_rss_mb"] = round(rss / 1024, 1) if rss else None
        res["load_after"] = [round(x, 1) for x in os.getloadavg()]
    finally:
        c.close()
    return res


METRICS = ["init_ms", "first_hover_ms", "first_completion_ms", "full_index_ms", "server_index_ms", "ws_symbols", "hub_refs",
           "reindex_typical_ms", "reindex_typical_p95_ms", "reindex_huge_ms", "diag_after_edit_ms",
           "diag_after_edit_huge_ms", "completion_p50_ms", "completion_p95_ms", "hover_p50_ms",
           "hover_p95_ms", "rss_after_index_mb", "peak_rss_mb", "reindex_typical_n", "reindex_huge_n", "completion_n", "hover_n"]


def median_runs(runs: list[dict]) -> dict:
    out = {}
    for m in METRICS:
        xs = [r[m] for r in runs if r.get(m) is not None]
        out[m] = round(statistics.median(xs), 2) if xs else None
    out["index_progress"] = any(r.get("index_progress") for r in runs)
    return out


def write_markdown(path: Path, results: dict, meta: dict) -> None:
    L = ["# markdown-oxide benchmark", "",
         f"- date: {meta['date']}  host: {meta['host']} ({meta['cpus']} CPUs)",
         f"- reps: {meta['reps']} fresh servers per cell, median reported; warm OS page cache "
         "(no root to drop caches)", ""]
    for vname, vmeta in meta["vaults"].items():
        L.append(f"- vault `{vname}`: {vmeta['files']} notes, {vmeta['mb']} MB, typical note "
                 f"`{vmeta['typical']}`, largest `{vmeta['huge']}` ({vmeta['huge_lines']} lines)")
    L.append("")
    bins = list(meta["bins"])
    for vname in meta["vaults"]:
        L += [f"## {vname}", "", "| metric | " + " | ".join(bins) + " |",
              "|---|" + "---:|" * len(bins)]
        for m in METRICS:
            row = []
            for b in bins:
                v = results.get(b, {}).get(vname, {}).get("median", {}).get(m)
                row.append("-" if v is None else str(int(v)) if float(v).is_integer() else f"{v:g}")
            L.append(f"| {m} | " + " | ".join(row) + " |")
        for b in bins:
            loads = [(r.get("load_before"), r.get("load_after"))
                     for r in results.get(b, {}).get(vname, {}).get("runs", [])]
            if loads:
                L.append(f"- {b} load avg (1/5/15 min) before -> after each rep: "
                         + "; ".join(f"{lb} -> {la}" for lb, la in loads))
        prog = [b for b in bins if results.get(b, {}).get(vname, {}).get("median", {}).get("index_progress")]
        L += ["", f"Background index progress seen for: {', '.join(prog) or 'none'} "
              "(others: full_index_ms = init_ms).", ""]
        errs = [(b, results[b][vname].get("errors")) for b in bins if results.get(b, {}).get(vname, {}).get("errors")]
        for b, e in errs:
            L.append(f"- {b} errors: {e}")
        L.append("")
    path.write_text("\n".join(L) + "\n")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", action="append", required=True, help="NAME=PATH (repeatable)")
    ap.add_argument("--vault", action="append", required=True, help="NAME=PATH (repeatable)")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--edits", type=int, default=10)
    ap.add_argument("--samples", type=int, default=100)
    ap.add_argument("--timeout", type=float, default=900.0)
    ap.add_argument("--edit-timeout", type=float, default=30.0,
                    help="give up on one re-index measurement after this many seconds")
    ap.add_argument("--phase-budget", type=float, default=60.0,
                    help="stop a latency series (edits, completions, hovers) after this many seconds "
                         "(min 3 edits / 5 requests); sample counts are reported as *_n")
    ap.add_argument("--verbose", action="store_true", help="print per-phase timestamps to stderr")
    ap.add_argument("--out", type=Path, default=Path("target-harness/bench-out"))
    args = ap.parse_args()
    bins = dict(b.split("=", 1) for b in args.bin)
    vaults = dict(v.split("=", 1) for v in args.vault)
    args.out.mkdir(parents=True, exist_ok=True)
    meta = {"date": dt.datetime.now().isoformat(timespec="seconds"), "host": os.uname().nodename,
            "cpus": os.cpu_count(), "reps": args.reps, "bins": bins, "vaults": {}}
    results: dict = {b: {} for b in bins}
    for vname, vpath in vaults.items():
        vi = VaultInfo(Path(vpath))
        vi.warm()
        meta["vaults"][vname] = {"path": str(vi.root), "files": vi.n_files,
                                 "mb": round(vi.total_bytes / 2**20, 1),
                                 "typical": str(vi.typical.relative_to(vi.root)),
                                 "huge": str(vi.huge.relative_to(vi.root)), "huge_lines": vi.huge_lines,
                                 "hub": str(vi.hub.relative_to(vi.root))}
        print(f"[{vname}] {meta['vaults'][vname]}", flush=True)
        for bname, bpath in bins.items():
            runs, errors = [], []
            for rep in range(args.reps):
                with tempfile.TemporaryDirectory(prefix="moxide-bench-home-") as home:
                    try:
                        r = run_once(str(Path(bpath).resolve()), vi, args, home)
                        runs.append(r)
                        print(f"  {bname} rep{rep}: {json.dumps(r)}", flush=True)
                    except Exception as e:  # noqa: BLE001
                        errors.append(repr(e))
                        print(f"  {bname} rep{rep}: ERROR {e!r}", flush=True)
            results[bname][vname] = {"runs": runs, "median": median_runs(runs), "errors": errors}
            (args.out / "bench.json").write_text(json.dumps({"meta": meta, "results": results}, indent=1))
            write_markdown(args.out / "bench.md", results, meta)
    print(f"-> {args.out}/bench.md")
    print((args.out / "bench.md").read_text())
    return 0


if __name__ == "__main__":
    sys.exit(main())
