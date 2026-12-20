#!/usr/bin/env python3
"""Minimal stdio JSON-RPC LSP client (stdlib only), shared by tests/parity/diff.py and bench/bench.py.

- Content-Length framing, a reader thread, request/response matching by id.
- Server->client requests are answered automatically (workspace/configuration -> [null...],
  client/registerCapability, window/workDoneProgress/create, */refresh -> null,
  workspace/applyEdit -> {applied: false}, ...). The old server awaits some of these
  (semanticTokens/refresh inside didOpen/didChange), so answering promptly matters.
- Every notification is kept with a monotonic timestamp; publishDiagnostics and $/progress have
  helpers to wait on.
"""

from __future__ import annotations

import json
import os
import subprocess
import threading
import time
from pathlib import Path
from typing import Any, Callable
from urllib.parse import quote, unquote, urlparse


def path_to_uri(p: str | os.PathLike) -> str:
    return "file://" + quote(str(Path(p).absolute()), safe="/")


def uri_to_path(uri: str) -> str:
    return unquote(urlparse(uri).path)


class LspError(Exception):
    def __init__(self, method: str, error: dict):
        super().__init__(f"{method}: {error}")
        self.error = error


class LspTimeout(Exception):
    pass


class LspClient:
    def __init__(self, argv: list[str], cwd: str | None = None, env: dict | None = None,
                 stderr_path: str | None = None, trace: bool = False):
        self._stderr = open(stderr_path, "wb") if stderr_path else subprocess.DEVNULL
        self.proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=self._stderr, cwd=cwd, env=env, bufsize=0)
        self.pid = self.proc.pid
        self._next_id = 1
        self._lock = threading.RLock()  # reentrant: wait_for predicates may call helpers that lock
        self._write_lock = threading.Lock()
        self._cv = threading.Condition(self._lock)
        self._responses: dict[int, tuple[float, dict]] = {}
        self.notifications: list[tuple[float, dict]] = []
        self.server_requests: list[tuple[float, dict]] = []
        self.diagnostics: dict[str, list] = {}          # uri -> latest diagnostics
        self.diag_events: list[tuple[float, str, list]] = []
        self.progress_tokens: set = set()                 # tokens created via workDoneProgress/create
        self.trace = trace
        self.closed = False
        self._reader = threading.Thread(target=self._read_loop, daemon=True)
        self._reader.start()

    # -- transport ---------------------------------------------------------
    def _send(self, msg: dict) -> None:
        body = json.dumps(msg, ensure_ascii=False).encode("utf-8")
        data = b"Content-Length: %d\r\n\r\n" % len(body) + body
        with self._write_lock:
            if self.trace:
                print(">>", json.dumps(msg)[:300])
            self.proc.stdin.write(data)
            self.proc.stdin.flush()

    def _read_exact(self, n: int) -> bytes:
        buf = bytearray(n)  # readinto: large responses (workspace/symbol "" on 50k notes) stay linear
        view = memoryview(buf)
        got = 0
        while got < n:
            k = self.proc.stdout.readinto(view[got:])
            if not k:
                raise EOFError
            got += k
        return bytes(buf)

    def _read_loop(self) -> None:
        out = self.proc.stdout
        try:
            while True:
                length = None
                while True:
                    line = out.readline()
                    if not line:
                        raise EOFError
                    line = line.strip()
                    if not line:
                        break
                    k, _, v = line.partition(b":")
                    if k.strip().lower() == b"content-length":
                        length = int(v.strip())
                if length is None:
                    continue
                msg = json.loads(self._read_exact(length))
                self._dispatch(time.monotonic(), msg)
        except (EOFError, ValueError, OSError):
            pass
        finally:
            with self._cv:
                self.closed = True
                self._cv.notify_all()

    def _dispatch(self, t: float, msg: dict) -> None:
        if self.trace:
            print("<<", json.dumps(msg)[:300])
        if "id" in msg and "method" not in msg:
            with self._cv:
                self._responses[msg["id"]] = (t, msg)
                self._cv.notify_all()
        elif "id" in msg:
            with self._cv:
                self.server_requests.append((t, msg))
            self._answer_server_request(msg)
        else:
            with self._cv:
                self.notifications.append((t, msg))
                if msg.get("method") == "textDocument/publishDiagnostics":
                    p = msg["params"]
                    self.diagnostics[p["uri"]] = p["diagnostics"]
                    self.diag_events.append((t, p["uri"], p["diagnostics"]))
                self._cv.notify_all()

    def _answer_server_request(self, msg: dict) -> None:
        m = msg["method"]
        p = msg.get("params") or {}
        if m == "workspace/configuration":
            result: Any = [None for _ in p.get("items", [])]
        elif m == "window/workDoneProgress/create":
            with self._cv:
                self.progress_tokens.add(json.dumps(p.get("token")))
            result = None
        elif m == "workspace/applyEdit":
            result = {"applied": False, "failureReason": "parity/bench client does not apply edits"}
        elif m == "window/showDocument":
            result = {"success": False}
        elif m == "workspace/workspaceFolders":
            result = None
        else:  # client/registerCapability, unregisterCapability, */refresh, showMessageRequest
            result = None
        try:
            self._send({"jsonrpc": "2.0", "id": msg["id"], "result": result})
        except OSError:
            pass

    # -- API ---------------------------------------------------------------
    def notify(self, method: str, params: Any) -> None:
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:  # tower-lsp rejects "params": null for shutdown/exit
            msg["params"] = params
        self._send(msg)

    def send_request(self, method: str, params: Any) -> int:
        with self._lock:
            rid = self._next_id
            self._next_id += 1
        msg = {"jsonrpc": "2.0", "id": rid, "method": method}
        if params is not None:
            msg["params"] = params
        self._send(msg)
        return rid

    def wait_response(self, rid: int, timeout: float = 60.0) -> tuple[float, dict]:
        deadline = time.monotonic() + timeout
        with self._cv:
            while rid not in self._responses:
                left = deadline - time.monotonic()
                if left <= 0:
                    raise LspTimeout(f"no response for id {rid} within {timeout}s")
                if self.closed:
                    raise EOFError(f"server exited before answering id {rid}")
                self._cv.wait(left)
            return self._responses.pop(rid)

    def request(self, method: str, params: Any, timeout: float = 60.0, raw: bool = False):
        """Send a request and block for its result. raw=True returns the whole response message
        (so callers can record errors instead of raising)."""
        rid = self.send_request(method, params)
        _, msg = self.wait_response(rid, timeout)
        if raw:
            return msg
        if "error" in msg:
            raise LspError(method, msg["error"])
        return msg.get("result")

    def timed_request(self, method: str, params: Any, timeout: float = 60.0) -> tuple[float, dict]:
        """Returns (seconds from send to response, response message)."""
        t0 = time.monotonic()
        rid = self.send_request(method, params)
        t1, msg = self.wait_response(rid, timeout)
        return t1 - t0, msg

    def wait_for(self, pred: Callable[[], bool], timeout: float) -> bool:
        deadline = time.monotonic() + timeout
        with self._cv:
            while not pred():
                left = deadline - time.monotonic()
                if left <= 0 or self.closed:
                    return pred()
                self._cv.wait(min(left, 0.05))
            return True

    def wait_diagnostics_quiet(self, uris: list[str], quiet: float = 1.0, timeout: float = 60.0,
                               settle: float = 5.0) -> bool:
        """Wait until every uri in `uris` has received diagnostics and none arrived for `quiet` s.
        Gives up early (returns False) once nothing at all has arrived for `settle` s, because a
        server may legitimately publish nothing for some files."""
        start = time.monotonic()
        deadline = start + timeout
        while time.monotonic() < deadline:
            with self._cv:
                have_all = all(u in self.diagnostics for u in uris)
                last = self.diag_events[-1][0] if self.diag_events else None
            now = time.monotonic()
            ref = max(last or start, start)
            if have_all and last is not None and now - last >= quiet:
                return True
            if now - ref >= max(settle, quiet):
                return False
            time.sleep(0.05)
        return False

    def progress_end_time(self, title_substr: str | None = None, after: float = 0.0) -> float | None:
        """Timestamp of the first $/progress `end` (after `after`) whose token's `begin` title contains
        title_substr (any title if None)."""
        titles: dict[str, str] = {}
        with self._cv:
            notes = list(self.notifications)
        for t, n in notes:
            if n.get("method") != "$/progress":
                continue
            p = n["params"]
            tok = json.dumps(p.get("token"))
            v = p.get("value") or {}
            if v.get("kind") == "begin":
                titles[tok] = v.get("title", "")
            elif v.get("kind") == "end" and t >= after:
                if title_substr is None or title_substr in titles.get(tok, ""):
                    return t
        return None

    def initialize(self, root: str, capabilities: dict, timeout: float = 600.0,
                   init_options: Any = None) -> tuple[float, dict]:
        params = {
            "processId": os.getpid(),
            "clientInfo": {"name": "moxide-parity", "version": "0.1"},
            "rootUri": path_to_uri(root),
            "rootPath": str(root),
            "workspaceFolders": [{"uri": path_to_uri(root), "name": Path(root).name}],
            "capabilities": capabilities,
            "initializationOptions": init_options,
            "trace": "off",
        }
        return self.timed_request("initialize", params, timeout)

    def did_open(self, path: str, text: str | None = None, version: int = 1) -> str:
        if text is None:
            text = Path(path).read_text(encoding="utf-8")
        uri = path_to_uri(path)
        self.notify("textDocument/didOpen", {"textDocument": {
            "uri": uri, "languageId": "markdown", "version": version, "text": text}})
        return uri

    def did_change(self, uri: str, text: str, version: int) -> None:
        self.notify("textDocument/didChange", {"textDocument": {"uri": uri, "version": version},
                                               "contentChanges": [{"text": text}]})

    def close(self, timeout: float = 3.0) -> None:
        """shutdown + exit, then kill. main's shutdown handler calls process::exit without replying."""
        if self.proc.poll() is None:
            try:
                rid = self.send_request("shutdown", None)
                try:
                    self.wait_response(rid, timeout)
                except (LspTimeout, EOFError):
                    pass
                if self.proc.poll() is None:
                    self.notify("exit", None)
            except OSError:
                pass
            try:
                self.proc.wait(timeout)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        if self._stderr not in (None, subprocess.DEVNULL):
            self._stderr.close()

    def peak_rss_kb(self) -> int | None:
        """VmHWM from /proc/<pid>/status (only while the process is alive)."""
        try:
            for line in open(f"/proc/{self.pid}/status"):
                if line.startswith("VmHWM:"):
                    return int(line.split()[1])
        except OSError:
            return None
        return None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


# A realistic client capabilities blob (VS Code / Neovim-like): semantic tokens, workspace edits
# with document changes and resource ops, file operations, work-done progress, inlay hints.
CLIENT_CAPABILITIES: dict = {
    "general": {"positionEncodings": ["utf-16"], "markdown": {"parser": "marked", "version": "1.1.0"}},
    "window": {"workDoneProgress": True, "showMessage": {}, "showDocument": {"support": True}},
    "workspace": {
        "applyEdit": True,
        "workspaceEdit": {"documentChanges": True, "resourceOperations": ["create", "rename", "delete"],
                          "failureHandling": "textOnlyTransactional", "normalizesLineEndings": True,
                          "changeAnnotationSupport": {"groupsOnLabel": True}},
        "didChangeConfiguration": {"dynamicRegistration": True},
        "didChangeWatchedFiles": {"dynamicRegistration": True, "relativePatternSupport": True},
        "symbol": {"dynamicRegistration": True, "symbolKind": {"valueSet": list(range(1, 27))}},
        "executeCommand": {"dynamicRegistration": True},
        "configuration": True,
        "workspaceFolders": True,
        "semanticTokens": {"refreshSupport": True},
        "codeLens": {"refreshSupport": True},
        "inlayHint": {"refreshSupport": True},
        "diagnostics": {"refreshSupport": True},
        "fileOperations": {"dynamicRegistration": True, "didCreate": True, "didRename": True,
                           "didDelete": True, "willCreate": True, "willRename": True, "willDelete": True},
    },
    "textDocument": {
        "synchronization": {"dynamicRegistration": True, "willSave": True, "willSaveWaitUntil": True,
                            "didSave": True},
        "completion": {
            "dynamicRegistration": True, "contextSupport": True, "insertTextMode": 2,
            "completionItem": {"snippetSupport": True, "commitCharactersSupport": True,
                               "documentationFormat": ["markdown", "plaintext"], "deprecatedSupport": True,
                               "preselectSupport": True, "insertReplaceSupport": True,
                               "labelDetailsSupport": True, "tagSupport": {"valueSet": [1]},
                               "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                               "insertTextModeSupport": {"valueSet": [1, 2]}},
            "completionItemKind": {"valueSet": list(range(1, 26))},
            "completionList": {"itemDefaults": ["commitCharacters", "editRange", "insertTextFormat",
                                                "insertTextMode", "data"]},
        },
        "hover": {"dynamicRegistration": True, "contentFormat": ["markdown", "plaintext"]},
        "signatureHelp": {"dynamicRegistration": True},
        "definition": {"dynamicRegistration": True, "linkSupport": True},
        "references": {"dynamicRegistration": True},
        "documentHighlight": {"dynamicRegistration": True},
        "documentSymbol": {"dynamicRegistration": True, "hierarchicalDocumentSymbolSupport": True,
                           "symbolKind": {"valueSet": list(range(1, 27))}, "labelSupport": True},
        "codeAction": {"dynamicRegistration": True, "isPreferredSupport": True, "disabledSupport": True,
                       "dataSupport": True, "resolveSupport": {"properties": ["edit"]},
                       "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                           "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                           "refactor.rewrite", "source", "source.organizeImports"]}}},
        "codeLens": {"dynamicRegistration": True},
        "formatting": {"dynamicRegistration": True},
        "rename": {"dynamicRegistration": True, "prepareSupport": True, "honorsChangeAnnotations": True},
        "publishDiagnostics": {"relatedInformation": True, "versionSupport": True,
                               "tagSupport": {"valueSet": [1, 2]}, "codeDescriptionSupport": True,
                               "dataSupport": True},
        "foldingRange": {"dynamicRegistration": True},
        "semanticTokens": {"dynamicRegistration": True, "requests": {"range": True, "full": {"delta": True}},
                           "tokenTypes": ["namespace", "type", "class", "enum", "interface", "struct",
                                          "typeParameter", "parameter", "variable", "property",
                                          "enumMember", "event", "function", "method", "macro",
                                          "keyword", "modifier", "comment", "string", "number",
                                          "regexp", "operator", "decorator"],
                           "tokenModifiers": ["declaration", "definition", "readonly", "static",
                                              "deprecated", "abstract", "async", "modification",
                                              "documentation", "defaultLibrary"],
                           "formats": ["relative"], "overlappingTokenSupport": False,
                           "multilineTokenSupport": False, "serverCancelSupport": True,
                           "augmentsSyntaxTokens": True},
        "inlayHint": {"dynamicRegistration": True,
                      "resolveSupport": {"properties": ["tooltip", "textEdits", "label.tooltip",
                                                        "label.location", "label.command"]}},
        "diagnostic": {"dynamicRegistration": True, "relatedDocumentSupport": False},
    },
}


def isolated_env(home: str) -> dict:
    """Environment with HOME pointed at an empty dir so ~/.config/moxide/settings.toml can't leak in."""
    env = dict(os.environ)
    env["HOME"] = home
    env.pop("XDG_CONFIG_HOME", None)
    env.setdefault("RUST_BACKTRACE", "1")
    return env
