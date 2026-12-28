---
id: ui_live_updates
title: UI live updates
when_to_use: Use before changing any live-updating UI element of this app (session lists, run progress, chips, counters, badges, panels) or when a list loses focus, scroll or an open editor on update.
default_mode: on_request
examples: keep the session list updated; the dropdown loses focus when it refreshes; stop polling for run progress
keywords: live updates, push, polling, patch, reconcile, focus, scroll
minimum_access: registered
---

# Live updates: push, then patch only what changed

Every live element (session lists and dropdowns, run progress, chips, counters,
notification badges, panels) follows one strategy:
- **Push over polling.** Get changes from a stream the app already has (the open
  session's event stream, its `session_updated` event, server-sent run updates) or
  add the field to that stream's change digest. Poll only when no push source can
  carry the change, and then bound it: one request on a clear trigger (opening a
  menu, the page or the browser tab becoming visible), never a timer that reloads
  whole lists. Reuse data another part of the page already fetched (for example
  the transcript's activity counts) instead of requesting it again.
- **Draw from memory first.** Show the data already held in the page at once,
  then refresh in the background; never block opening a menu or page on a fetch
  when cached rows exist.
- **Patch, never rebuild.** Apply an update to the elements it changes, keyed by
  ID: keep unchanged nodes, replace only changed ones, add new and remove deleted
  ones. Never re-render a container that holds user state (scroll position, focus,
  an open rename or editor, an open menu or panel, search text) to apply data.
  Reference: `reconcile()` in `web/chat/controls/session-dropdown/row.js` and
  `_patchRows()` in the Agents → Sessions page.
- A write that returns the updated record (rename, pin, dismiss) patches that
  record in place; it does not trigger a list reload.
- Never move or re-insert a node that is already in place: `after()`,
  `insertBefore()` or `replaceWith()` on a node holding focus drops that focus
  and shifts the scroll. Placement code must be a no-op when nothing changed and
  must skip any node containing `document.activeElement` (reference:
  `placedAfter()` and `holdsFocus()` in `web/chat/transcript/placement.js`).
  Text written into a label (`textContent =`) likewise deletes an inline editor
  inside it; skip the write while one is open (`fillBlock()` in
  `web/chat/controls/session-dropdown/row.js`).
