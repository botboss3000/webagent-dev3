#!/usr/bin/env python3
"""Check whether a document still matches the code it describes.

A document names its anchors in a header comment:

    <!-- doc-sources
    verified: 2026-12-05
    anchors: undo, fork
    -->

and the code it describes carries a marker comment just above each part, naming the document
and the anchor: `// doc: message-policy#undo` (or `# doc: ...` in Python). For each document
this reports:

- each anchor with the files and blocks that carry its marker (missing: no marker found);
- markers naming an anchor the document does not list;
- the commits since the document was last edited that changed a marked file (possibly stale:
  read those commits, then edit the document or its verified date).

The marked blocks are found the way `file_search find` names them: the first named function,
class or heading after the marker.

    python3 -B tools/doc-sources.py docs/message-policy.md [more docs...]
    python3 -B tools/doc-sources.py --all          every doc under docs/ with a header

Exit status: 0 current, 1 possibly stale or broken, 2 usage error.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Top-level folders holding no source; `node_modules` and `.git` anywhere.
SKIP_TOP = {"target", "state", "runtime", "workspaces", "plugins"}
SKIP_ANY = {".git", "node_modules", "vendor"}
SOURCES = {".rs", ".js", ".mjs", ".py", ".css", ".html", ".json", ".sh"}
HEADER = re.compile(r"<!--\s*doc-sources(.*?)-->", re.S)
MARKER = re.compile(r"(?://|#)\s*doc:\s*([\w-]+)#([\w-]+)")
NAMED = re.compile(r"\b(?:fn|function|class|def|const|struct|enum|impl)\s+([A-Za-z_][\w]*)|^\s*\"([\w-]+)\"\s*=>|kind === '([\w-]+)'")


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True).stdout


def markers():
    """Every marker in the checkout: (doc, anchor, path, line, block name)."""
    found = []
    for path in sorted(p for p in ROOT.rglob("*") if p.is_file() and p.suffix in SOURCES):
        parts = path.relative_to(ROOT).parts
        if parts[0] in SKIP_TOP or SKIP_ANY.intersection(parts) or path == Path(__file__).resolve():
            continue
        try:
            lines = path.read_text(errors="replace").splitlines()
        except OSError:
            continue
        for index, line in enumerate(lines):
            for doc, anchor in MARKER.findall(line):
                block = next((next(g for g in m.groups() if g) for later in lines[index + 1:index + 16]
                              if (m := NAMED.search(later))), "?")
                found.append((doc, anchor, path.relative_to(ROOT).as_posix(), index + 1, block))
    return found


def check(doc_path, all_markers):
    text = doc_path.read_text()
    header = HEADER.search(text)
    if not header:
        print(f"{doc_path}: no doc-sources header")
        return False
    fields = dict(re.findall(r"^\s*(\w+):\s*(.*)$", header.group(1), re.M))
    anchors = [a.strip() for a in fields.get("anchors", "").split(",") if a.strip()]
    name = doc_path.stem
    mine = [m for m in all_markers if m[0] == name]
    ok = True
    rel = doc_path.resolve().relative_to(ROOT).as_posix()
    print(f"{rel} (verified {fields.get('verified', '?')})")
    for anchor in anchors:
        places = [m for m in mine if m[1] == anchor]
        if not places:
            ok = False
            print(f"  #{anchor}: MISSING (no `doc: {name}#{anchor}` marker in the code)")
        for _, _, path, line, block in places:
            print(f"  #{anchor}: {path}:{line} {block}")
    for _, anchor, path, line, _ in mine:
        if anchor not in anchors:
            ok = False
            print(f"  UNLISTED #{anchor}: {path}:{line} (add it to the header or fix the marker)")
    since = git("log", "-1", "--format=%H", "--", rel).strip()
    files = sorted({m[2] for m in mine})
    if since and files:
        changed = git("log", "--format=%h %ad %s", "--date=short", f"{since}..HEAD", "--", *files).strip()
        if changed:
            ok = False
            print(f"  POSSIBLY STALE: marked code changed since this doc's last edit ({since[:10]}):")
            for row in changed.splitlines():
                print(f"    {row}")
    elif not since:
        print("  (not committed yet: nothing to compare)")
    return ok


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 2
    docs = ([p for p in sorted((ROOT / "docs").glob("*.md")) if HEADER.search(p.read_text())]
            if argv == ["--all"] else [Path(a) for a in argv])
    found = markers()
    results = [check(doc, found) for doc in docs]
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
