# build_edit

Begin and manage broker work. One task per independently deployable outcome; edits go
through `file_edit`/`file_write`, which continue your current task but never start one.
Calls run as the internal `build_work` tool. A field an action does not take is ignored
with a one-line `warning` instead of refused.

| Action | Takes |
| --- | --- |
| `begin` | `broker_id: new`, `label` (unique lowercase hyphenated slug), `summary` (one sentence; it becomes the release note), optional `paths`, `on`, `alternative_of` with `version`, `issues` |
| `review` | none: `expected_inputs_sha256`, per-file counts and a bounded diff |
| `reservations` / `reserve` | none / `paths`, `expected_revision`, `expected_epoch` |
| `rebase` | `expected_revision`, `expected_epoch`, `request_id`; conflicting files in `keep_draft`, `take_live` or `revert` |
| `take_over` | `task_id`, optional `reason`: recover a stopped task with its draft and claims; "Take over broker task X and continue it" (a task restored on the Builds page) means this with `task_id` X |
| `recover`, `heartbeat` | `expected_revision`, `expected_epoch` (rarely needed) |
| `suspend` | none: drops claims, keeps the draft until 7 days without work, then it is deleted for good; a refusal names the blocking job and the call that clears it |
| `note` / `note_remove` | `target_task_id`, `reason` / `note_id`, `kind` (clear needs `reason`) |
| `ui_waivers` | the full list of `{test: "web/x.test.mjs::exact name", reason}` (≤ 8); `[]` clears |

- Working on tracker issues: pass their numbers in `begin` `issues` (or write "issue #12" in the summary). The
  tracker then claims them while the task is open and marks them unverified by the release commit, so no
  `issue_manage` claim is needed. Once it is live, check each fix yourself and `resolve` its entry (skill `issue_manage`,
  "Close what you fixed"); never leave that to the user.
- Order: `begin` before the first write; the first write quotes `begin`'s
  `workspace_inputs_sha256`. A closed task (failed release) is reopened with build_release
  `reopen` before any edit or waiver.
- Claims are advisory except root build files (`Cargo.toml`, `Cargo.lock`, `Dockerfile`)
  and binaries. An edit refused with `ownership_conflict` is kept and queued: call
  build_release `wait` with your `broker_id` (no `job_id`); end your turn if no other work is left.
- Before changing a tool's arguments, results or name, search the whole published source for
  every caller (file_search with `regex: true` and no `path`, one search per changed name: the
  tool, each argument key, each result field) and list the files in your task list `Plan:`
  line. A "Search incomplete" result or 200 matches is not proof of none: narrow with
  `file_glob` and repeat. Update the tool's `.tool.json` hints, its skill and every caller in
  the same task.
- `overlaps` in a `begin` (with `paths`) or first-edit result lists other open tasks whose work meets yours
  (same file, an import, a crate dependency), each with its session and purpose. Read each purpose; when your change
  affects theirs, leave a `note` on that task. When one of them releases, a board note names its landed files and
  commit: reread those files before your next edit.
- To build on such a task's unreleased work instead of redoing it, `begin` with `on` (its Broker ID; one level):
  your draft starts from its draft and holds only your change. The broker re-fits you when its draft changes and wakes
  you, and moves you onto published source when it releases or ends. Your release waits for its release.
- Asked for several versions of something on screen, begin one task per version, each with the same
  `alternative_of` ("chat header") and its own `version` ("A", "B"). An administrator with the live preview on
  sees one at a time and switches between them. When the user has chosen, keep that task and abandon the others
  (`build_release` with `action` `abandon`).
- A Cargo.toml edit may add only crates already in Cargo.lock.
- When you name another session's task, link it as `[<session name>](/app?session_id=<id>)`.
