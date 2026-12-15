"""Release-time generator for the documentation index under docs/.

The broker rewrites docs/index.md from the Markdown documents in a release
candidate, so no task has to edit the shared index by hand. A document's
front matter may set `title`, `status`, `summary` (or `description`) and
`index: false`; without front matter the title is the first heading and the
status is an inline Status line (or current).
"""
import re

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
