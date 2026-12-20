#!/usr/bin/env python3
"""Run the e2e tests marked #[ignore] (known bugs / missing features on main)
and report each one's cause and actual failure, without failing the build.

    python3 tests/e2e/known_bugs.py            # from the repo root

Writes a Markdown table to stdout and, in GitHub Actions, to the job summary
($GITHUB_STEP_SUMMARY), and emits one ::warning:: annotation per failing test.
A known-bug test that now PASSES is reported as fixed (::notice::) so its
#[ignore] can be removed. Always exits 0 unless the tests fail to build.
"""
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
E2E = ROOT / "tests" / "e2e"

IGNORE_RE = re.compile(
    r'#\[ignore\s*=\s*"((?:[^"\\]|\\.)*)"\]\s*(?:(?://[^\n]*|#\[[^\]]*\])\s*)*fn\s+(\w+)',
    re.S,
)


def ignore_reasons():
    reasons = {}
    for f in sorted(E2E.glob("*.rs")):
        text = f.read_text()
        for m in IGNORE_RE.finditer(text):
            reasons[f"{f.stem}::{m.group(2)}"] = " ".join(m.group(1).split())
    return reasons


def run_ignored():
    cmd = ["cargo", "test", "--no-fail-fast", "--test", "e2e_*", "--", "--ignored", "--test-threads=8"]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    out = proc.stdout + "\n" + proc.stderr
    if "could not compile" in out or "error[E" in out:
        sys.stderr.write(out)
        sys.exit(1)
    results, panics = {}, {}
    for m in re.finditer(r"^test (\S+) \.\.\. (ok|FAILED)$", out, re.M):
        results[m.group(1)] = m.group(2)
    # "---- name stdout ----" blocks hold the panic message.
    for m in re.finditer(r"^---- (\S+) stdout ----\n(.*?)(?=^---- |^failures:$)", out, re.M | re.S):
        body = m.group(2)
        pm = re.search(r"panicked at [^\n]*:\n(.*?)(?:\nnote: |\Z)", body, re.S)
        msg = (pm.group(1) if pm else body).strip()
        panics[m.group(1)] = msg
    return results, panics


def one_line(s, n=240):
    s = " ".join(s.split())
    return s if len(s) <= n else s[: n - 1] + "…"


def esc(s):
    return s.replace("|", "\\|")


def main():
    reasons = ignore_reasons()
    results, panics = run_ignored()
    failing = sorted(t for t, r in results.items() if r == "FAILED")
    fixed = sorted(t for t, r in results.items() if r == "ok")
    gha = os.environ.get("GITHUB_ACTIONS") == "true"

    lines = [
        "## Known bugs on main (non-blocking)",
        "",
        f"{len(failing)} known-bug tests fail as expected, {len(fixed)} now pass. "
        "These tests are `#[ignore]`d so they never block CI; see tests/e2e/README.md.",
        "",
    ]
    if fixed:
        lines += ["### Now passing: remove their `#[ignore]`", ""]
        lines += [f"- `{t}`: {esc(reasons.get(t, ''))}" for t in fixed]
        lines += [""]
    lines += ["| Test | Cause (`#[ignore]` reason) | Actual failure |", "|---|---|---|"]
    for t in failing:
        lines.append(f"| `{t}` | {esc(reasons.get(t, '?'))} | {esc(one_line(panics.get(t, '')))} |")
    report = "\n".join(lines) + "\n"
    print(report)

    if gha:
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a") as fh:
                fh.write(report)
        for t in failing:
            msg = f"{reasons.get(t, '?')} | actual: {one_line(panics.get(t, ''), 400)}"
            msg = msg.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
            print(f"::warning title=Known bug: {t}::{msg}")
        for t in fixed:
            print(f"::notice title=Known bug now passing: {t}::Remove #[ignore] from {t}")


if __name__ == "__main__":
    main()
