---
status: living
covers: build-service/lessons.py, build-service/docs_index.py, build-service/host.py, build-service/audit.py, config/system/build-lessons.json, crates/modules/configuration/src/build_lessons.rs, crates/modules/administration/host/api/lessons.rs, src/api/credential_routes.rs, web/admin/pages/builds/lessons.js, web/admin/pages/builds/builds.js, web/admin/pages/builds/builds.css, docs/build-lessons.md
summary: Build lessons: short hints shown to building sessions at edit and failure, how they are matched and bounded, answers, automatic retirement, flags and suggested candidates, what the Builds page shows, and which numbers are measured
---

# Build lessons

Build lessons are short hints written from mistakes that happened in real build tasks. A session
sees a hint at the moment it can act on it: once when it starts, edits files that match the lesson, or
runs preflight before handing in, and once when a failing job matches the lesson's test or error text. The broker adds
the hints to its normal reply; a lesson never blocks a build and never changes a verdict.

Hints are on. `enabled` in the live settings file turns all of them on or off without a build. Lessons are
added and changed in the **Lessons** row on **Admin > Builds** or through the administrator route
`PUT /api/v3/admin/lessons`; a building session may add one there without asking first, with its session name
in `approved_by`. The broker reads the file fresh, the administrator routes save it
after the same validation, and the Builds page lists flags, suggestions and active lessons.

## Terms

- **Lesson**: an id, a hint of at most 240 characters, matching rules, and a state (`active` or
  `retired`). Ids are lowercase words with hyphens and are never reused.
- **Moment**: `edit` (a task begins with `paths`, any of its edits applies, or `preflight` runs) or `failure` (a
  failed job's test or error matches).
- **Matcher**: `paths` are globs for `edit`; `tests` and `errors` are substrings for `failure`.
  At failure the broker uses the failing tests first and the error line only when no test name
  is known. A lesson that names only paths does not match a failure.
- **Flag**: a task owner's report that a hint was wrong or misleading. A flag is open until an
  administrator decides it as retire, change or keep.
- **Candidate**: a repeated failure shape or audit send-back key seen in at least `candidate_tasks` (default 3)
  different tasks within 30 days, shown as a suggestion, never as a lesson.

## File format

The settings file `config/system/build-lessons.json` has `enabled` (boolean), `lessons`
(list) and an optional `_instructions` text. Each lesson has:

| Field | Rule |
| --- | --- |
| `id` | required; lowercase words with hyphens, at most 80 characters, unique |
| `hint` | required; 1–240 characters; must not tell a session to skip a check, audit, approval or safeguard |
| `moments` | optional; non-empty subset of `edit`, `failure`; default `failure` |
| `paths` | optional; up to 64 globs, each at most 240 characters; a broad catch-all such as `*` or `crates/**` is refused |
| `tests` | optional; up to 64 test-name substrings (a test name is equal only if it contains the text) |
| `errors` | optional; up to 64 error-line substrings |
| `evidence` | optional; up to 50 short task or audit references |
| `state` | `active` (default) or `retired`; at most 200 active lessons (a reply stays small, see "Moments, order and limits") |
| `retired_reason` | required for retired lessons (3–500 characters); refused on active lessons |
| `approved_by`, `approved_at`, `review_after` | optional; approved_by names the user or the session that added it, approved_at and review_after use `YYYY-MM-DD` |

An active lesson needs at least one of `paths`, `tests` or `errors`. The same rules are enforced
by `build-service/lessons.py` and by `webagent_configuration::build_lessons` on the administrator
save route. The Builds page names broken entries. A broken file or a broken entry means no hints
from that entry, and a broken file never fails a build.

## Moments, order and limits

- At `edit`, a lesson matches when one of its `paths` globs matches a changed path or the `paths`
  sent with `begin`. Only lessons whose `moments` includes `edit` are considered.
- At `failure`, a lesson matches when one of its `tests` is a substring of a failing test name,
  or, when no test name is known, one of its `errors` is a substring of the failure line.
  `failure_kind` values `input-drift`, `authority` and `dependency` are not the change's fault
  and get neither hints nor candidates; tests that also failed on the published base or passed
  when run alone are ignored.
- `begin` and an edit match the paths they name, `preflight` every changed path of the task.
- A reply has at most 10 hints at `edit` and 5 at `failure`, together under 4000 bytes: `scheduler.lesson_hints`
  (`edit`, `failure`, `reply_bytes`), changed live with `buildctl settings --set lesson_hints.edit=N`. An in-app agent's
  reply may hold fewer, so that it fits the tool result budget. A hint left out for a limit is not counted as shown and
  can come with a later reply. A task sees
  each lesson at most once per moment; changing a lesson's hint creates a new wording digest, so
  the new wording may show again.
- Matching order: failed test matches before error matches, then the more specific pattern, then
  the lesson that helped more tasks, then the id. For several matches in one reply, the same
  order chooses which fit under the limits.
- Matching runs outside the broker lock with a 200 ms limit. If it fails, the store is locked, or
  it takes longer, the broker logs it and answers without hints; the build reply is unchanged.
  The reply gains `lessons` only when there is a hint, with each entry `{id, hint, flagged}` and
  `flagged_text` on flagged hints, plus `lessons_note`.
- A flagged lesson stays active; its reply entry says it was reported as possibly wrong and
  `lessons_note` says how to flag a hint.

## Answers

When a task's release is live, its owner says once for each lesson the task was shown: `helped`, `not_needed` (it did not
apply) or `wrong` (with a reason of at least 10 characters). With them goes `missing`: the id of a lesson the session added,
or what a hint should have said. Nothing waits for the answers.

- **How:** `build_work action=lesson_answer` with `task_id`, `answers` (`lesson_id`, `answer`, `reason`) and `missing`, or
  `buildctl lessons --task TASK --answer ID=helped --answer ID=wrong:WHY --missing TEXT`. The reply's `to_answer` lists what
  is still open; without answers it only lists. Only the task's owner may answer, and only about lessons the task was shown.
- **Who is asked:** an in-app agent reads `lessons_to_answer` in the notice and status of its completed release until it has answered.
  Operators ask with `buildctl lessons --task TASK` after closing.
- **What counts:** an answer belongs to the lesson as it was then. Changing its hint, files, tests, errors or moments starts
  the count again. Answers are kept a year.

## Pruning

After each release the broker checks every active lesson (`_lessons_upkeep`) and retires one when a rule below holds. It
stays in the file with a `retired_reason` that starts with "Automatic:", so nothing is lost. Setting it back to `active`
brings it back; answers and flags from before that no longer count.

| Rule | Retired when |
| --- | --- |
| Its files are gone | none of its `paths` matches a file any more, though they did before, and it has no `tests` or `errors` |
| Reported as wrong | `wrong_sessions` (2) different sessions (chats, whatever their title) answered `wrong` or flagged it |
| Noise | at least `min_answers` (10) answers, `not_needed_percent` (80) of them `not_needed`, none `helped` |

A lesson is only marked as possibly outdated (`outdated_text` in its reply entry) when a name in its hint is gone from the
source, or when its files are gone but it still has tests or errors, or was brought back. How seldom it is shown never counts.
The settings are `scheduler.lesson_pruning`, live; `enabled` false turns retiring off and keeps the marks. The broker cannot
see that advice is no longer true while its names still exist: answers and `review_after` are for that.

## Flags

The owner of an open or recently closed task (up to 90 days) can flag a lesson that task was
shown. `build_work action=lesson_flag` or `buildctl lessons --flag ID --reason "..." --proof
job:ID` records it. The reason is 10–500 characters; the proof is `job:<id>` (the job must belong
to the task), `file:<path>:<line>` or `error:<text>`. Secrets are removed before storing, and the
reason is shown only to administrators on the Builds page, not to other sessions.

A flag is once per lesson and task. Administrators decide it:

- **Retire**: save the lesson with `state: retired` and a `retired_reason` first, then decide.
- **Change**: save different hint wording first, then decide; the decision records which wording
  it was about.
- **Keep**: keep the lesson active; an optional reply is posted as a note on the task's board.

When the lesson is already gone from the file, its open flags offer only Keep.
Deciding a flag never edits the lesson file itself; the file keeps its digest fence and history.

## Numbers and the Builds page

The Builds page reads `build_work action=lesson_admin` (`op: list`, `flag_decide`,
`candidate_state`, `collect`) and shows a collapsed **Lessons** row in the shared card of expandable
rows below the build lanes, on phone and desktop. Its count is the number of active lessons, or
**Error** when the read fails or the lesson file has a fault; inside are administrator lists,
hiding empty ones:

- **Reported as wrong** (open flags, with a count): hint, reason, proof, proof-job links, any
  lesson names that no source file has any more, and Retire, Change wording and Keep buttons.
- **Suggested** (candidates with at least `candidate_tasks`, default 3 from
  `scheduler-defaults.json`, different tasks): key, count, examples, and Write a lesson, Fixed
  another way and Ignore buttons.
- **Added or missing, say sessions**: hints that sessions added, or found missing, as their answers of the last 30 days say.
- **Active**: hint, when it applies, a "may be outdated" line with the names that are gone, `shown` (hints given), the
  answers (`helped`, `not_needed` as "Didn't apply", `wrong`), `flags` (open) and review date, with Change and Retire buttons.
- **Retired automatically**: lessons the broker retired, with the reason and a Bring back button. Lessons retired by a
  person or a session stay in the file with their reason and are not listed.
- **Released without answers**: tasks released in the last 14 days that left hints unanswered.

Shown lessons are kept 90 days in `shown`; flags stay while their lesson exists and for 90
days after it is removed; candidates and their task rows are kept 180 days. A daily background
scan (`lessons_tick`) reads top-level failed job receipts since its last run and revise findings
from `coordination/audit.sqlite`; an operator can run it on request with `buildctl lessons
--collect`. It never scans job archive folders.

## Auditor message

An active `edit` lesson matching the changed files is listed in the auditor's opening message
under **Known mistakes in these files** (at most 5), with the note that a lesson is not a request
and a missed one is a fault only with proven harm. When no lesson matches, the message is
unchanged.

## Risks and limits

Lessons are hints, not checks. A wrong hint is corrected by editing the wording or retiring it;
the answers and flags show whether it reaches too many tasks. The file and all actions
are administrator-only, the broker validates the file before every use, and every matching fault
is isolated from the build reply. The roadmap for automating drafting, publishing and removal is
in `docs/roadmap/build-lessons-automation.md`.
