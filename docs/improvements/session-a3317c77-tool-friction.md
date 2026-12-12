# Session a3317c77 tool friction

Found while locating agent archive/delete callers in `web/` (2026-12-12).
Release lane: tool code (file_search in the codebase_admin ability); item 4 is docs only.

## 1. Whole-repo regex search runs out of time inside `.git`

- **Status:** open
- **Category:** workflow friction, performance
- **Symptom:** `file_search` with a regex and no `path` stopped at its 5 s budget and listed 3619 skipped `.git/objects/...` entries.
- **Evidence:** query `(archive|delete|remove)_?agent|...`, result "Search incomplete: stopped at its time budget (5 s) in docs/ability-migration.md".
- **Unknowns:** whether the walk visits `.git` before source folders (not verified).
- **Proposed fix:** exclude `.git` from the walk and from "Not searched"; search `crates/`, `src/`, `web/` first.
- **Acceptance:** the same root query reaches `web/` and `src/` within budget; covered by a file_search test.
- **Pitfalls:** keep an explicit `path: ".git"` working.

## 2. Broad `web/` search over 8 KB

- **Status:** open
- **Category:** token cost
- **Symptom:** `unarchive|/remove` in `web` returned 9930 bytes, mostly CSS and the sessions page.
- **Proposed fix:** group matches by file with a per-file cap ("N more in this file").
- **Acceptance:** that query returns under 8 KB and still names every matching file.

## 3. Repeated empty searches to find a route's UI caller

- **Status:** open
- **Category:** workflow friction
- **Symptom:** finding whether any page calls `/models/agents/{id}/remove`, `/unarchive`, `DELETE /models/agents/{id}` or `?archived=true` took ~15 calls of guessed literals, three empty in a row, because the client builds URLs by concatenation.
- **Proposed fix:** after two consecutive empty searches, suggest a `find: true` query and likely files; optionally match route segments split across string concatenation.
- **Acceptance:** a second empty search shows a concrete `Next:` call.

## 4. Improvements README exceeds one read page

- **Status:** open (same as the README item in [session-42594818-tool-friction](session-42594818-tool-friction.md))
- **Evidence:** `file_read` limit 80 returned 10753 bytes (over 8192).
- **Proposed fix:** move the Archive list to `archive/README.md`.

Back to [index](../index.md).
