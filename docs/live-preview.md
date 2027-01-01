---
status: current
summary: Live preview - an administrator sees the unreleased page edits of every open task combined in the real app; how the copy is merged, conflicts and versions, a task's own view, and the panel on the Builds page
covers: build-service/live_preview.py, crates/modules/webapp/src/live_preview.rs, crates/modules/administration/host/api/live_preview.rs, crates/modules/browser/src/pages.rs, web/live-preview/*, crates/modules/webapp/src/web_stamps.rs, web/admin/pages/builds/live-preview.js
---

# Live preview

Live preview shows an administrator the page edits (`web/` and `config/web/`) of every open task, merged onto the
served release, in the app itself. It is a view: it never moves the queue, takes a claim, starts an audit or releases
anything. Everybody else always gets the release.

The switch is on the Builds page; a new account starts with it off.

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
The bar below says so, and an agent's `preview_task` results list those files in `preview_left_out`.

**Versions.** When someone asks for several versions of something, make one task per version and begin each with the
same `alternative_of` text and its own `version` (`buildctl begin --alternative-of "chat header" --version B`;
`build_work` `begin` takes the same two). They always form one group, also without a clash, and one of them is shown:
the first in line until the administrator picks another. A repeated `begin` can add the label later.

Choices belong to one administrator: tasks left out, back-end tasks checked anyway, and the pick in each group. A pick
lasts until a task of its group is released or abandoned.

## A single task's own view

An agent looks at the release plus its own task, never at an administrator's combination. A pass
(`buildctl preview-pass TASK`) works once, within 2 minutes, and is kept in the broker's memory; it is for a local
operator's own browser, which redeems it signed in: `POST /api/v3/admin/live-preview` with
`{"action":"redeem","pass":"…"}`. An in-app agent gets no pass: `browser_read` `navigate` with `preview_task` (the Broker ID of an
open task of its own chat) opens the view for the test browser, for the rest of that run or until a `navigate` with an
empty `preview_task`. It needs an administrator's chat and the page opened signed in, not as a test account. The signed-in
browser that uses it sees that task (with the task it is stacked on) for 4 hours or until it closes the view. The broker
knows the browser only by the SHA-256 of its sign-in, so signing out ends the view too.

### What the agent can open while it checks its draft

Opening a task's view gives the server browser a **draft sign-in** in place of its ordinary one: the same administrator,
but view-only. It opens the app at its own address, with its real data.

- **Open**: every page an administrator sees, such as Builds, All Settings, Users and any agent's pages. The agent may
  press and type; the server refuses every request that would save, send or start something.
- **Closed**: Manage account, the File Manager, an agent's "Connections & Sharing" and "Permissions & Actions" pages. On other pages the parts
  that hold keys, sign-ins, tokens, approvals, connections to other services, other people's messages to a team or the guest archive
  stay empty or show an error.
- **Conversations**: the list shows, but only the agent's own conversation opens, and it cannot search the others.
- **The chat beside the page** is the one the agent works in, never the person's latest one.
- **End**: the sign-in works only while the run that opened it goes on, at most 30 minutes; then the agent opens the
  draft again. If the view cannot open, or the agent goes back to the release
  (a navigate with an empty `preview_task`), it ends at once. Going to another website ends it in the server browser only; in the other two it
  goes on, and another website's page never gets it.

The server browser needs the app's address on the agent's allowed sites and sign-in turned on, as for every signed-in page.

**In the browser inside the app** ([browser-page.md](browser-page.md)) the same `preview_task` works, for an agent of the
administrator's own or the app's; only the sign-in switch must be on. The app's address opens there for the draft check alone. The server holds the sign-in and
adds it to each request, so neither the page nor the device gets it; requests that are not for reading are refused before
they reach the app, and live connections do not open. Only requests of the app's own pages get it
(`from_app` in `crates/modules/browser/relay/src/draft.rs`), and they do not count against the pace for websites. One draft at a time for a person and agent: the newest counts. Some
icons and columns can be missing there, since its engine is no full web browser. The closed pages can show their frame there, but not what they hold.

**In the person's own browser**, through the extension (0.19.0 or newer), the agent only looks: it reads, scrolls and takes pictures in a tab
opened for the check. That tab uses the draft sign-in, never the person's. See [browser-extension-draft.md](browser-extension-draft.md).

`CredentialKind::DraftBrowser` is the sign-in, `draft()` in `src/api/credential_routes.rs` marks the addresses it reads besides an
agent browser's, and `CLOSED_IN_DRAFTS` in `crates/modules/browser/src/pages.rs` lists the closed pages.

## On the Builds page

The **Live preview** lane has a chip for the state ("On · 4 tasks" or "Off"), one for each clash and one for each task
shown. Its name or a chip opens the panel, which is hidden otherwise; a task's chip opens it at that task. The panel has
the switch, a plain **Turn preview off**, when the copy was made and why it is behind or could not be made, a choice for
each clash and each group of versions, and every open task with a check mark. A task that needs back-end work that is not
live starts unchecked and says so. Switching on or off loads the page again; another choice is in the copy within
seconds, and the panel follows it.

## The helper process

While an administrator has the preview on, or a task's view is open, the broker runs one helper process at the lowest
processor and disk priority. It uses no job, build slot, compile token or queue place. It rebuilds within seconds
of an edit (several edits in a row are one copy) and looks at the drafts again every 30 seconds. Nobody looking: no
process. Each copy's time is the step `live_preview.build` in the broker timings.

If the helper fails, the last good copy stays, the reason is kept for the Builds page, and it is tried again after 5
seconds, then later each time, at most a minute apart. A restarted broker goes on publishing the last good copy until
its first new one. A sleeping broker changes nothing: any edit wakes it.

## What the app shows

The addresses stay the same. For a signed-in administrator with the preview on, `/app`, an agent's pages (`/agent/<name>…`), `/web/`, the page catalog and the
page settings of `config/web/` come from the copy, and the browser is told to keep none of it (`no-store`). A tab left
open when a preview ends still asks for files under the copy's `?v=` stamps; the release answers, and only a stamp the
release gave itself is kept for long (`crates/modules/webapp/src/web_stamps.rs`). Everybody else, any request with a bearer
token (widgets) and the agents' test browser without a task view get the release. Without a finished copy an administrator
gets the release; a task's own view then answers 503 until there is one, so nobody takes the release for the draft.

`/app` and an agent's pages then also load `web/live-preview/bar.js` and `bar.css`, always from the release, so a broken edit cannot remove
the way out. The bar at the bottom of the page shows only when there is something to say, in this order:

1. The page has not started after 20 seconds: "This page did not start with the preview on", with **Turn preview off**
   (in a task's own view it closes that view).
2. An edit broke Builds: it shows no Live preview lane for 20 seconds, no panel 2 seconds after a press in the lane, or
   the preview is still on 8 seconds after its own switch was pressed. "Builds did not load fully with the preview on",
   with the same button.
3. The copy misses an edit for over a minute: "Preview out of date (N min)", with a link to Builds.
4. A task is left out of a clash: "Conflict with <task>" and how many more, with a link to Builds.
5. Versions: "Showing version A of <name>"; picking another waits for its copy and loads the page again.
6. A later release changed the same lines as a draft: "Shows the release, not the draft of <task>", with the first file and
   how many more.

It asks every 15 seconds while the page is in view, and is answered from `state.json` without asking the broker.

Routes, administrators only: `GET /api/v3/admin/live-preview` (switch, tasks, groups, copy), `POST` to the same address
(`switch`, `leave_out`, `pick`, `redeem`, `close`) and `GET /api/v3/admin/live-preview/bar`.

## What the app reads

Only `ui-assets/live-preview/` (in the app: `/opt/v3/assets/live-preview/`):

- `state.json`: `admins` (account to view), `sessions` (hash of a browser's sign-in to its
  task view and end), `views` (the current copy's folder,
  its groups and, as `misfits`, the files per task that show the release because the draft no longer fits it), `behind_since` (the copy misses an edit since then) and `checked_at`, at most about 15 seconds old while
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
- `crates/modules/webapp/src/live_preview.rs` (reading `state.json`, what the bar needs) and `live_preview_layer` in
  `crates/modules/webapp/host/ui_pages.rs` (who gets which files).
- `crates/modules/administration/host/api/live_preview.rs` (the routes, an agent's task view).
- `web/live-preview/bar.js` and `bar.css`.
