#!/usr/bin/env python3
"""Validate one docs audit decision for a covering docs page."""
import json
import re
import sys

TOOL = "docs_audit_verdict"
DECISIONS = ("update", "unchanged")
MAX_REQUEST_BYTES = 1024 * 1024
MAX_FOLLOW_UPS = 8


class Invalid(ValueError):
    """The submitted docs decision does not match the contract."""


def _doc(value):
    if not isinstance(value, str) or ".." in value or not re.fullmatch(r"docs/[A-Za-z0-9_/-]+\.md", value):
        raise Invalid("doc must be a repository path under docs/ ending in .md")
    return value


def _text(value, limit, name):
    if not isinstance(value, str) or not 1 <= len(value.strip()) <= limit:
        raise Invalid(name + " must be 1-%d characters" % limit)
    return value.strip()


def _follow_ups(items):
    if not isinstance(items, list) or len(items) > MAX_FOLLOW_UPS:
        raise Invalid("follow_ups must be a list of up to 8 items")
    output = []
    for item in items:
        if not isinstance(item, dict) or set(item) != {"title", "detail"}:
            raise Invalid("each follow-up needs a title and a detail")
        output.append({
            "title": _text(item["title"], 120, "follow-up title"),
            "detail": _text(item["detail"], 1000, "follow-up detail"),
        })
    return output


def check(arguments):
    """Return the canonical docs decision or raise Invalid."""
    if not isinstance(arguments, dict):
        raise Invalid("arguments must be an object")
    decision = arguments.get("decision")
    if decision not in DECISIONS:
        raise Invalid("decision must be update or unchanged")
    necessary, plain = arguments.get("necessary"), arguments.get("plain")
    if not isinstance(necessary, bool) or not isinstance(plain, bool):
        raise Invalid("necessary and plain must be booleans")
    if decision == "update" and not (necessary and plain):
        raise Invalid("an update must be necessary and plain; otherwise decide unchanged")
    return {
        "doc": _doc(arguments.get("doc")),
        "decision": decision,
        "reason": _text(arguments.get("reason"), 1500, "reason"),
        "necessary": necessary,
        "plain": plain,
        "follow_ups": _follow_ups(arguments.get("follow_ups")),
    }


def respond(request):
    """Validate one protocol 1 request and return the JSON response object."""
    if not isinstance(request, dict) or request.get("protocol") != 1:
        raise Invalid("unsupported protocol")
    invocation = request.get("invocation_id")
    if not isinstance(invocation, str) or not invocation:
        raise Invalid("invocation_id is required")

    def reply(status, output):
        return {"protocol": 1, "invocation_id": invocation, "status": status, "output": output}

    if request.get("tool") != TOOL:
        return reply("failed", {"error": "unknown tool"})
    try:
        return reply("success", check(request.get("arguments")))
    except Invalid as error:
        return reply("failed", {"error": str(error)})


def main():
    raw = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
    request = {}
    if len(raw) <= MAX_REQUEST_BYTES:
        try:
            request = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            request = {}
    try:
        response = respond(request)
    except Invalid as error:
        invocation = request.get("invocation_id") if isinstance(request, dict) else None
        response = {
            "protocol": 1, "invocation_id": invocation,
            "status": "failed", "output": {"error": str(error)},
        }
    sys.stdout.write(json.dumps(response, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
