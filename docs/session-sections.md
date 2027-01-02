---
status: current
summary: Session list section mode — six fixed status sections, Settled and Archived marks, the shelf (ticked agents, group reads, instant changes) and Sessions page layout, and the server settled field
covers: web/chat/session/sections.js, web/chat/session/shelf.js, web/chat/session/shelf.css, web/chat/session/shelf-pages.js, web/chat/session/shelf-agents.js, web/chat/session/row-motion.js, web/chat/session/section-changes.js, web/chat/controls/session-title/session-title.js, web/chat/controls/session-title/session-title.css, web/chat/controls/session-dropdown/row.js, web/chat/controls/session-dropdown/session-list.css, web/chat/chat.js, web/components/session-menu/session-menu.js, web/pages/sessions/js/sessions-page.js, web/pages/sessions/js/column-config.js, web/pages/sessions/sessions.css, web/pages/sessions/sessions.html, crates/modules/chat/src/session.rs, crates/store-host/src/session.rs, crates/modules/engine/src/repository.rs, crates/modules/chat/host/api/sessions.rs, src/api/user.rs, src/api/embed.rs, src/api/chat.rs
---

# Session list sections

The session shelf (desktop sidebar, phone sheet, website widget) and the Sessions page
(`#/sessions`) can group sessions into six fixed status sections, or list them. `web/chat/session/sections.js` holds the keys, labels, order and
classification so both lists agree.

## Mode and open sections

- `readMode()` / `writeMode()` use browser `localStorage` key `v3:sessions-mode`, value
  `list` or `section`; the default is `section`. `writeMode()` also dispatches
  `v3:sessions-mode-changed` on `window` so the shelf, header title and Sessions page
  follow a switch made in another place.
- An agent's `views` (`config/web/chat/chat-sessions.json`, component `sessions`, set in the Chat Designer's
  Session list) says what its chat's shelf offers: `first` is the view it opens in until the person picks one,
  and `shown` is `both`, `section` or `list`. With one view the shelf has no toggle and ignores the saved
  mode, which stays for the other places. `viewsOf(views)` and `readMode(views)` read it; the header's
  session bar and the row menu follow. Without the section view the shelf lists no settled or archived
  sessions. The Sessions page always has both.
- `readOpenSections()` / `writeOpenSections()` / `toggleOpenSection()` use
  `v3:sessions-open-sections` (a JSON array of section keys), defaulting to Needs input
  and Open. The state is per browser, shared by every account and both lists.
- Both lists show a toggle button with the current mode's icon (`sections` or `list`):
  `.chat-shelf-mode` in the shelf header and `#sessions-mode-toggle` on the Sessions page. The
  other view is drawn at once from the rows already read, from the top of the list.
- The shelf's list view shows active sessions only, without headings: settled and archived ones are
  in the section view.

## Whose sessions the shelf shows

The shelf lists the sessions of the agents ticked in its heading's list; an unticked agent's are left
out, also when they need input. The heading reads **All Visible**, the agent's name when one agent
shows, **Some Agents**, or **No Agents** (`shownLabel` in `shelf-agents.js`). It opens the list: the agents
starred in the sidebar in its order, the unstarred ones under **Show hidden**, each with a drag handle
and a tick. An agent shows while it is starred until its tick is changed; from then on the tick decides,
whatever happens to the star (`isShown` and `setShown` in `web/shell/agent-sidebar-state.js`). The list changes no
star. A tick moves no agent in the list, and the sessions behind it follow at once: a choice not read before shows
what is known of it from the rows on screen (`narrowGroups` in `shelf-pages.js`), then the server's answer adds the rest.
A section whose rows were not all read shows … instead of its count until then,
and no heading offers its menu.
A name shows that agent alone until the name is pressed again, a tick is changed, or the shelf closes.

An agent made since the page loaded, here or elsewhere, joins the list by itself: the shelf reads the agents when it
opens, every ten seconds while a list is open, and when a session it reads belongs to an agent it does not know,
before it draws that session. It hands them to the sidebar (`meetAgents`). The new agent comes ticked, except while
a starred agent is unticked: then the person chose whose sessions show, and it waits unticked (`admit` in
`agent-sidebar-state.js`). A session shared from an agent outside the account's list shows always.

The ticks are saved per account with the sidebar's order and stars, as `shelf_shown` and `shelf_hidden` of
`/user/agent-sidebar` (`crates/modules/webapp/host/agent_sidebar.rs`); a save without them keeps the stored ones.
A tick made while another tab had saved first is made again on top of that tab's state. Where the sidebar is
not loaded (the browser extension's panel) every agent shows and the list has no ticks. A new
order is the sidebar's own (`agentSidebar`, `changeAgentSidebar` and the `v3:agent-sidebar-changed` event in
`web/shell/agent-sidebar.js`), so it shows in both places. The + button lists the starred agents, the others under
**Show more**, to start a session. With one usable agent there is no list and + starts a session at once.
A website's shelf lists its own agent's sessions and has none of this.

## What the shelf reads

`GET /sessions?groups=main,open&limit=30&offset=0` (`session_groups` in
`crates/modules/chat/host/api/sessions.rs`) answers `groups`: the count of every group (Main Chats,
the six sections, and `list`, every active session that isn't settled) and one page of rows for the
named ones, with `next_offset`. `agent` narrows it to one agent, `without` leaves agents out. The
server's rule for a row's group is `row_group` in `crates/modules/chat/src/session.rs`; it and
`sessionSection` are tested against one list, `session-groups.cases.json`. A session's list row is
kept in memory at its record's revision, so an unchanged record is not decrypted again.

The shelf first reads what it draws, then the other groups' first 30 rows, so a section or the other
view opens without waiting; more rows load as the list is scrolled to them. The last answer per
agent choice is kept for the page load and drawn at once on the next open (`shelf-pages.js`).
While a release replaces the app its address answers 502 for some seconds; the app's own page repeats a
read each second for up to 20 seconds instead of showing that error, and never a write (`web/shell/api.js`).

## Changes show at once

Settle, archive, pin and rename change the shelf before the server answers: the row glides to its
new place, or into the heading of a closed section, and the rows of a section just opened come out
of its heading (`row-motion.js`, at the app's shared [motion](motion.md); nothing moves with reduced
motion). A row on its way passes behind the headings. A refusal takes it back and shows why.

A long press or right-click on a section's heading offers **Settle all** and **Archive all**, on
Settled **Un-settle all** and Archive all, on Archived **Un-archive all**, on Working only Archive
all; each asks for a second press (`section-changes.js`). It covers every session of the section
that the list's agents have, read or not. `POST /sessions/group` takes `action`, `group` and `agent`
or `without`, works for up to 10 seconds per call and answers `changed`, `failed` and `more`; the
page repeats it, naming the failed ones in `skip`, until nothing is left. The app's corner chat has the
menu too, for its own agent's sessions. The Sessions page offers
the same, except while a search or the flag filter hides part of the section. Websites have neither
the menu nor the route. Anywhere else in the shelf a long press or right-click does nothing.

## Swiping a row

A row swiped left shows its buttons, swiped right it hides them: with a finger, or with two fingers
on a touchpad (`wheel` events in `shelf.js`). A finger that pulls 24 px past the buttons in the section view
lights the first one up and presses it on release; let go before that, the row springs back to its buttons. An open row can be pulled on
from anywhere, its buttons included, and the button the finger began on is not pressed. A touchpad never
presses one, because it does not tell when the fingers are lifted. The first 10 px decide: steeper than 45 degrees
scrolls the list, flatter moves the row, and it stays that until the finger lifts or the touchpad rests.

## The six sections

`SECTION_KEYS` fixes the order: `needs_input`, `open`, `working`, `waiting`, `settled`,
`archived`. `sessionSection(row)` classifies an active row:

| Section | Rows |
| --- | --- |
| Needs input | live `waiting_approval` run, or the flag in `needs_input`, `error`, `failed`, `incomplete` |
| Open | everything else not listed below |
| Working | a live run in `running`, `queued`, `waiting_gate`, `recovery`, `ready` or `resuming` |
| Waiting | live `waiting_external`, or the flag `waiting` |
| Settled | `settled === true` and no live section above |
| Archived | `status === 'archived'`, regardless of flag, run or settled |

Section mode ignores `flag_dismissed`: those rows classify normally and keep their flag
chip (`rowFlag(row, true)` / `fillBlock(..., { ignoreDismissed: true })`). An archived row
is always Archived even if it is a Main Chat. Counts are top-level rows shown after the
current search, flag filter and agent filter; nested children never count, and a context
parent counts as one. Empty sections are hidden, and a section never opens by itself.

Main Chats (`isMainChat`) are listed above every section, active ones only, plain rows
ordered by `last_active_at` (most recent first), with no header, no count and no marks.
They are not collapsible or sticky and never appear in a section count.

## Marks: Settled and Archived

`canMark(row)` is false for Main Chats and rows where `shared === true`. Other rows are
markable: the Sessions page always draws both squares (green check `settle` and archive
`archive`), while the shelf's hover squares and section-mode swipe buttons follow the
agent's row controls for this person (`menu`/`swipe` from `row_controls`), leaving out Settle without `flag` and Archive/Un-archive without
`archive`. The active state draws a red diagonal slash over the icon. Settle and un-settle
act on one press. Archive asks twice: the first press arms the button for 3 seconds (title
and label "Archive?", `.is-armed`), the second archives; un-archive acts on one press.
Settling an archived row leaves it in Archived; un-archiving returns it to Settled when it
is still marked.

- **Shelf rows:** `.chat-shelf-marks` overlays the right end of the row, shown on hover
  or focus-within and hidden while a swipe is open, dragging or renaming. Section-mode
  swipe (left) reveals Settle/Un-settle, Archive/Un-archive and, on active rows, Rename
  (settle nearest the row); archived rows never show Rename. Dragging past the open width
  by 24 px arms the first button (it grows while the others fade) and releasing acts. Main
  Chat rows swipe to Rename only. Swiped rows
  stay open with their buttons so several rows can be swiped and acted on in turn; open
  rows stay open across a redraw (for example after archiving a neighbour) until tapped
  closed, and a tap on a closed row while any row is open puts them all away. List-mode
  swipe keeps Pin, Rename and Archive. The session menu has Settle/Un-settle for markable rows
  in both views; section mode hides its Dismiss flag row. Its **Session id** button copies
  `agent id, session: session id` without showing either. Section-mode
  buttons, hover squares and the Settle menu item follow the agent's row controls for the
  person (`menu`/`swipe` from `row_controls`): Archive, Rename and Settle are left out
  when the matching control is absent. Archived shelf rows do not open until un-archived;
  tapping one shows the note "Un-archive this session to open it".
- **Header title:** the chat header's session bar carries no squares; a press anywhere on it
  opens the shelf. Its session menu (right-click, or a long press on touch) has the open
  session's actions: Settle/Un-settle, Archive and, once archived, Unarchive,
  as far as the session menu order allows (`chat.js`). They go through the chat's request
  helper, so a widget visitor's use the bearer transport, and a failure shows as the chat's
  note. The bar's button is itself the header control: the header paints it and places the
  touch target on it (`control-box.css`), so a wrapper around it would take its taps.
- **Sessions page:** a narrow leftmost `marks` column (`column-config.js`, 34 px, before
  the selection checkbox) holds the two buttons for every session row; Main Chat rows
  stay blank. Both modes show the column. The Active/Archived/All selector and the
  view options in the overflow menu are hidden in section mode, which always loads active
  and archived rows (`status=active` and `status=archived`).

## Server field: `settled`

`SessionMetadata.settled` (`crates/modules/chat/src/session.rs`) is a per-session boolean,
default `false`, copied into the public session projection as `settled` and into the chat
SSE digest. `SessionPatch.settled` is patched like `pinned` through the session PATCH with
the expected revision (`crates/store-host/src/session.rs` `patch_session`). Main Chat
refuses settling with Conflict "Main Chat cannot be settled"; archiving already refuses
Main Chat. `SessionPatch::settled_only()` names the one patch an archived session accepts:
a settled-only change is saved while the session stays archived, while title, pinned and
flag changes still return Conflict "Session is archived". The session PATCH route
(`src/api/user.rs`) and the widget's `scope_request` resolve an owned archived chat for
that settled-only change. The embed PATCH action map (`src/api/embed.rs`) gates `settled`
behind the existing `Action::Dismiss` permission. The widget allowlist admits
`POST /sessions/{id}/unarchive` gated by `Action::Archive`, like archive, so a widget
visitor can un-archive its own chat.

The internal session-document field `settled_run_id` records the newest unfinished run at
the moment of settling (null when un-settled). `sync_session_flag`
(`crates/modules/engine/src/repository.rs`) clears `settled` and `settled_run_id` when a
new run starts (the live run id differs from `settled_run_id`), and when a run that was
live when the person settled writes its closing flag, so a settled session that runs
again lands by its new result. A late closing write for a run that had already finished
when the person settled (`closing_late`, `settled_run_id` null) updates the flag and note
without clearing the settled mark.

## Layout and sorting

- **Both lists:** every section header stays on screen (`layoutStickySections`,
  `--sec-top`/`--sec-bottom`): once scrolled past it rests at the top under the ones before
  it, and until its place is reached it rests at the bottom above the ones after it. A press
  on a closed header opens it and brings it to the top stack with its rows right below
  (`keepHeaderInView`). A press on an open header resting at the bottom goes to its rows
  (`goToSection`); any other press on an open header closes it. The shared edge fade
  (`scrollbars.js`) leaves the whole stack solid.
- **Shelf** (`shelf.js`): one scroll flow inside `.chat-shelf-sections`. When content fits,
  the sections from Working on sit at the bottom with the empty space above them.
- **Sessions page** (`sessions-page.js`): section mode renders `tr.sess-section-row`
  header rows (`th.sess-section-cell` with `colspan` equal to every column and a
  `button[aria-expanded]`) among the virtual rows; `_drawWindow` always draws all visible
  section headers with spacers, measuring header height separately from the 40 px row
  height. Column sorting still works but only inside each section; the section order
  stays fixed, Main Chats stay most recent, and Archived ignores pinned priority. Search
  and flag filters narrow before grouping and temporarily show every non-empty section
  open so matches and context parents appear (a header click while filtering only
  collapses that section for the current query); the saved open state returns when the
  filter clears. A child matched without its parent brings the parent in as a dimmed
  context row (`_context`) with the child expanded under it, without changing the
  remembered expand state. If the parent is outside the agent-scoped rows, the child is
  dropped. The page keeps its sort state across mode switches.
