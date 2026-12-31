---
status: wip
summary: Live preview - an administrator sees the unreleased page edits of every open task combined in the real app; how the copy is merged, conflicts and versions, a task's own view, and what is released so far
covers: build-service/live_preview.py
---

# Live preview

Live preview shows an administrator the page edits (`web/` and `config/web/`) of every open task, merged onto the
served release, in the app itself. It is a view: it never moves the queue, takes a claim, starts an audit or releases
anything. Everybody else always gets the release.

**In progress.** The broker's part below is live. The app part (the switch, serving the copy at `/app` and `/web/`, the
conflict bar; broker task `live-preview-app`) and the Builds page part (broker task `live-preview-builds`) are not
released, so nobody sees a copy yet.

## Which tasks, in which order

Releases that run or wait for their audit come first, then queued releases in queue order, then open tasks by the time
they began. A task joins with its first applied page edit. A release that failed or was sent back stays, marked so,
while its task is open for the fix or its place is kept. A released or abandoned task leaves.

A task that also changes files the app needs a back-end release for (anything but pages, page settings, docs, tests,
`brand/`, Markdown and broker files) starts unchecked, and so does a task stacked on one. The administrator can check it.

## Merging

Each file is merged three ways (`release.merge_lines`, as a release does it), task after task. Edits to different
parts of a file join. When two tasks changed the same lines, the first in line wins and the other's version of that one
file is left out; its other files stay. The tasks that clash form a **conflict group**, and the administrator can pick
another one. A file whose draft no longer fits the release itself is named as a misfit of its task and shows the release.

**Versions.** When someone asks for several versions of something, make one task per version and begin each with the
same `alternative_of` text and its own `version` (`buildctl begin --alternative-of "chat header" --version B`;
`build_work` `begin` takes the same two). They always form one group, also without a clash, and one of them is shown:
the first in line until the administrator picks another. A repeated `begin` can add the label later.

Choices belong to one administrator: tasks left out, back-end tasks checked anyway, and the pick in each group. A pick
lasts until a task of its group is released or abandoned.

## A single task's own view

An agent looks at the release plus its own task, never at an administrator's combination. A pass
(`buildctl preview-pass TASK`) works once, within 2 minutes, and is kept in the broker's memory. The signed-in
browser that uses it sees that task (with the task it is stacked on) for 4 hours or until it closes the view. The broker
knows the browser only by the SHA-256 of its sign-in, so signing out ends the view too.

## The helper process

While an administrator has the preview on, or a task's view is open, the broker runs one helper process at the lowest
processor and disk priority. It uses no job, build slot, compile token or queue place. It rebuilds within seconds
of an edit (several edits in a row are one copy) and looks at the drafts again every 30 seconds. Nobody looking: no
process. Each copy's time is the step `live_preview.build` in the broker timings.

If the helper fails, the last good copy stays, the reason is kept for the Builds page, and it is tried again after 5
seconds, then later each time, at most a minute apart. A restarted broker goes on publishing the last good copy until
its first new one. A sleeping broker changes nothing: any edit wakes it.

## What the app reads

Only `ui-assets/live-preview/` (in the app: `/opt/v3/assets/live-preview/`):

- `state.json`: `admins` (account to view), `sessions` (hash of a browser's sign-in to its
  task view and end), `views` (the current copy's folder and
  its groups), `behind_since` (the copy misses an edit since then) and `checked_at`, at most about 15 seconds old while
  the broker runs.
- `views/<view>/<copy>/web/`: all pages. Cache stamps are set from the content as in a release, so a changed page file has
  another address than the release's cached one. `config/web/` holds only the page settings a task changed.

A new copy is a new folder; the one before stays two minutes for pages still loading.

## Risk accepted

A task's page script runs with the administrator's rights while the preview is on, before any audit. The user accepted
this on 2026-12-31 for development: administrators only, off until switched on, per account.

## Where the code is

- `build-service/live_preview.py`: `combine` (merging and groups), `Helper` (reading drafts, writing copies),
  `LivePreview` (choices, passes, the process, `state.json`), `alternative` (the version label).
- `build-service/host.py`: `_preview_rows` (which tasks, in which order), `live_preview_request` (the operation
  `v3_build_preview` and who may use it).
- `tests/test_live_preview.py`.
