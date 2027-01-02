---
title: "The control popover panel and the Chat designer"
status: living (surface layer released)
summary: "The control popover panel, the Chat designer page and the Chat designer row in Chat options, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, config/web/looks.json, config/web/styles.json, config/web/chat-ui.settings.json, web/components/appearance/appearance.js, web/chat/elements/index.js, web/pages/agent/chat-designer/designer-model.js, web/pages/agent/chat-designer/setting-input.js, web/pages/agent/chat-designer/page.js, web/chat/preview/preview.js, web/chat/controls/chat-configurator/chat-configurator.js, web/components/save-pill/save-pill.js
---

# The control popover panel and the Chat designer

Part of [Web chat appearance and configuration](../web-chat-config.md).

`web/components/control-popover-panel/` is the shell a control's popover view is built in: a
pinned head, a scrolling body and a pinned footer inside the popover's height cap, plus the
surface levers (recipe, fill, fill alpha, blur, saturate, border, elevation, highlight) and a
footer action row (an optional checkbox line above Reset and Save). Choice levers (recipe, fill, border,
elevation, highlight) are the app's own dropdown (`config-controls` `createSelect`, the one
setting rows use): its list floats on the page, so a popover's scroll never clips it, and the
popover treats a press in that list as inside (it stays open; Escape closes only the list). The Context view of Chat
options and the Components page's surface playground use it; other control panels may move
onto it as they are touched.

## Session sections and the Sessions switcher

Chat options also lists what the open session has beyond its messages, one row per section
that has items: **Sessions**, **Tasks**, **Issues tracker**, **Builds**, **Artifacts**,
**Actions** and **Main Notes** (`mountDetails` in `web/chat/session/details.js`; each row opens
its section in its own popover). **Main Notes** also needs the agent's Main Notes ability on:
its element hides itself with `shown()` false when GET `/models/agents/{id}/main-notes` answers
`ability_enabled: false`, so the row and standalone button are absent.

**Sessions** is a switcher for the chat's family. It reads the open session's tree
(`GET /api/v3/sessions/{id}/tree`), walks up to the root and lists **Main session** (the root),
each sub-agent below it (**Sub-agent 1**, 2, ...) and the root's build audit chats
(`GET /api/v3/sessions/{id}/audit-launches`, labelled Pre-build audit, Dispute check, Late audit (role `postbuild`) or Second audit (old chats only) with
their launch state). One tap opens that session; the open one is marked current. The row's
count is the sub-agents plus audit chats, and it shows "No other sessions." when there are
none. This is the way to open a sub-agent session: the session list (`GET /api/v3/sessions`)
leaves sub-agent sessions out.

## The former Chat configurator page

The Chat configurator page (Identity → Chat configurator: the plain-words box, look and behaviour
rows, the mock chat opened in the chat panel, Open widget and Save to JSON) is gone. An agent's
chat look is edited on its **Chat designer** page (below). The sample chat the designer shows is `web/chat/preview/preview.js`
(`mountSample`, on the fixed conversation in `sample.js`): a fake transport answers every request,
so nothing reaches a session, and a send shows the chat's own "Message not sent" panel.

The website chat's layout and size are on **Agents → the agent → Embedding Options → Layout and
size** (`web/pages/agent/embedding/widget-layout.js`): floating window or side panel, and
`widget.window`'s size, units and `resizable`, in the same overlay (`widget.layout`, widget layer).
They wait for that page's save pill. They are not part of a look: a chat style picked in the
designer leaves them as they are (`withWidgetLayout` in `chat-designer/arrangement.js`). The few
behaviour values an agent page edits in its `chat` overlay (confirm Auto, its own default mode,
attachment limits) are on Modes & Models (Chat modes card) and Abilities (Tool Settings & Runtime card), through
`web/pages/agent/agent-models/chat-settings.js`.

The Chat options row **Browser** (`web/chat/controls/browser/`, listed in `chat-footer.json`'s
`controls.chat-options.items`) starts with a picture of each tab the chat has in the Browser page's browser; a press opens
the tab in the chat ([browser-page.md](../browser-page.md), "In the chat"). In the app it shows when the chat has such tabs or
the agent's Browser Control setting is Both. With Both, below the pictures: the chat's browser, who chose it and the agent's
reason, and the person's choice (server, own, or let the agent choose), sent to `PUT /api/v3/sessions/{id}/browser`
(docs/roadmap/browser-control-merge.md). In the chat on a website the row shows only when the chat has tabs, and lists only
those: what is described for Both is in the app only. Bringing a run back from the server browser is
on the card in the chat, not in this row ([browser-page-away.md](../browser-page-away.md)).

The Chat options row **Chat designer** (`web/chat/controls/chat-configurator/`, which keeps the
control id `chat-configurator`, listed in `chat-footer.json`'s `controls.chat-options.items`) opens
the agent's Chat designer page (`/agent/<name>/chat-designer`) in a real chat, for a manager only.
Inside the Chat designer's own sample chat it is absent.

## The Chat designer page

**Agents → the agent → Chat designer** (`web/pages/agent/chat-designer/`; `/agent/<name>/chat-designer`,
shown to the agent's managers) edits the agent's `chat-config/web` overlay by pointing at
the chat instead of reading rows. It shows the real sample chat (`mountSample`, with the draft's
files and no Preview label) at Desktop, Phone or Widget size. The sample sits on the page with no
card, frame or corners of its own, so every corner and edge in view is the design's; at Widget
size the window takes `chat-widget.json`'s radius and the launcher sits under it. Pressing any part of the sample, or picking its name under **Select a component** above it (which brings the part into view and lights it, as a press would; the widget's window and launcher switch to the Widget layout first; the progress note, which the idle sample does not show, lights the message box), shows that part's
options and opens a message box by the click. Pressing the part again, pressing away from the chat, or Escape lets it go. Nothing in the sample reacts to the press.
Every change redraws the sample at once, before Save.

For every signed-in caller who is not a guest (`GET /designer` `matcher`), a message box opens by the click
(docs/designer-agent.md "The message box by the click"). A request about the picked part goes first to the page's settings matcher,
whose sure change enters this same unsaved draft as one Undo step; what it hands over goes to the Designer agent when
the caller may use it (`available`; administrators only unless its `audience` is everyone), as a proposal entering the
draft the same way, and otherwise shows that the AI designer is not available yet. A guest has the options alone.

- **Options panel**: always there, beside the sample or, on a phone and in a page column too narrow for
  both (the conversation open beside the page), as the sheet. With nothing picked it is the whole chat's, headed **Chat
  configurations**: the `appearance.theme` keys every part inherits (Everywhere), then the chat card's own options with its
  templates. With a part picked it is that part's.
- **Start with template** (above the sample): the app's default (no template: an empty overlay)
  and every template in `web/pages/new-agent/templates/` (the same list as the Create agent page,
  docs/agent-chat-templates.md). Picking one replaces the whole draft with that template's
  overlay and redraws the sample; Save then sends the change from the saved overlay as one merge
  patch. The row names the template the draft
  matches, or "<template> (changed)" once a part is edited. **Start with controls preset** below it is described
  under Controls per member level.
- **Session shelf** and **Chat options** (beside the layouts, on the same row on every screen; on a phone each name takes two lines) draw those open over the sample
  (`designer-screens.js`, from the chat's own parts with sample content; the list's second row stands
  swiped aside with its buttons, and its third has its menu open over the rows below). Ticked, each opens with the chat's own motion and glows
  once it is fully open; unticked, the glow goes first and then it closes with that motion. Pressing an action there lights its row in the part's Content. The session list has Content only.
  Its sample opens in the agent's first view; its list and section button, its headings and Close work there, without
  saving or picking anything. **Views** heads its Content at the full level: **Opens in** (Sections or List), and a switch for each
  view. Without one of them the shelf has no button, and the last one can't be switched off.

- **Parts** (`PARTS` in `designer-model.js`): chat card, widget window, launcher, header, each
  header button, agent messages, your messages, message box, text field, each message-box button,
  chips above the box, panels, the session list and Chat options. Each part lists every key its components hold in any layer,
  every `surface` expanded to the full surface schema and every `appearance` block to the
  validator's schema. Every key any template or look sets is an option too, so a part can be
  built from nothing to the level of any template. The input for one option (slider, dropdown,
  colour and so on) is `settingInput` in `setting-input.js`, made of the app's shared controls and setting rows; the Components page (`docs/ui-components.md`) draws
  the same lists with it, over sample parts and without saving. Every bubble, chip, header band and divider,
  and every message-box and header control, takes a surface even where the app sets none.
  Surface padding takes one number or two (top and bottom, sides); margin one or four. The first
  press anywhere in the message box or the header, a control in it included, picks it whole
  (`footer.composer`, `.chat-panel-head`); while it or something in it is picked, a press in it
  picks the control (or field, chips or panel) under the press. The mouse-hover outline follows
  the same rule.
- **Background image**: every part's options include it, under its fill colour. A tile shows the
  picture the part has now; pressing it opens the agent's images to pick from, with **Upload…**, **No
  image** and, on an image no look or draft shows, **×** then **Delete?**. **Another image in the dark
  theme** splits it into a Light and a Dark tile. Fit, tile width, position and strength are ordinary
  options below it, and each can differ per layout. An upload is kept at once, but the look changes only
  on Save. A photo is redrawn in the browser first (`web/components/image-picker/image-file.js`), no larger than the limits file says.
- **Widget launcher**: its options are named for what they do, with the numbers' limits. **Pictures** lists the
  button's layers from back to front; each opens to its picture, size, place and movements, and can be moved,
  copied or removed. **Show how it reacts to a message** plays a sample message by the button in the sample.
- **Design and Content** (the message box and the header; the other parts' lists are described under Controls per
  member level): their options have a Design | Content switch under the title. **Design** shows their look options (surface, bar shape, divider,
  motion, band, title, buttons; the row lists are left to Content). **Content** fades the bar out
  of the sample and puts its layout grid in its place (`.cd-board`), clear of the other bar:
  for the footer the stage's `above` band, the `left` and `right` side columns, the bar's three
  rows of Left, Centre and Right (labelled Composer), and the `below` band (each band and side
  shows its filled rows and one more, up to three; the side columns stand as tall as the
  composer's three rows, their cells sharing that height); for the header its three rows of three
  cells. A placed control can be pressed, held and dragged to another cell or to another place in
  its cell (a mouse drag starts on the first move, a touch drag after a short hold so a swipe
  still scrolls; the message field drops only in the composer rows); the drop writes as a move. The panel picks the
  stage (Idle, which the sample shows, Compact or Primary). Pressing a cell lists its controls in
  order, with earlier and later, Change and Remove, then **Add a control** with every control the
  bar can hold (one placed elsewhere in the stage, in the other bar or in Chat options moves; the message field stays in the bar),
  and for a band row its align and wrap, for a side column its align and fold. Pressing a placed
  control opens that control's own options (the message field's, the progress note's, or the
  message-box or header button's), with its templates and **Remove from the footer** or
  **header**. The header's Share, Request help and People can be moved but not removed. **‹ Back** returns from a control to the grid, and from the grid to the sample as it
  is. Each footer cell's list is written on its own path (`<stage>.rows.<n>.<cell>`,
  `<stage>.above.rows.<n>.controls`, `<stage>.left.rows.<n>`); the header's three rows are written
  whole. An edit goes to Common, or to the viewed layout's layer when "Only on" is ticked, when the
  draft already holds that layout's own value there, or when the app gives that layout its own
  value there (the widget's bar row, the phone's header). An edit to Common first copies the value
  each such layout shows into its own layer, so it keeps it (`layoutCells`, `layoutLayer`, `placeControl` and `writeLayout` in `designer-model.js`).
- **Part templates**: each part's options start with a "Start from" row (a carousel): **App look** (none of the
  agent's own values for that part, to build it from scratch), then every chat style template and
  every look in `config/web/looks.json` that paints the part, cut to the part's paths in every layer with the
  look's own styles those values name (`partTemplates` in `designer-model.js`). Picking one
  replaces only that part's values; the row marks the template the part matches, or Custom.
- **Phone sheet**: the sheet is the shared slide-in shelf from the bottom edge (`side: 'bottom'`), in the look the chat's options
  have there. It starts closed to
  its handle and heading, and closes to them with every pick, so the message box and the sample have the room; a tap or a
  swipe up on either opens it low, with a picked action's row in view. Closed it is one line tall (68 px), with the save pill
  at the heading's right; where the whole heading, the level and Save don't fit on that line, only Save shows there and the level
  is back once the sheet opens or nothing waits. Open, the pill floats over its foot (`raise` in `save-pill.js`), and the last options scroll clear of it. The sample eases (0.2 s, as the shelf slides) to fit the
  room above it, so each change shows as it is made and Save stays in reach. A swipe on its handle
  or title makes it tall or low again, and a swipe down from low closes it; each tap on the handle
  takes the next height: closed, low, tall, and closed again. In a narrow page column on a wider screen the sheet keeps to that column, starts
  low instead of closed and stays as the person left it. With room for both the options stand beside the sample, clear of the save pill.
- **Picked part**: the part being edited (in Content mode, the grid's picked cell or control) gets a soft glow that pulses and slowly turns through the
  colours. It follows the part through the resize and any scroll; over a message it is cut at the
  header's lower edge and the message box's upper edge, and once the sample has resized the
  transcript scrolls so the picked message shows whole in the room between them. When the pick
  moves to another part the old glow shrinks to nothing and the new one grows from nothing where
  it lands; a redraw of the sample moves it without either. Reduced motion keeps the glow still,
  the move and the resize immediate. Presses in the sample show no tap flash and select no text.
- **Drag and pinch**: the picked part can be changed in the sample itself. A part with a
  `margin_px` (messages, the header's band, the message box, the field, the chips, the chat card,
  each control) moves with a drag in any direction, once the press has moved a few pixels. The
  picked part takes no scroll or swipe from a finger (`touch-action: none`), so a sideways drag is
  not taken by the page or the app around it; a finger anywhere else still scrolls the chat. The
  sample shows the new margin live as the part moves, and where it is let go sets it, top and left
  growing as right and bottom shrink, within the option's range. A part with a size takes a
  two-finger pinch, or a trackpad pinch or Ctrl and the scroll wheel: its text size (messages,
  the header's title, the message box, the field, panels), its surface height (controls, the chips
  and the chat card, which have no text size) or the widget window's width and height. A tip
  over the part shows the value while the gesture runs; letting go writes the row that the layout
  on show follows (its own split row, or Common) and the sample redraws. Escape cancels. The Content grid keeps its own drag.
- **Edge handles (mouse)**: with a mouse (`hover: hover` and `pointer: fine`), the picked part's
  four edges carry thin handles with a grip, cut to the room where the part shows and hidden in the
  Content mode. Dragging one moves that edge alone: its side of `margin_px`, the edge following the
  pointer; with Alt held, the part's `padding_px` instead (vertical or horizontal, half the move on
  each side, since padding is even). On the widget window the side edges set `window.width` (the
  window stands centred, so it grows both ways) and the lower edge `window.height`, written in the unit the size is set in; these two have no
  rows in the window's options. The sample's window takes its width and height from `chat-widget.json`. A tip shows the value, Escape
  cancels, and letting go writes the row the shown layout follows. Clicking an edge without moving
  it opens the option it sets in the part's options, scrolled into view and lit for a moment.
- **Layout columns**: each option starts as one row for **C**ommon. Ticking **D**esktop,
  **M**obile or **W**idget on it splits that layout onto its own row above, starting from the
  current value; ticking a layout on a split row moves it there, unticking drops its own value,
  and ticking Common on a split row makes that row's value everyone's. `appearance` keys other
  than `shape` exist only in the common layer and show "Same on every layout".
- **Saving**: every change is a draft held in the page, counted on the save pill, whose list has an undo for each and
  Reset all. Save sends one PATCH with the loaded `expected_revision`; a 409 shows a banner and keeps
  the draft until Reload. There is no Save to JSON here.
