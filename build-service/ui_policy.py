"""Versioned conservative UI dependency evidence; declarations never grant write authority."""
import hashlib
import json
from pathlib import Path, PurePosixPath
import posixpath
import re

# Part of every proof and so of every recorded pass: raise it when the rules below change what a proof means.
VERSION = 5
UI_TREES = ("v3/ui/", "v3/web/", "v3/brand/", "ui/")  # the only candidate trees mounted into the UI fixture container
SERVED = ("v3/ui/", "v3/web/")  # trees the app serves: /ui/... and /web/...
IMPORT = re.compile(r"(?:\bimport\s+(?:[^;]+?\s+from\s+)?|\bexport\s+[^;]+?\s+from\s+|\bimport\s*\()\s*['\"]([^'\"]+)['\"]")
ASSET = re.compile(r"(?:src|href)\s*=\s*['\"]([^'\"]+)['\"]|(?:url\(|@import\s+)\s*['\"]?([^)'\"\s;]+)", re.I)
DYNAMIC = re.compile(r"\bimport\s*\(\s*[^'\"\s]|\b(?:fetch|loadPartial|loadHTML)\s*\(")


def served(ref):
    """The candidate file an absolute URL names: /web/... is the web/ tree, anything else ui/."""
    path = ref.lstrip("/")
    return "v3/" + path if path.startswith("web/") else "v3/ui/" + path


# Select dependency-bound frontend verification with conservative unknowns. Config: build-service/scheduler-defaults.json -> ui_test_image supplies the host verification runtime.
def dependencies(files, changed):
    """Return affected consumers and exact dependency hashes, falling back for dynamic loading."""
    ui = {p: v for p, v in files.items() if p.startswith(SERVED)}
    graph = {}; unknown = set()
    for path, (_mode, data) in ui.items():
        if PurePosixPath(path).suffix not in {".js", ".mjs", ".cjs", ".html", ".css"}:
            continue
        text = data.decode("utf-8", "strict"); edges = set()
        for match in IMPORT.finditer(text):
            ref = match[1].split("?", 1)[0].split("#", 1)[0]
            if ref.startswith("."):
                target = posixpath.normpath(posixpath.join(posixpath.dirname(path), ref))
            elif ref.startswith("/"):
                target = served(ref)
            elif ref in {"node:test", "node:assert", "node:assert/strict"}:
                continue
            else:
                unknown.add(path); continue
            if not target.startswith(SERVED) or target not in files:
                unknown.add(path)
            else:
                edges.add(target)
        for match in ASSET.finditer(text):
            ref = (match[1] or match[2]).split("?", 1)[0].split("#", 1)[0]
            if not ref or ref.startswith(("data:", "https:", "http:", "//")):
                continue
            target = served(ref) if ref.startswith("/") else posixpath.normpath(posixpath.join(posixpath.dirname(path), ref))
            if target in files:
                edges.add(target)
            else:
                unknown.add(path)
        if DYNAMIC.search(text) or re.search(r"\b(?:require|readFile|readFileSync|readdir|readdirSync|glob|open|stat|access)\s*\(|\b(?:process\.env|eval|Function|createServer)\b", text):
            unknown.add(path)
        graph[path] = edges
    affected = set(changed)
    while True:
        consumers = {p for p, edges in graph.items() if edges & affected}
        if consumers <= affected:
            break
        affected |= consumers
    # Fixtures see only the mounted UI trees, so docs, Rust and other paths cannot change
    # their result; only a shared ui/ change (outside the import graph) selects every fixture.
    changed = [p for p in changed if p.startswith(UI_TREES)]
    conservative = bool(unknown or any(not p.startswith(SERVED) for p in changed))
    closure = set(ui)|set(changed) if conservative else set(affected)
    pending = list(closure)
    while pending:
        for dep in graph.get(pending.pop(), set()):
            if dep not in closure:
                closure.add(dep); pending.append(dep)
    # Tests select from verified frontend fixtures; an unresolved graph keeps the full set.
    tests = sorted(p for p in ui if p.endswith((".test.cjs", ".test.js", ".test.mjs")) and (conservative or posixpath.dirname(p) in {posixpath.dirname(a) for a in affected}))
    closure.update(tests)
    hashes = {p: hashlib.sha256(files[p][1]).hexdigest() for p in sorted(closure) if p in files}
    # Select conservatively, but bind resolved fixtures to their transitive inputs.
    # Unresolved fixture reads retain every candidate input, including shared assets.
    test_inputs = {}
    # Each file's row once: most tests list every UI file, and hashing them again per test took 20 s a call.
    rows = {p: {"sha256": hashlib.sha256(files[p][1]).hexdigest(), "mode": files[p][0]} for p in files if p.startswith(UI_TREES)}
    for test in tests:
        inputs = {test}; queue = [test]
        while queue:
            for dependency in graph.get(queue.pop(), set()):
                if dependency not in inputs:
                    inputs.add(dependency); queue.append(dependency)
        unresolved = sorted(inputs & unknown)
        # The import closure the broker can see; traced reuse adds the files a run actually read.
        static_inputs = sorted(inputs)
        if unresolved:
            # The fixture container sees only the UI trees, so an unresolved fixture
            # depends on at most those files (plus the pinned image and recipe).
            inputs = {p for p in files if p.startswith(UI_TREES)}
        inventory = {p: rows[p] for p in sorted(inputs) if p in rows}
        proof = {"version": VERSION, "test": test,
                 "dependencies": inventory, "unresolved": unresolved, "conservative": bool(unresolved),
                 "static_inputs": static_inputs}
        proof["sha256"] = hashlib.sha256(json.dumps(proof, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        test_inputs[test] = proof
    payload = dict(version=VERSION, policy_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(), affected=sorted(affected), dependencies=hashes, tests=tests, conservative=conservative, test_inputs=test_inputs)
    payload["sha256"] = hashlib.sha256(json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    return payload
