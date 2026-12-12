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

## 5. `file_edit` edits[N] mismatch gives no index base or near match

- **Status:** open
- **Category:** tool refusal hint
- **Symptom:** a multi-pair `file_edit` was refused with "edits[3].old_text must match exactly once but matched 0 times; no edit was applied. Reread the file and copy old_text exactly, including whitespace". It did not say whether the index is 0- or 1-based or show the closest line, so an escaping difference had to be found by rereading.
- **Proposed fix:** state the index base (or quote the pair's first line) and show the nearest near-match line with its line number.
- **Acceptance:** a test refusal names the pair unambiguously and includes a near-match line.
- **Lane:** tool code (codebase_admin file_edit).

## 6. `browser_input` click fails with a bare backend error

- **Status:** open
- **Category:** tool refusal hint
- **Symptom:** `browser_input` click with selector `text=Archive or leave` returned "Private browser backend failed (InvalidElementStateException); credentials were not returned", with no word on which selector syntaxes are accepted.
- **Proposed fix:** map InvalidElementStateException (and unsupported selector prefixes) to a refusal naming accepted syntax (CSS) and a working next call, e.g. `browser_read` `read` to get area selectors.
- **Acceptance:** the same call returns `browser_invalid_request` naming the accepted selector syntax; covered by a test.
- **Lane:** tool code (browser control).

Back to [index](../index.md).
