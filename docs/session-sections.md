---
status: current
summary: Session list section mode — six fixed status sections, Settled and Archived marks, the shelf and Sessions page layout, and the server settled field
covers: web/chat/session/sections.js, web/chat/session/shelf.js, web/chat/session/shelf.css, web/chat/session/shelf-pages.js, web/chat/controls/session-title/session-title.js, web/chat/controls/session-title/session-title.css, web/chat/controls/session-dropdown/row.js, web/chat/controls/session-dropdown/session-list.css, web/chat/chat.js, web/components/session-menu/session-menu.js, web/pages/sessions/js/sessions-page.js, web/pages/sessions/js/column-config.js, web/pages/sessions/sessions.css, web/pages/sessions/sessions.html, crates/modules/chat/src/session.rs, crates/store-host/src/session.rs, crates/modules/engine/src/repository.rs, src/api/user.rs, src/api/embed.rs, src/api/chat.rs
---

# Session list sections

The session shelf (desktop sidebar, phone sheet, website widget) and the Sessions page
(`#/sessions`) can group sessions into six fixed status sections. List mode keeps its
previous behavior. `web/chat/session/sections.js` holds the keys, labels, order and
classification so both lists agree.

## Mode and open sections

- `readMode()` / `writeMode()` use browser `localStorage` key `v3:sessions-mode`, value
  `list` or `section`; the default is `section`. `writeMode()` also dispatches
  `v3:sessions-mode-changed` on `window` so the shelf, header title and Sessions page
  follow a switch made in another place.
- `readOpenSections()` / `writeOpenSections()` / `toggleOpenSection()` use
  `v3:sessions-open-sections` (a JSON array of section keys), defaulting to Needs input
  and Open. The state is per browser, shared by every account and both lists.
- Both lists show a toggle button with the current mode's icon (`sections` or `list`):
  `.chat-shelf-mode` in the shelf header and `#sessions-mode-toggle` on the Sessions page.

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
`archive`), while the shelf's hover squares, section-mode swipe buttons and the header
squares follow the agent's row controls for this person (`menu`/`swipe` from
`row_controls`), leaving out Settle without `flag` and Archive/Un-archive without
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
  swipe and the session menu keep their existing entries; section mode hides the
  Dismiss flag row in the menu and adds Settle/Un-settle for markable rows. Section-mode
  buttons, hover squares and the Settle menu item follow the agent's row controls for the
  person (`menu`/`swipe` from `row_controls`): Archive, Rename and Settle are left out
  when the matching control is absent. Archived shelf rows do not open until un-archived;
  tapping one shows the note "Un-archive this session to open it".
- **Header title:** in section mode the chat header shows the marks the session menu
  order allows beside the session title when the open session can be marked
  (`session-title.js`): settle without `flag` and archive without `archive` are left out.
  The chat passes its request helper and menu order, so a widget visitor's marks use the
  bearer transport, and a failed press shows as the chat's note. Hidden marks clear their
  remembered state so they return when a markable session opens again.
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

- **Shelf** (`shelf.js`): one scroll flow inside `.chat-shelf-sections`. Expanded Needs
  input and Open headers stick to the top; collapsed section headers stack at the bottom
  (`layoutStickySections`, `--sec-top`/`--sec-bottom`). When content fits, the bottom
  group sits at the bottom with the empty space above it; opening a lower section adds its
  rows to the flow and pins its header under the one above. Section mode loads every
  active and archived row for the agent (`sectionPages` in `shelf-pages.js`) instead of
  list mode's 40-row pages.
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
