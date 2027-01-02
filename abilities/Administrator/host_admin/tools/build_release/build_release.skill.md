# build_release

Check and release broker work, and control its jobs. Calls run as the internal `build_work`
tool, so approvals and the deploy gate are unchanged. A field an action does not take is
ignored with a one-line `warning` instead of refused.

| Action | Takes |
| --- | --- |
| `check` | `check` (check, test, fmt, clippy, crate, ui_test, python_test, combined), `expected_inputs_sha256`; optional `test_filter` (test), `feature_profile` (check), `ui_tests`/`source` (ui_test), `python_tests` (python_test, required), `parts` (combined, required), `fmt_write` (fmt), `timeout_seconds` |
| `finish` | `expected_inputs_sha256`, `requests` (the `u` labels it delivers); optional `part`, `if_checked`, `decisions`; after `needs_decision`, `sync_decision` + `expected_sync_digest` |
| `reopen` | `expected_revision`, `expected_epoch`, `request_id` (from build_status status) |
| `abandon` | none for your task; admin: `task_id`, `reason` (optional `task_key`) |
| `wait` / `cancel` | `job_id` (`wait` without it follows your queued claim request) |
| `decide` | `sync_decision`, `expected_sync_digest` (a paused job) |
| `pause`, `resume`, `priority` | `job_id` (+ `phase_id`, `priority`) |
| `accept_ui_failure` | `job_id`, `paths` (the failing UI test files), `reason` |
| `evidence` | `criterion`, `evidence`, optional `checks` (only when `next_step` asks) |
| `dispute` | `findings`: `[{"number": 3, "reason": "why it is wrong, and the proof"}]` (a release the build audit sent back) |
| `build_settings` | `audit_tries` (1 to 10; 0 takes it back), `reason` (3 to 300 characters): more auditor runs for your build when they keep ending without a verdict; also for an audit under way |
| `reconcile`, `rebuild_checkout` | administrators; see their hints |
| `prepare_dependency_cache`, `retry_verified_failed_release`, `retry_packaging_release` | for "Verified runtime dependency bases unavailable": cache refresh, then retry with `job_id`, `expected_revision`, `expected_epoch` |
| `production_request` | optional `bump`, `notes`; an administrator approves it on the Builds page |
| `lesson_flag` | `task_id`, `lesson_id`, `reason` (10 to 500 characters), `proof` (`job:<id>`, `file:<path>:<line>` or `error:<text>`): report a hint that was wrong or misleading |
| `lesson_answer` | `task_id`, `answers` (`lesson_id`, `answer`: `helped`, `not_needed` or `wrong` with a `reason`), optional `missing`: which shown hints helped |

## Build lessons

A broker reply can carry `lessons`: short hints from earlier mistakes, with `lessons_note`.
Read a fitting hint and follow it. If it is wrong or misleading, flag it once with
`action=lesson_flag` (the task must have been shown that lesson; use a job of the task as proof
when you can). Other sessions see the hint marked flagged; your words stay private.

Once your release is live, its result names the hints you have not answered (`lessons_to_answer`). Answer them all in one
`action=lesson_answer`: hints that never help are retired by these answers. Nothing waits for them.

## Checks, in order

`expected_inputs_sha256` is the `workspace_inputs_sha256` of your latest write. A check that
still waits runs on your newest draft and keeps its place, so go on editing and don't order it again; edit nothing
while a check runs. For Rust: `crate` after each round of edits, then `check`
(`feature_profile` default; also live/core when shared host code or optional crates change),
`test` with `test_filter` for changed modules (`tools::` runs every test below it) and new tests, then `fmt` and `clippy`. `fmt` with `fmt_write: true`
writes the formatted text of your own changed Rust files into your draft (send the new digest it names next) instead of listing the changes.
After a round of Rust edits, send these as ONE `check=combined` with `parts` (for example
`["compile:default", "compile:live", "test:<module>"]`): one test build serves every test part, each part
reports its own result, and a part already passed on these inputs is skipped.
A check that names a test or file your draft does not have is refused at once with the nearest real names: correct the
name or write the test first. A name the `note` calls not found may be made while the tests run; the check goes on.
`web/` changes pass `ui_test` before finish; `build-service/` changes pass `python_test`.
Include `compile:core` in that combined check: finish if_checked and then_release take it as evidence only then.
Add `compile:stable` when you change features, optional crates, ability crates or crate boundaries: it compiles
the feature set of `rebuild --mode stable`. It is never required.
For `build-service/` changes, `python_test` with `python_tests: ["gate"]` runs exactly the files the release's
broker test gate runs; passed on unchanged inputs, the release skips its own gate.
In Auto mode, add `then_release: true` to that last check to have the broker finish for you when it passes;
your edits wait until then (`check_release_cancel` lifts it).
A task begun with `on` waits for that task's release; when the board asks "release alone?" and the user says yes,
send `stack_alone`: the release then applies only your own changes.
To change something in a release that still waits in the queue, send `withdraw`, edit, and finish again within 4 hours:
it takes its old queue place, and other builds go ahead meanwhile. `cancel` gives the place up.
Guidance and JSON need no Rust checks. A known unrelated UI failure: set `ui_waivers`
with build_edit first.

## Finish

`decisions` tells the build auditors what was already decided and would look like a mistake
without it, one text each: who decided, what, why, the accepted downside (`codebase_admin`
"Decisions already made"). Otherwise leave it out.

finish, check and wait return a job ID at once and the job runs in the background; a notice
wakes you when it ends or stalls. Keep working while it runs if independent steps are left
(read callers, write docs, review the diff, answer other requests), but never edit the task's
own files while its check or release runs (the result goes stale). End your turn only when nothing else
is left. A completed release commits its paths and closes the task itself: report
the stages table and commit hash. On failure read `failure_line` and `failing_tests`, fix,
rerun those tests with `check=test`, then `reopen` (release failed before deploying) and
finish again. Never repeat an uncertain finish; read build_status status first.

## Sent back by the build audit

A send-back lists numbered findings. When its message says the user is asked what to do, change
nothing until the answer comes. Otherwise, for each finding:

- It is right: fix it and, once the release has ended, `reopen` and finish again. Another fix than
  the one asked for needs no dispute; the next look judges whether the harm is gone.
- It is wrong and you can prove it: `action=dispute`, with every finding you contest in ONE call.
  Name proof the auditor can open (file and line, check job, user message, earlier decision). A
  claim without proof does not win.

After a dispute change nothing in the task: a changed draft ends it. End your turn; a message
brings the answer within about 15 minutes. A finding that stood is fixed; contesting it again asks
the user, so do that only with new proof.
