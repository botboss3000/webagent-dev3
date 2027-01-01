"""Release-time generator for the documentation index under docs/.

The broker rewrites docs/index.md from the Markdown documents in a release
candidate, so no task has to edit the shared index by hand. A document's
front matter may set `title`, `status`, `summary` (or `description`) and
`index: false`; without front matter the title is the first heading and the
status is an inline Status line (or current).
"""
import re
import subprocess
from pathlib import Path

INDEX_PATH = "v3/docs/index.md"
DOCS_PREFIX = "v3/docs/"

_STATUS = re.compile(r"^\s*(?:[-*]\s*)?(?:\*\*)?Status(?:\s*:)?(?:\*\*)?\s*:?\s*(.+?)\s*$", re.I)


def _front_matter(text):
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return {}, text
    end = next((index for index in range(1, len(lines)) if lines[index].strip() == "---"), None)
    if end is None:
        return {}, text
    meta = {}
    for raw in lines[1:end]:
        if ":" not in raw or raw[:1].isspace():
            continue
        key, value = raw.split(":", 1)
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        meta[key.strip().lower()] = value
    return meta, "\n".join(lines[end + 1:])


def _heading(text):
    for line in text.splitlines():
        if line.startswith("# "):
            value = re.sub(r"\s+#+\s*$", "", line[2:].strip())
            return value.strip() or None
    return None


def _inline_status(text):
    in_code = False
    for line in text.splitlines()[:120]:
        if line.strip().startswith("```"):
            in_code = not in_code
            continue
        if in_code:
            continue
        match = _STATUS.match(line)
        if not match:
            continue
        value = " ".join(match.group(1).split())
        for marker in (". ", " \u00b7 ", " ("):
            index = value.find(marker)
            if index != -1:
                value = value[:index]
        value = value.strip().rstrip(".;:,")
        if not value:
            continue
        return value if len(value) <= 80 else value[:79].rstrip() + "\u2026"
    return None


def _fallback_title(relative):
    return relative.rsplit("/", 1)[-1][:-3].replace("-", " ").replace("_", " ").strip() or relative


def _cell(value):
    return " ".join(str(value).split()).replace("|", "\\|")


def _link_text(value):
    return _cell(value).replace("[", "\\[").replace("]", "\\]")


def _render(documents):
    lines = [
        "# Documentation index",
        "",
        "Generated at release time from the Markdown documents under `docs/`. Do not edit",
        "this file by hand: set `status` and `summary` in a document's front matter",
        "instead; the title is its front-matter title or first heading. `README.md`,",
        "`_`-prefixed files, and files marked `index: false` are not listed.",
    ]
    groups = {}
    for relative, title, summary, status in documents:
        folder = relative.rsplit("/", 1)[0] if "/" in relative else ""
        groups.setdefault(folder, []).append((relative, title, summary, status))
    for folder in [""] + sorted(name for name in groups if name):
        heading = "Documents" if not folder else folder + "/"
        lines.extend(["", "## " + heading, "", "| Document | Summary | Status |", "| --- | --- | --- |"])
        for relative, title, summary, status in sorted(groups[folder]):
            lines.append("| [%s](%s) | %s | %s |" % (
                _link_text(title), relative, _cell(summary), _cell(status)))
    return "\n".join(lines) + "\n"


def regenerate(entries):
    """Return (mode, bytes) for docs/index.md from the documents in the entries, or None if absent."""
    existing = entries.get(INDEX_PATH)
    if not isinstance(existing, tuple) or len(existing) != 2:
        return None
    documents = []
    for name in sorted(entries):
        if not name.startswith(DOCS_PREFIX) or not name.endswith(".md") or name == INDEX_PATH:
            continue
        relative = name[len(DOCS_PREFIX):]
        leaf = relative.rsplit("/", 1)[-1]
        if leaf == "README.md" or leaf.startswith("_"):
            continue
        body = entries[name][1]
        text = body.decode("utf-8", "replace") if isinstance(body, bytes) else str(body)
        meta, content = _front_matter(text)
        if meta.get("index", "").strip().lower() in {"false", "no", "off", "0"}:
            continue
        title = (meta.get("title") or _heading(content) or _fallback_title(relative)).strip()
        status = (meta.get("status") or _inline_status(content) or "current").strip()
        summary = (meta.get("summary") or meta.get("description") or "").strip()
        documents.append((relative, title, summary, status))
    return existing[0], _render(documents).encode("utf-8")


# ---- Advice on pages a release touched (docs/build-audit.md "Small docs corrections") ----
SIZE_GUIDE_BYTES = 30_000
SIZE_GROWTH_BYTES = 1_000  # a page already over the guide is mentioned again only when it grew this much
SEARCHED_BYTES = 4_000_000  # larger files are data, not source
_NOT_CURRENT = ("planned", "wip", "in progress", "inventory", "proposed", "deferred", "roadmap", "draft")
_ELSEWHERE = ("docs/roadmap", "docs/improvements/", "docs/archive/", "docs/restore/")
# A paragraph that says a name is gone, or not there yet, is right about it.
_GONE = re.compile(r"\b(removed|retired|deleted|renamed|former|formerly|no longer|replaced|dropped|never|planned|not yet|not returned|old name|v2)\b", re.I)
_TOP = {"abilities", "brand", "build-service", "config", "crates", "docs", "plugins", "src", "tests", "web"}


def size_advice(page, before, after):
    """What to do about a page this change made larger than the guide, or None."""
    old, new = len(before.encode()), len(after.encode())
    if new <= SIZE_GUIDE_BYTES or new <= old or (old > SIZE_GUIDE_BYTES and new - old < SIZE_GROWTH_BYTES):
        return None
    return ("In %s, shorten the text or split the page by topic: this release took it from %d to %d KB, over the %d KB guide."
            % (page, round(old / 1000), round(new / 1000), SIZE_GUIDE_BYTES // 1000))


def _code_names(text):
    """The files and identifiers a page's current text names in backquotes: (paths, file names, {shown: identifier})."""
    meta, body = _front_matter(text)
    paths, files, words = set(), set(), {}
    if meta.get("status", "").lower().startswith(_NOT_CURRENT):
        return paths, files, words
    skip = False
    for part in re.split(r"\n\s*\n|\n(?=#|\s*[-*|] )", re.sub(r"```.*?(```|\Z)", "", body, flags=re.S)):
        if part.lstrip().startswith("#"):
            skip = re.search(r"\b(planned|in progress|history)\b", part.splitlines()[0], re.I) is not None
        if skip or _GONE.search(part):
            continue
        for shown in re.findall(r"`([^`\n]+)`", part):
            if re.fullmatch(r"[\w.-]+(/[\w.-]+)+/?", shown) and shown.split("/")[0] in _TOP\
                    and not re.search(r"/\d+/", shown):  # 16/32/48.png is shorthand, not a path
                paths.add(shown)
            elif re.fullmatch(r"[\w.-]+\.(rs|py|js|mjs|css)", shown):
                files.add(shown)
            elif re.fullmatch(r"\w+(::\w+)*(\(\))?", shown):
                word = shown.removesuffix("()").rsplit("::", 1)[-1]
                if len(word) > 5 and ("_" in word.strip("_") or re.search(r"[a-z][A-Z]", word)):
                    words[shown] = word
    return paths, files, words


def _missing_from(root, named):
    """{page: names no source file has any more} for {page: (paths, files, words)}."""
    wanted = {word for _, _, words in named.values() for word in words.values()}
    if not any(any(item) for item in named.values()):
        return {}
    git = ["git", "-C", str(root)]
    listed = subprocess.run([*git, "ls-files", "-co", "--exclude-standard", "-z"], capture_output=True, timeout=60, check=True)
    tree = {name for name in listed.stdout.decode("utf-8", "replace").split("\0") if name and (root / name).exists()}
    ends = {"/" + name for name in tree} | {"/" + str(folder) for name in tree for folder in Path(name).parents}
    text = "\0".join(sorted(ends)) + "\0"  # one string: a crate's own path (src/x.rs) matches by its end
    for name in sorted(tree):
        if not wanted:
            break
        # Other Markdown is no proof that a name still exists. One file at a time keeps other threads running.
        if name.endswith(".md") or not (root / name).is_file() or (root / name).stat().st_size > SEARCHED_BYTES:
            continue
        wanted -= {word.decode() for word in re.findall(rb"[A-Za-z0-9_]+", (root / name).read_bytes())}
    found = {}
    for page, (paths, files, words) in named.items():
        # A path may also exist without Git listing it (an installed package's folder).
        gone = [name for name in sorted(paths | files)
                if "/" + name.rstrip("/") + "\0" not in text and not (root / name).exists()]
        gone += sorted(shown for shown, word in words.items() if word in wanted)
        if gone:
            found[page] = gone
    return found


def outdated_names(root, pages):
    """{page: names in it that no source file has any more}, for the pages under root that exist."""
    root, named = Path(root), {}
    for page in sorted(pages):
        if page.startswith(_ELSEWHERE) or not (root / page).is_file():
            continue
        named[page] = _code_names((root / page).read_text(encoding="utf-8", errors="replace"))
    return _missing_from(root, named)


_LESSON_FILE = re.compile(r"(?<![\w./-])((?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:rs|py|js|mjs|cjs|json|toml|md|css|html|sh))(?!\w)")
_LESSON_PATH = re.compile(r"(?<![\w./-])((?:abilities|brand|build-service|config|crates|docs|plugins|src|tests|tools|web|ui)/[A-Za-z0-9_./*-]+)")


# Tools of the operator's own computer: hints may name them, the checkout never holds them.
_OPERATOR_TOOLS = {"broker-cycle.py", "broker-monitor.py", "v3-api.py"}


def missing_names(root, lessons):
    """{key: names in a lesson's hint and tests that no source file has any more} for {key: (hint, tests)}, by the
    same rules as pages. One reading of the source serves all of them."""
    root, named = Path(root), {}
    for key, (text, tests) in lessons.items():
        tokens = [match.group(1) for match in _LESSON_FILE.finditer(text)]
        tokens += [match.group(1).rstrip(".") for match in _LESSON_PATH.finditer(text)]  # a sentence's full stop is no part of a path
        tokens += [test.strip().rsplit("::", 1)[-1] for test in tests if test.strip()]
        extra = " ".join("`" + token.strip("`") + "`" for token in dict.fromkeys(tokens) if token)
        named[key] = _code_names(text + ("\n\n" + extra if extra else ""))
    found = {key: [name for name in names if name.rsplit("/", 1)[-1] not in _OPERATOR_TOOLS]
             for key, names in _missing_from(root, named).items()}
    return {key: names for key, names in found.items() if names}
