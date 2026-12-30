---
title: "Session dropdown batch archive — 2026-10-03"
status: living (route registry)
summary: "Session dropdown batch archive — 2026-10-03, a part of UI journeys"
index: false
---

# Session dropdown batch archive — 2026-10-03

Part of [UI journeys](../ui-journeys.md).

Route: `/app?session_id=<disposable-v3-session-id>` on the independent development
origin. Open the conversation selector, enable checkbox mode, and select empty
fixtures using a row click, row Enter/Space, or the checkbox button. Selection
must leave the active conversation and read cursors unchanged. The first
Archive selected click arms confirmation for three seconds; the second starts
the batch. Busy controls prevent duplicate submission. Each selected conversation
uses the existing cookie/CSRF, ownership and revision-fenced Rust
`POST /sessions/{id}/archive` contract (`DELETE /sessions/{id}` is now permanent
deletion of an archived session).
A batch is not atomic: successful rows leave the selection; failed rows stay
selected with explicit feedback and their unchanged request receipts for retry.
Closing the dropdown clears checkbox mode when no batch is running. Teardown
must stop starting further writes and suppress late panel callbacks; it cannot
undo a write already accepted by Rust.

Live server-browser acceptance selected two newly created empty fixtures with
row click and Enter, preserved the active conversation, verified the first
confirmation click made no lifecycle change, and then observed both fixtures
archived (then called recycled) with read cursors zero and the notice, now
“Archived 2 of 2 selected sessions.” Isolated real-adapter/mock-client checks verified partial-failure
selection retention, no duplicate retry of successful rows, and reuse of the
failed request receipt. These isolated checks are not live authorization tests.
Full dropdown port acceptance remains open for hidden-session and custom-order
contracts, family grouping, both-theme/narrow-layout regression, and active
container configuration provenance. Reference functions remain pending in
`v3/v2_ref` because their containing UI port is incomplete.

- Chat configurator: /app?identitySection=chat-configurator#/agents/<agent>/identity (Agents → agent → Identity → Chat configurator). Verify Open chat shows the sample with the Preview label (phone: the chat page with the swipe slide), that a row edit repaints the sample and adds to the save pill without saving, that Chat options in the sample offers Back to settings and Show a panel (each panel appears with its message), that Open widget shows the launcher and window, and that Reset brings back the saved look. Check at phone and desktop width.
- App All Settings: /app?tab=app&appView=all-settings (Config directory → All Settings), and an agent's Identity → Chat configurator (its rows edit a draft saved by the save pill). Verify the category list (one per settings file, chat split by surface), that Advanced lists every editable config file, that each row's control fits its type (switch, dropdown, stepper with unit, px/% width, text), that a change saves with the spinner and check and survives a reload, and that "bigger chat text" in the search box opens the Chat category with the font size row highlighted. Check at phone and desktop width.
- App Functions: /app?tab=app&appView=functions. Verify saved concurrency in
  the clickable summary, expanded settings, save/reload persistence and restart
  notice. Blank or zero means unlimited concurrency. Nonadmins cannot access it.

- Chat widget: `/app?session_id=<disposable-v3-session-id>`. Float the active panel, retain its draft and attachments, move/resize with grip keys or pointer, Minimize/Restore, Close/reopen and Dock. Verify the same conversation and exactly one stream/reply. Check light/dark and narrow viewport. On `/app?tab=agents&agent=<authorized-fixture-agent>&agentView=identity`, expand Website chat widget and save an exact disposable host origin; verify settings reload and revision conflict. Load the fixture website with the documented loader and verify scoped guest/sign-in and host-command chat. Direct iframe route: `/embed/<authorized-fixture-agent>?origin=<encoded-configured-origin>`. Check popup Connect review (opened from the widget; `/app?embed_auth=connect` opened directly shows only the hint to start from the website's chat), blocked third-party cookies, disallowed origin/CSP, hidden read cursor, approval/recovery and close during a running turn. Restore fixture embed configuration afterward.

- Sessions: `/app?tab=agents&agentScope=sessions&agentView=sessions`. Verify the Sessions entry, common-only Sessions navigation, bounded vertical wheel/touch scrolling and the page-docked V2 footer (visible before and after scrolling to the last row), across-agent caller-owned rows, active/archived/all views, title/content search with continuation, sortable/resizable reference columns, selection and movable action panel, rename/pin, mark read, confirmed archive, unarchive, two-click permanent delete of archived sessions (disposable fixtures only; irreversible), partial-batch failure feedback and reload persistence. Selection/listing must not acknowledge messages. Opening a row preserves its bound agent; configuring an individual agent has no Sessions tab. Pending controls identify absent V3 contracts. Check both themes and narrow viewport; no V2 API calls.
- Agent remove and archive: `/app?tab=agents`. As the owner, tick a disposable fixture agent, Remove it with the two-click confirm (it is archived), open Archived (only the owner sees it), Unarchive it, then remove it again and Delete it permanently (owner only; erases the agent, its sessions and data). As a non-owner member, Remove an agent and verify it leaves your list and the agent's member list while the owner keeps it. Verify failures stay selected with their reason and the default agent has no checkbox.

- Follow-up delivery: `/app?session_id=<disposable-v3-session-id>`. While a run is active, Send two messages and verify the composer stays available and each original user bubble shows Sending — next step with Cancel. Both join the run at its next model step: calls not yet started get a not-run result, and a running call is moved to a background task whose result arrives later; verify no duplicate bubbles. Reload the exact route and restart a fixture while delivery is pending: choices and delivery receipts must persist. Leave two messages queued and verify one combined subsequent run. Stop or fail a fixture and verify Queue held and Resume queue; unresolved effects must block unsafe resumption. Check cancellation, stale revisions in two tabs, reconnect snapshot recovery, attachments, both themes, narrow viewport and the embedded panel. Queue status updates must not advance public message read cursors.

- Modules: /app?tab=app&appView=modules. Installation administrator only. Verify
  explicit install, healthy status, disable, retained-data uninstall and reinstall.
  Ordinary chat remains ready with neither, either or both optional packages.
- Automations: /app?tab=automation, only with an available package. Verify explicit
  destination, one-shot/cron creation, revisioned editing, pause/resume, run now,
  history, recycle/restore, partial-batch feedback, both themes and narrow screens.
  Reload exact approval-waiting conversation after a deliberate restart.
  With an automation that has approved tools, its row offers "Remove tool approvals". In a chat,
  ask for an automation that needs a critical tool: the card "Approve this automation" lists each
  tool, its purpose and its fixed values, and, when the guard judged the call, "Save this check for
  training", ticked. Approve it: the automation's runs use that tool without a card.
- Outbound notifications: /app?tab=outbound_notifications, administrator only with
  the package available. Verify paused creation, explicit receiver signing-key
  provisioning, enable/pause, rotation and bounded receipt history. Keep test
  receivers disposable; never deliver live conversation content.

- MCP: `/app?tab=agents&agent=<authorized-fixture-agent>&agentView=abilities`. Expand MCP and verify live plugin availability, search/manual HTTPS connection creation, explicit tool selection, private bearer input, revisioned enable/disable/remove and reload persistence. Disable mcp_add_connection independently and confirm permitted existing calls remain usable. Read-only capability previews must not mutate connections. Remove or atomically replace the administrator-installed abilities/Core/mcp/package directory and verify immediate tool withdrawal and supervisor lifecycle without restarting the app. Interrupted external calls require reconciliation; no automatic write replay. Test only disposable development connections and restore fixture grants.

- Controlled Builds: /app?tab=builds. Verify unfinished ownership remains visible after receipt filtering/dismissal; resource cards show measured RAM/swap/CPU and eligible compiler controls. Check stale revision feedback, explicit intervention, reload persistence, administrator/CSRF restrictions and takeover preview/reason. An owner must record acceptance and explicitly complete before a waiter acquires fresh published source.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
