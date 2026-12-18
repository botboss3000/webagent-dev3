---
status: done
summary: Archived, done. Tool friction from session 42594818 (chat header tap highlight).
---

# Tool friction from session 42594818 (chat header tap highlight)

**Archived 2026-12-13.** Every item is done or closed: 1 (`e4f60b71`), 2 (`0b126ede`), 6 (`1e1b43e7`), 7 (codebase_admin skill), 11 (`7819eea6`), 12 (`a447de4a`), 13, 15 and 16 (`7f7fac37`), 14 (`65d3d4a6`); 3-5 agent error; 8-10 lost and recorded as agent error. Follow-ups are in [session-42594818-release-friction](session-42594818-release-friction.md).

Found 2026-12-12 while fixing an Android Chrome tap flash on the chat header
(broker task `chat-head-tap-highlight`). Each item cost a retry or an oversized
result. Re-verify against current source before fixing; nothing here was traced
into code yet (all root causes are assumed).

## 1. file_search: broad regex returns 33 KB, cut short (reports r1, r2)

- **Status:** done (`e4f60b71`)
- **Category:** workflow friction, token cost
- **Symptom:** `file_search` query `chat-header|tap-highlight|focus-visible`, path `web`, glob `*.css` returned 33319 bytes, truncated, mostly admin pages unrelated to chat.
- **Evidence:** result `full_output_bytes: 33319`, `context_truncated: true`.
- **Root cause (assumed):** no per-call `limit`; truncated output lists lines rather than per-file counts. Archive item `file-search-budget` added a `Next:` hint, but the preview here did not show it before cut-off.
- **Code locations:** file_search tool implementation and its `tool.json` hints (search `context_truncated`).
- **Proposed fix:** when output exceeds the budget, return per-file match counts first (so the caller narrows path/glob), and accept an optional `limit`. Alternative: guidance only.
- **Acceptance:** a fixture search over `web` with a common token returns under 8 KB with per-file counts and a `Next:` call.
- **Release lane:** Rust tool + test.
- **Pitfalls:** keep the existing `Next:` hint; do not drop matches silently.

## 2. browser_input: read-before-input rule not in the skill (report r3)

- **Status:** done (`0b126ede`)
- **Category:** guidance gap
- **Symptom:** `browser_input` click on `.chat-panel-head` refused: "Read the current page (a region containing the target) before each input action". A prior `navigate`, `screenshot` and `measure` did not count.
- **Proposed fix:** state the rule in the browser_input skill and name the working call in the refusal (`browser_read` `action: "read"` with the same `selector`).
- **Acceptance:** refusal text contains the exact next call; skill mentions the rule.
- **Release lane:** live-file (skill) plus the refusal text.

## 3. browser_read script: `text` taken for the script body (report r5)

- **Status:** closed, agent error: the call put a JS body in `text` instead of `steps`, and the refusal named the steps requirement; nothing to build
- **Category:** guidance gap
- **Symptom:** `browser_read` `action: "script"` with a JS body in `text` refused: "a script needs 1 to 20 steps".
- **Proposed fix:** the refusal shows the `steps` shape and lists the step actions; the skill gives one example.
- **Release lane:** refusal text + live-file skill.

## 4. Many one-call round trips (report r4)

- **Status:** closed, agent error: base guidance already says to batch independent calls; nothing to build
- **Category:** token cost
- **Symptom:** 15+ tool calls, largely read → click → screenshot round trips in the browser.
- **Proposed fix:** document batching read+input+screenshot in one `browser_input` `steps` call (if supported) in the skill, or support it.
- **Release lane:** live-file skill (or Rust if unsupported).

## 5. build_work finish exposes fields it refuses (report r6)

- **Status:** closed, agent error: the refusal named the accepted fields; nothing to build
- **Category:** guidance gap
- **Symptom:** `finish` with `summary` and `acceptance` refused: "finish takes broker_id and expected_inputs_sha256 ... and nothing else". The schema offers both fields.
- **Proposed fix:** the build_work skill shows the exact two-field finish call; `acceptance` docs say which action takes it.
- **Release lane:** live-file skill.

## 6. docs/improvements/README.md over the read budget (report r7)

- **Status:** done (`1e1b43e7`)
- **Category:** token cost
- **Symptom:** reading the README (template + topics + archive list) returned 10846 bytes for 80 lines.
- **Proposed fix:** move the Archive list to `archive/README.md` so the template and open topics stay small.
- **Release lane:** live-file (docs).

## Status update (2026-12-12)

- Item 1 done (job `e4f60b71`: `search_limits` caps output inside `tool_result_preview_bytes`).
- Item 2 done (job `0b126ede`: the refusal names `browser_read` `action:"read"` with the same selector).
- Items 3 and 4: agent error; the browser skills already document the call shapes and batching.
- Item 6 done (job `1e1b43e7`: archive list removed from the improvements README, now 4.2 KB).
- Items 7-15 were live in job `140025c6` but never promoted to the checkout and were lost when the checkout and release were reconciled. Items 7, 11 and 12-15 are restored below; items 8-10 could not be recovered (reports r8-r10: empty searches for refusal text in the wrong folder, recorded as agent error).

## 7. Guidance: never release an unreproduced cause

- **Status:** done (codebase_admin skill, Evidence section)

## 11. file_write result over the preview hides the new digest (reports r11, r12)

- **Status:** done (job 7819eea6): echoed diff cut at 4000 characters, see release-friction item 15
- **Category:** token cost
- **Symptom:** a whole-file `file_write` result (with its diff) exceeded the tool-result preview, so `workspace_inputs_sha256` was cut off and the next edit needed a `build_work status` call to get it.
- **Fix:** put `workspace_inputs_sha256` first in the write result and bound the diff.
- **Release lane:** Rust (worker write result) + test.

## 12. finish `sync_decision: "synchronize"` can never succeed alone

- **Status:** done (`a447de4a`: both `synchronize` replies now name the next step)
- **Category:** workflow friction
- **Symptom:** two `finish` calls with `synchronize` on a drifted `docs/improvements/README.md` both returned `needs_synchronization` with the same digest.
- **Code:** `build-service/host.py` ~L8621-8625 returns `needs_synchronization` for every `synchronize` decision.
- **Fix:** say in that result what synchronizing needs (merge the live file into the draft, then `finish` without a decision, or `proceed`).
- **Release lane:** broker (Python) + `tests/test_*.py`.

## 13. Partly applied release: blocker and reconcile choices unclear (reports r14, r15)

- **Status:** done (job 7f7fac37): `_unresolved_release_error` in `build-service/host.py` names the job and the reconcile choices that can work
- **Category:** workflow friction
- **Symptom:** release `8dd7d859` ended uncertain (checkout changed during promotion); the next release `dd52c8b3` built fully and failed at publish with "Reconcile uncertain publication first", naming no job. `reconcile` `mark_not_installed` was then refused ("release assets are active; adopt it instead"); `adopt` worked but left `checkout_promotion: conflicted`, and the closed task kept its claims until abandoned.
- **Fix:** name the blocking job and the working `reconcile` call in the publish refusal; offer only the choices that can work; check reconcile before the slow build, not after.
- **Release lane:** broker (Python) + test.

## 14. Draft file_search refuses regex (report r16)

- **Status:** done (job 65d3d4a6), see release-friction item 13
- **Category:** guidance gap
- **Symptom:** `file_search` with `broker_id` and `regex: true` refused: "A private-draft file_search accepts limit, path, query". Published search takes regex and treats `|` as alternation.
- **Fix:** accept regex in draft search, or state the limit in the file_search skill.
- **Release lane:** broker or live-file skill.

## 15. Queued patch refusal needs a reread (report r17)

- **Status:** done (job 7f7fac37): `queued_patch_fit` says when the refreshed file already contains the change
- **Category:** token cost
- **Symptom:** a queued `file_edit` was refused twice after the task was refreshed to new source ("changed upstream in or next to the patched lines"); the refreshed file already held the change, found only by rereading it.
- **Fix:** say in the refusal when the refreshed file already contains the patch's new text.
- **Release lane:** broker (Python) + test.

## 16. An abandoned task's preserved draft cannot be read (report r23)

- **Status:** done (job 7f7fac37): `broker_arguments` refuses only writes and begin on a closed task; no dedicated test
- **Category:** workflow friction
- **Symptom:** `abandon` of `friction-docs-redo` returned `draft_preserved: true`, but `file_read` with that `broker_id` was refused "Broker work is closed; use broker_id=new for separate work", so lost spec text had to be searched for in compacted history.
- **Fix:** allow read-only `file_read`/`file_search` on a closed or abandoned task's preserved draft.
- **Release lane:** broker (Python) + test.

---
Index: [docs/index.md](../../index.md)
