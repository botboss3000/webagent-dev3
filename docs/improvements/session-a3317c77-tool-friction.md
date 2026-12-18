---
status: open
summary: Legacy backlog. Search timeouts and empty searches, broker sync and notice gaps, file-tool and browser guidance, ui_test load errors.
---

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
- **Proposed fix:** after two consecutive empty searches, suggest a `find: true` query and likely files; optionally match route segments split across string concatenation. Also return an explicit `No matches in <path>` line with a zero count: a hitless search currently returns an empty string, which reads like a failed call (session 194ec7be, report r2).
- **Acceptance:** a second empty search shows a concrete `Next:` call; a hitless search returns `No matches in <path>` and a zero count.

## 4. Improvements README exceeds one read page

- **Status:** open (same as the README item in the archived spec `session-42594818-tool-friction`)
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

## 7. Broker `proceed` goes stale when the drift list shrinks

- **Status:** open
- **Category:** broker bug, workflow friction
- **Symptom:** job `753f6fa4` (task `agent-sidebar-preferences`) was answered `decide proceed` for digest `7376bb…` (3 drifted files: `config/web/chat/chat-header.json`, `docs/web-chat-config.md`, missing `docs/improvements/archive/README.md`). It returned `queued`, then stopped again at `checking_checkout` / `needs_decision` with digest `66b0a4…` (only the README left, after the other task deployed). It never resumed; it had to be cancelled, the task reopened, and a new job (`27e0196a`) released.
- **Verified cause:** `build-service/host.py` `_sync_job` (near line 5144) recomputes the report before the first effect and requires `job["sync_ack_digest"] == report["digest"]`; `decide` (near line 8630) stores the exact digest. A drift set that only shrinks (a subset of the acknowledged files, no new `affected_by_build` or conflicts) still mismatches.
- **Proposed fix:** store the acknowledged file set; let `_sync_job` pass when the new drift is a subset of it with no new conflicts. Otherwise make the job's notice say "drift changed; decide again with digest X".
- **Acceptance:** a broker test where drift shrinks between `decide proceed` and the effect gate continues without a second decision; a grown drift set still pauses.
- **Lane:** broker (`build-service/`), `tests/test_*.py`.

## 8. `finish` on a task with a paused job silently reattaches

- **Status:** open
- **Category:** broker/tool feedback
- **Symptom:** two `finish` calls (one with `sync_decision: proceed` and the current digest) while `753f6fa4` sat in `needs_decision` returned `status: running` for the same job id, but `status` still showed `needs_decision` and `busy: false`.
- **Assumed (not traced):** finish on a closed task returns the existing job's background call without applying the decision.
- **Proposed fix:** return `needs_decision` with the report and name `decide` (with the current digest) instead of `running`.
- **Acceptance:** a test that finish against a paused job never reports `running`.

## 9. `build_work cancel` returns the whole job record

- **Status:** open
- **Category:** token cost
- **Evidence:** cancel of `753f6fa4` returned 137 687 bytes.
- **Proposed fix:** return `job_id`, `disposition`, `affected_job_ids` and the next step (`reopen` with revision/epoch); the record stays on `status detail=`.

## 10. Repeat guard holds a finish after reopen

- **Status:** open
- **Category:** tool friction
- **Symptom:** after `cancel` closed the task, `finish` was refused ("reopen first"); after `reopen`, the identical `finish` was held as `possible_duplicate` and needed `_repeat_of`.
- **Proposed fix:** do not count a call whose result made no change (refused/closed) as a duplicate, or clear the guard for a task after a state-changing call on it.

## 11. Locating code in `build-service/host.py` (692 KB) took 3 paged reads

- **Status:** open
- **Category:** token cost
- **Proposed fix:** regex `file_search` results in large files should show the enclosing function range for every hit (some hits had none), so one read suffices.

## 12. `ui_design` skill loads as one 30 KB result

- **Status:** open
- **Category:** token cost, guidance
- **Evidence:** `load_skill` `codebase_admin/selectable/ui_design` returned 30 727 bytes (31 643 with envelope; report r18) for a sidebar change that needed only the mobile/desktop, theming-token, live-update and browser-fixture rules.
- **Proposed fix:** keep `ui_design` as a short core (one layout for phone and desktop, theme tokens, browser fixture, patch-don't-rebuild) and move the long sections (option lists and config pages, edge fades and scroll corners, haptics and tap highlight, borders and connected menus) into their own selectable skills listed from the core.
- **Acceptance:** the core loads under 8 KB; each moved section is reachable by `list_skills` query (for example "option list", "haptics").
- **Lane:** live guidance (skill files), no build.

## 13. A job resumed by `decide` sends no completion notice

- **Status:** open
- **Category:** broker/tool feedback
- **Symptom:** release job `5f0ca924` (task `agent-sidebar-ui`) was started by `finish` (background call `bg_db5ae628…`), paused at `checking_checkout` / `needs_decision`, and a background notice reported the pause. `build_work decide proceed` (digest `3ce9d7…`) returned `queued`. The job then completed and promoted, but no completion notice reached the session; it was found only by `build_work status` after the user asked. Release 2 (job `753f6fa4`) also went silent after a `decide`.
- **Assumed (not traced):** the session's notice comes from the background call `finish` opened, which ended at the pause; `decide` restarts the job without opening or reattaching a watched call.
- **Proposed fix:** `decide` that resumes a job returns a background `call_id` (or reattaches the job to one), so its completion, failure or next pause is delivered like any `finish`.
- **Acceptance:** a broker/tool test pauses a job for drift, answers `decide proceed`, and asserts exactly one terminal notice reaches the session.
- **Lane:** broker (`build-service/`) and the `build_work` tool; `tests/test_*.py`.

## 14. A paused job's drift report is stale when read

- **Status:** open
- **Category:** broker/tool feedback
- **Symptom:** `build_work status` for paused job `5f0ca924` showed one drifted file (digest `f6fc4f…`, the missing `docs/improvements/archive/README.md`). `decide proceed` with that digest was refused "Synchronization decision is stale" and returned three files (digest `3ce9d7…`, adding `config/web/chat/chat-header.json` and `docs/web-chat-config.md`).
- **Proposed fix:** `status` on a paused job recomputes the drift report (as `decide` does), or marks the stored one with when it was taken and says it may be stale.
- **Acceptance:** a test changes the checkout after a pause and asserts `status` returns the digest `decide` accepts.

## 15. `status detail=tests` is empty for `ui_test` checks

- **Status:** open
- **Category:** tool feedback
- **Symptom:** ui_test check `5e962fe4` completed, but its notice cut the test list off; `status detail=tests` with `test_filter` `agent_sidebar` and `sidebar` both returned `total: 0`, so it could not be confirmed that `web/shell/agent-sidebar.browser.test.mjs` and `agent-sidebar-state.test.mjs` ran. (Same gap as release 1's check `608a8267`.)
- **Proposed fix:** record per-file ui_test results under `detail=tests` (file, pass/fail, duration), and list the requested `ui_tests` first in the notice instead of cutting them off.
- **Acceptance:** a ui_test check naming two files returns both under `detail=tests`.
- **Recurred:** checks `d8f48e00` (task `agent-sidebar-edit-mode`) and `4ca82212` (task `agent-sidebar-filter-align`) passed with `ui_tests` naming `web/shell/agent-sidebar.browser.test.mjs`, but each notice showed only the alphabetical tail of the file list ("…n/shelf.browser.test.mjs, …"), which never included that file.

## 16. `file_read` with `broker_id: "new"` is refused although the schema says `new` applies to reads

- **Status:** open (report r23)
- **Category:** tool feedback, guidance gap
- **Symptom:** `file_read({"path":"web/shell/shell.css","broker_id":"new","offset":95,"limit":42})` with no open broker work returned `error_kind: broker_rejected`, "No current broker work; start with action=begin, a label and a summary", next: "This path is app source, which needs broker work…". The file_edit/file_write `broker_id` descriptions say "new applies only to reads", and file_list says "new creates independent isolated work in this operation". Workaround: omit `broker_id` to read published source.
- **Proposed fix:** either (a) treat `broker_id: "new"` on a read as a published-source read, or (b) drop the `new` wording from the read tools' descriptions and make the refusal say "omit broker_id to read published source".
- **Verified:** the refusal text. **Assumed:** where the `new` selector is resolved for reads (not traced).
- **Acceptance:** a file-tool dispatch test where `file_read` with `broker_id:"new"` and no open work either succeeds or returns a hint naming the working call.

## 17. File-tool guidance offers `root: "sandbox"` to an agent that cannot use it

- **Status:** open (report r24)
- **Category:** guidance gap
- **Symptom:** following the file_write/file_edit guidance ("`root: \"sandbox\"` works in this conversation's sandbox folder"), `file_write({"root":"sandbox","path":"improvement-drafts/session-a3317c77-pending.md","mode":"create",…})` was denied: "root sandbox uses the Sandbox ability's sandbox_file tool, which this agent cannot use now". The draft specs then had nowhere to go without a broker task.
- **Proposed fix:** omit the sandbox paragraph (and the `root` enum value) from the file tools' skill and schema when the agent is not allowed `sandbox_file`, or state it is unavailable for this agent.
- **Acceptance:** for an agent without `sandbox_file`, the loaded file_write skill text does not offer `root: "sandbox"`.

## 18. A large file_edit result cuts off the new digest the next write needs

- **Status:** open (reports r30, r31)
- **Category:** tool result shape
- **Symptom:** a 4-pair `edits` call to `web/shell/agent-sidebar.browser.test.mjs` (task `agent-sidebar-context-menu`, request `menu-browser-test-1`) returned 10046 bytes. The context cut it at about 8192 bytes inside the echoed `diff`, so `workspace_inputs_sha256` (`0bdd1fc6…`), which sits after the diff, was hidden. The next write needs it, so the agent paged the stored result back with `recall_compacted` (`tool_call_id`, `offset_chars: 8800`), which opened r31.
- **Proposed fix:** in the file_edit/file_write result, put `status`, `workspace_inputs_sha256` and `write_receipt` before `diff`, and cap the echoed diff (e.g. 4 KB, with `diff_truncated: true` and a pointer to `file_read`) so the result stays under the context cut.
- **Acceptance:** a file_edit whose diff exceeds 8 KB returns a result under 8192 bytes that still contains the new `workspace_inputs_sha256`; a test covers it.

## 19. browser_input cannot right-click or long-press

- **Status:** open (user request, no report)
- **Category:** tool capability gap
- **Symptom:** the sidebar agent menu (task `agent-sidebar-context-menu`, release `5ff09318`) opens on `contextmenu` (desktop) and on a 500 ms touch hold (phone). `browser_input` offers click, type, press, touch (tap or drag), wheel, pinch and hover only, so the agent could not open the menu on the live site and the release stayed unverified until the user tried it. A `script` with raw JavaScript is refused ("a script needs 1 to 20 steps"); there is no way to dispatch the event.
- **Proposed fix:** add `"button": "right"` to `click` (a real right mouse press that fires `contextmenu`), and `hold_ms` (e.g. 100–3000) to `touch` without `dx`/`dy` so it presses, waits, then lifts. Both go through the same fresh-read and approval rules as `click`/`touch`; document them in the browser_input skill table and add `hints` for the new arguments.
- **Acceptance:** a browser-control test page that logs `contextmenu` and a held touch sees one `contextmenu` from `click` with `button: right`, and a `touch` with `hold_ms: 600` on a phone screen produces pointerdown, no pointerup for at least 600 ms, then pointerup; on the live app, right-click and long-press each open `.nav-agent-menu`.

## 20. A ui_test file that fails to load reports only the stack tail

- **Status:** open (no report; found in task `agent-menu-keyboard-test`)
- **Category:** notice content
- **Symptom:** jobs `ed4dc25c` and `d83047c5` failed in about 32 ms while Node loaded `web/shell/agent-sidebar.browser.test.mjs`. The notice and `build_work status detail=tests` showed only the end of the ESM loader stack (`afterResolve … getOrCreateModuleJob`); `entries` was empty and `failure_line` was `""`. The error line naming the cause (most likely a duplicate `const` in the same test scope) was cut off. The agent spent a third run (`10f8624a`, an untouched fixture) to rule out the test machine, then fixed it by guessing (renaming variables; `efc27121` passed).
- **Proposed fix:** when a fixture file fails before any test runs, set `failure_line` to the first `SyntaxError`/`Error` line of its output (with file:line when given) and put it at the start of the notice, not the tail.
- **Acceptance:** a Python test feeds a load-failure output with a leading `SyntaxError: Identifier 'x' has already been declared` and a long stack; the summary and `failure_line` contain that line.

## 21. A claim-grant notice does not say whether the queued edit was applied

- **Status:** open (no report; task `ui-check-summary-skipped-count`)
- **Category:** notice content / queued edits
- **Symptom:** a `file_edit` to `build-service/host.py` (request `ui-summary-skip-count-1`) was refused behind task `clearer-ui-test-and-task-refusals` and queued; `build_work wait` said the broker would apply it at its turn and the notice would say whether it did or which files to redo. The claims_granted notice said only "Repeat the call that was refused … edits already in your draft are kept". The edit was not in the draft (a search for its text found nothing), so the agent re-sent it (`ui-summary-skip-count-2`).
- **Proposed fix:** the claims_granted notice states `queued edit applied` or `queued edit not applied: <reason>; redo <paths>`, as the wait result promises.
- **Acceptance:** a test grants claims to a task with a queued patch that still fits (notice says applied, draft has it) and one that no longer fits (notice names the path to redo).

## 22. Broker-code release notices show only Docker build output

- **Status:** open (no report)
- **Category:** notice content
- **Symptom:** the completion notice for release `5d2cf875` (a `build-service/host.py` change) was a page of image-build log lines ending "Verified existing loop image reused"; it did not say in one line that the change was live. UI releases say "UI assets served from frozen release".
- **Proposed fix:** start every release completion notice with a one-line outcome (what was promoted and where it now runs), and drop or cap the build log tail on success.
- **Acceptance:** a completed broker-code release notice's first line names the outcome; a test covers the summary.

## 23. Guidance: new steps in long browser tests can clash with earlier names

- **Status:** open (no report)
- **Category:** guidance gap
- **Symptom:** a step added inside a long test in `web/shell/agent-sidebar.browser.test.mjs` declared `const` names that were most likely already used in the same test function, so the file failed to load (see item 20). Nothing in the `ui_design` guidance warns about this.
- **Proposed fix:** one line in the `ui_design` skill's verification section: wrap a step added to an existing long test in its own `{ … }` block, or give its names a distinct prefix.
- **Acceptance:** the line is in the skill; its size stays within the limit tracked by item 12.

## 24. Long docs and topic files exceed one read page

- **Status:** open (reports r1, r2)
- **Category:** token cost, workflow friction
- **Symptom:** answering "how does a run resume after a restart" needed three `file_read` pages of `docs/recovery-policy.md` (21 353 bytes, 285 lines; 8 674 + 9 570 + 6 475 bytes), one page of `docs/improvements/README.md` (5 573) and two of this 18 913-byte file; the step ran 15+ tool calls. Passing `limit: 120` to `file_read` returns over the default 6 000-byte page and, at 200 lines, over 8 KB, so a "one page" read is not guaranteed.
- **Proposed fix:** (a) `file_read` applies its byte cap even when `limit` is given, refusing or truncating to the cap with `next_offset`; (b) `file_read` gains `outline: true` for markdown and source, returning heading or function, line and offset so one call targets the right section; (c) keep new docs under about 8 KB, splitting long reference material (recovery-policy's sections already stand alone).
- **Acceptance:** `outline` on `docs/recovery-policy.md` lists every section heading under 2 KB; a `limit: 200` read of a 21 KB file returns at most 8 192 bytes plus `next_offset`.
- **Lane:** tool code (`file_read` in the `codebase_admin` ability), plus docs edits.

## 25. `build_work status` returns every open task's full record

- **Status:** open (report r3)
- **Category:** token cost, tool result shape
- **Symptom:** `build_work status` with 42 open tasks returned 31 405 bytes (context cut at 8 KB; `own` listed complete closed tasks with their whole release history) when the call was only checking for open work before a docs-only task.
- **Proposed fix:** default `status` to the current task plus a one-line row per other open task (id, task_id, state), capped under 8 KB with `next_offset`; keep full records behind `detail` or a named broker task.
- **Acceptance:** with 40+ open tasks, `status` returns under 8 KB, names the current task, and pages the rest with `next_offset`; a test covers the summary.

Back to [index](../index.md).
