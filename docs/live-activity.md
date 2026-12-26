---
status: living
summary: Live session signal (`isLive`, `.session-live`), shared status words and every chat indicator that shows activity, including the composer's progress control
covers: web/chat/core/run-status.js, web/chat/core/composer-progress.js, web/chat/session/progress.js, web/chat/session/session.js, web/chat/controls/session-dropdown/row.js, web/chat/controls/stop/stop.js, web/chat/controls/context-summary/context-summary.js, web/chat/elements/index.js, web/chat/elements/activity-group/index.js, web/chat/screen-awake/screen-awake.js, config/web/chat/chat-footer.json, config/web/chat/screen-wake.json
---

# Live session activity

How the chat UI decides that a session is working, and which elements show it. Every
indicator reads one signal and one set of status words, so they start, stop and name the
run's phase together.

## The signal: `isLive`

`LIVE_RUN_STATUSES` in `web/chat/core/run-status.js` is the single list of live run states;
`isLiveRunStatus(status)` there tests one. The chat row's `isLive(item)` in
`web/chat/controls/session-dropdown/row.js`, the website widget (`web/embed/embed-app.js`) and
the app's site chat (`web/shell/site-chat.js`) all use it. `isLive` is true when
`item.run_status` is one of:

`running`, `queued`, `waiting_approval`, `waiting_gate`, `waiting_external`, `recovery`,
`ready`, `resuming`.

Any other status (`completed`, `failed`, `stopped`, none) is idle. Change `LIVE_RUN_STATUSES`
and every indicator below, the widget and the site chat follow.

## How the open chat learns it

1. `web/chat/session/session.js` (`connectSession`, near line 172) polls and streams the
   session's runs and dispatches `chat:runs` with `{ runs }`. `controls/context-summary/
   context-summary.js` also listens to `chat:runs` to fill the context ring around the Chat
   options avatar and its context row; it is not part of the live signal.
2. `web/chat/chat.js` (`mountChat`, the `chat:runs` listener near line 363) finds the first run
   for which `isLive` holds. On every update it sets the header row's `run_status` and
   `run_started_at` (drawn by `showRow()` into the header title). When live changes it:
   - toggles the class **`session-live`** on the chat host element, and
   - dispatches **`chat:session-live`** on `document` with `{ live }`.
   The `chat:session` listener (near line 335) clears `session-live` when another session
   opens, until its runs arrive.
3. Elements read `.session-live` for their state and listen to `chat:session-live` to redraw
   at once (no polling). Readers match the class on any ancestor (`.session-live *` in CSS,
   `document.querySelector('.session-live')` in `paint()`), so tests may set it on `body`.

## Status words: `PHASE`

`PHASE` in the same `row.js` maps each live status to the words shown after it:

| Status | Words |
| --- | --- |
| running | Working… |
| queued | Queued… |
| waiting_approval | Waiting for approval… |
| waiting_gate | Checking response… |
| waiting_external | Waiting for build… |
| recovery | Recovering… |
| ready | Starting… |
| resuming | Resuming… |

Both the progress bar and the activity group read `PHASE`; add or reword a status only there.

## Affected elements

| Element | Code | Live state from | Words |
| --- | --- | --- | --- |
| Composer stop button | `web/chat/controls/stop/stop.js`; hide rule `.composer-btn-stop:not(.session-live *)` in `web/chat/composer-above.css` | hidden unless inside `.session-live` | — |
| Context ring on the Chat options avatar | `web/chat/controls/context-summary/context-summary.js`; `.session-live .composer-btn-chat-options .context-ring-rotate` in `controls/context-summary/context-summary.css` | `.session-live` | — |
| Activity group glimmer (newest group) and its cluster | `web/chat/elements/index.js` `paint()` and `cluster()`; `update()` in `elements/activity-group/index.js`; `.v2-activity-group-glimmer` in `elements/activity-group/style.css` | `.session-live`, redrawn on `chat:session-live` | `activityLabel()`: counts, then `PHASE` |
| Session dropdown icon (`#session-dropdown-icon.activity-running`) | set in `web/chat/elements/index.js` `paint()`, cleared in `stopActivity()`; `.session-row-agent-icon.activity-running` in `elements/activity-group/style.css` | `.session-live` | — |
| Header title, session shelf, Sessions page avatars (`.session-live-ring`) | `controls/session-title/session-title.js` `showSession()`, `session/shelf.js` `rowFor()`, `web/pages/sessions/js/sessions-page.js` `_renderTitleCell()`; ring markup from `controls/session-dropdown/row.js` `liveRingHTML()`/`setLiveRing()`; `.session-live-ring*` in `controls/session-dropdown/row.css` (reuses `context-ring-spin`) | `isLive(row)` on each row | — |
| Session row block and flag chip | `controls/session-dropdown/row.js`: `fillBlock()` draws the live row, `rowFlag()` hides the settled flag while live, `flagToggle()` refuses to dismiss a live row's flag | `isLive(row)` | — |
| Progress bar above the composer | `web/chat/core/composer-progress.js` | follows the first `isLive` run | `PHASE`, plus its own detail |
| Run poll rate | `web/chat/session/progress.js` | 3 s while any run `isLive`, else 15 s | — |
| Typing ellipsis in the transcript | `web/chat/elements/typing-ellipsis/index.js` `update()`, called from `renderActivity()` in `elements/index.js` | any run `isLive` (raw `status`, else `state`) | — |
| Busy check and Stop's cancel set | `web/chat/session/session.js`: `isBusy` (undo and fork wait) and `stop()` cancel every `isLive` run | `isLive(status)` | — |

### Stop button wiring

The button is built by `controls/stop/stop.js`, placed in the composer's right zone by
`web/chat/composer/composer.js` (stages `idle`, `compact` and `primary`, from
`config/web/chat/chat-footer.json`), disabled without `can_control` by
`web/chat/session/access.js` `apply()`, and handled by the `.composer-btn-stop` click in
`web/chat/session/session.js` (`onClick`, near line 322), which calls `stop()`. Its
visibility comes only from `.session-live`.

### What the progress bar adds

The bar is the one indicator that also shows text when no run is live, and finer detail
while one is:

- **Assessing…** right after a message is sent, until the first run update.
- The **stopped notice** after Stop, held until a different run starts.
- While running: **Calling *tool*…**, **Compacting…**, and **Recovering… / Retrying
  connection…** for a queued run that is retrying.

Its visibility therefore follows its label (`.chat-progress.visible`), not `.session-live`.
No other element reads `.chat-progress.visible` for activity.

The bar is the `progress` control (`web/chat/controls/progress/`), and `web/chat/session/progress.js`
moves the note into its slot after each composer rebuild. `chat-footer.json` can place it like any
composer control; by default it sits inside the **`run-activity`** control
(`web/chat/controls/run-activity/`), centred in the above band of every stage. That control follows
the session's last started run: its `states` setting maps `running`, `completed` and `failed`
(which covers stopped runs) to the children shown then, `progress` and `suggestions`. Suggestions
are up to three next prompts as chips: the ones the Run status model wrote after a completed run
(`docs/context-assembly.md`), read as soon as the run's status is saved, or the fixed
`failed_prompts` after a failed or stopped one. A click sends the chip's text at once and leaves
the composer's own text and files alone; a reader who cannot send, or a joined
staff member (whose reply starts no run), sees none. A stage that places
neither control shows no progress. While an approval card or server notice shows in
the composer's notices strip (`.chat-footer-notices`), the above band is hidden and the card takes
its place; staged files sit inside the composer bar and leave the band shown.

### What the activity group adds

Its words come after the group's counts (for example `18 tool calls · Working…`). Settled
groups show their outcome instead: nothing for completed or finished, otherwise `Failed`,
`Stopped` or `Stopping…`. `session/progress.js` maps only `stopped → cancelled` and
`waiting_gate → finalizing` before handing runs to the group; `finalizing` shows
`PHASE.waiting_gate`.

### Not on the shared signal

`web/chat/screen-awake/screen-awake.js` keeps its own `ACTIVE` and `WAITING` sets on purpose:
it holds the screen on for working runs but treats `waiting_approval` and `recovery` as
waiting, governed by `config/web/chat/screen-wake.json`. `controls/broker-chip.js` has an
`ACTIVE` list for broker tasks and jobs, which are not session runs.

## Tests

- `web/shell/shell.browser.test.mjs`: stop is hidden while idle; layout is measured with
  `.session-live` set.
- `web/chat/elements/elements.browser.test.cjs`: the newest group glimmers exactly while
  `.session-live` is set, switching on `chat:session-live`.
- `web/chat/core/run-status.test.mjs`: the live state list and `isLiveRunStatus`.
- `web/chat/controls/session-dropdown/session-dropdown.test.mjs`: `isLive` cases.

Back to the [documentation index](index.md).
