---
title: "The control popover panel and the chat configurator"
status: living (surface layer released)
summary: "The control popover panel and the chat configurator, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, config/web/looks.json, config/web/styles.json, config/web/chat-ui.settings.json, web/components/appearance/appearance.js, web/chat/elements/index.js, web/pages/agent/identity/chat-designer/designer-model.js, web/components/save-pill/save-pill.js
---

# The control popover panel and the chat configurator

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

## The Chat configurator page

The look and behaviour of an agent's chats are edited on **Agents → the agent → Identity → Chat
configurator** (`web/pages/agent/identity/appearance.js`; `identitySection=chat-configurator` opens
it), shown only to someone who can manage the agent. It replaced the former Appearance page and
the former Server behaviour (chat customization) page. Everything is drawn in the shared settings
rows (`web/components/config-rows/`):

- the **plain-words box** (`createComposerBox`): a request in plain words lists the matching rows
  and changes; its Apply saves at once, and the page then rereads both documents and keeps the draft;
- a **Surface** choice (Common, Desktop, Mobile, Widget) for the rows below it;
- the **Whole look** row: a preset from `config/web/looks.json` laid over the draft (the server's
  merge), or Default for none; it reads Custom when the draft holds other values;
- the **look rows** from the descriptors in `config/web/chat-ui.settings.json`, by area (theme,
  whole-chat appearance, message box, message field, messages, header, chat frame, website widget):
  each shows the draft's value at its `overlay_pointer`, else the effective value at its `pointer`,
  and **Use app value** deletes the agent's own value; a colour's "none" is stored as `{"$none": true}`.
  The website chat's layout and size are not here: the website widget rows end with a link to Identity →
  Website chat widget, whose **Layout and size** rows (`widget-layout.js`) save them on their own into the
  same overlay (`widget.layout`, and `widget.window`'s size, units and `resizable`, widget layer). They
  are not part of a look: a whole look, a chat style or going back to the app's look leaves them as they
  are, and a draft open here or in the Chat designer moves onto the saved values;
- the **behaviour rows** (owner `config/chat/chat-preferences.json`) for the surface, editing the
  agent's `chat` overlay (`…/chat-config/chat`) at the key their id names;
- **Styles of your own** (border, backdrop blur, corner radius per style), **Advanced: every
  appearance value** and **Advanced: every chat behaviour value** (raw rows over the effective
  documents for the surface), and **Use the app's look / behaviour for everything**.

- Edits of either document are a **draft** held on the page. The save pill (`web/components/save-pill/`, as
  on the Abilities and Models pages) counts them; its chevron lists them, each with its own undo, and **Reset all** drops them.
  **Save** sends each changed document as one `PATCH` (`draftPatch`: each changed key,
  `null` for a removed one, a removed group as one `null` no higher than a layer or a style
  name) with the revision the page loaded. A `400`'s reason shows in that list and the draft
  stays; a `409` shows the "changed elsewhere" banner, and **Reload** reads the latest documents
  and keeps the draft, compared with them. Leaving the page with a draft asks first.
- **Open chat** shows the **mock chat** (`web/chat/preview/`) in the real chat panel: the
  desktop column (shown if it was hidden), or on a phone the chat page, reached with the same
  slide as the edge swipe (`slidePage` in `drawer-swipe.js`). It mounts the real chat on one
  fixed sample conversation (`sample.js`): your and the agent's bubbles, markdown with a code
  block, a small and a large table, an attachment, the activity group (from `elements/index.js`'s
  sample: thinking updates, every kind of tool call done, failed and still running, a saved
  approval, a mode change, a compaction, a model fallback, an unreachable model and a response),
  a background update, a system line, every panel an agent presents (to-do list, status, choice
  and form in each state: open, paged, answered with a comment, dismissed), and a run still
  working on the last message, so the progress line reads Working…, the typing dots show and
  Stop replaces Send; each message says what it shows. A send from the sample is refused. The
  "Message not sent" choice draws that panel directly into the chat's action panel slot, as the
  components gallery does. The real chat raises it when a send is refused or its retries run out: the reason stays
  above the message box, with Retry and Dismiss, until the next send, and the text is back in the box. A fake transport
  answers every request from the sample, so nothing reaches a session and every button works
  with nothing behind it. The panel carries a **Preview** label and never writes the address bar.
- The mock chat paints the **draft**: the page resolves each chat file for the mount's profile
  client side (the saved resolved file, with each component's keys replaced by
  `draftEffective`: the app's values, then the draft's Common layer, then its profile layer) and
  seeds them under a `preview~<agent>` key, so the real agent's cached files stay as saved. Every
  edit redraws it (250 ms after the last).
- Leaving the configurator page for any page but the chat, or choosing a real session, puts the
  panel back on the conversation it showed before. Returning to the configurator's own address
  (a phone's Back to settings) keeps the preview.
- **Open widget** (`web/chat/preview/widget-preview.js`) shows the website widget's own launcher
  and floating window or side panel (`web/chat/widget/window.js`, as `embed/loader.js` builds them) over the page,
  with the sample chat inside, all painted from the draft (chat-widget.json's window and launcher,
  and the widget profile's chat files). No iframe and no embed descriptor: nothing leaves the page.
  Every edit redraws it; **Close widget preview** or leaving the page removes it.
- The sample shows its activity group to any viewer (`elements/index.js` lets the sample past the
  administrator check that real activity needs), since it holds no private journal.

The Chat options row **Browser** (`web/chat/controls/browser/`, listed in `chat-footer.json`'s
`controls.chat-options.items`) shows only when the agent's Browser Control setting is Both: the chat's browser,
who chose it and the agent's reason, and the person's choice (server, own, or let the agent choose), sent to
`PUT /api/v3/sessions/{id}/browser` (docs/roadmap/browser-control-merge.md).

The Chat options row **Chat configurator** (`web/chat/controls/chat-configurator/`, listed in
`chat-footer.json`'s `controls.chat-options.items`) opens that page in a real chat, for a manager
only. In the mock chat it becomes **Back to settings** (on a phone, back to the page with the
swipe's slide) and **Show a panel**, a list that puts one card on the sample with its matching
message: tool approval (a run waiting for approval), messaging approval, a run waiting for someone
else, Git access removal, message not sent, credential, site access and Git access
requests (`app_view.request`), an agent question and an agent form (`user_reply` components), a
host request (decided on the Builds page, so in the chat it is the agent's message and a
display-only status panel), the widget's sign-in panel (`core/sign-in-panel.js`; its buttons only
close it), run recovery, a failed run, or the empty chat. The former surface levers
in this row were removed with the page.

**Save to JSON** (app administrators only, from `/auth/me`): writes the draft look into the app's
own files so it becomes every agent's default. It starts a chat with `shared_default`
(`web/components/agent-chat/agent-chat.js`) whose first message lists, for every value the draft
sets, the file (`config/web/chat/<file>` by component, `config/web/styles.json` for the agent's
styles), the JSON pointer (`/<layer>/<keys…>`) and the value (a bare `null` for paint nothing), and
asks the agent to edit them by hand in a broker task, keep their formatting, then check, finish and
report the commit. Images the look uses are first copied to the default agent's (`withAppImages`), so the
app's look keeps them if this agent is changed or deleted; they are data of this installation, not files
in the repository. **Copy hand-off** copies the same text to paste into an agent chat, and it is
shown when the chat cannot start. The agent's overlay is untouched.

## The Chat designer page

**Agents → the agent → Identity → Chat designer** (`web/pages/agent/identity/chat-designer/`;
`identitySection=chat-designer` opens it) edits the same `chat-config/web` overlay by pointing at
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
  both (the conversation open beside the page), as the sheet. With nothing picked it is **Whole
  chat**: the `appearance.theme` keys every part inherits (Everywhere), then the chat card's own options with its
  templates. With a part picked it is that part's.
- **Start with template** (above the sample): the app's default (no template: an empty overlay)
  and every template in `web/pages/new-agent/templates/` (the same list as Identity → Profile,
  docs/agent-chat-templates.md). Picking one replaces the whole draft with that template's
  overlay and redraws the sample; Save then sends the change from the saved overlay as one merge
  patch, which ends the same as Profile's reset and apply. The row names the template the draft
  matches, or "<template> (changed)" once a part is edited. **Start with controls preset** below it is described
  under Controls per member level.
- **Show session list** and **Show chat options** (beside the layouts) draw those open over the sample
  (`designer-screens.js`, from the chat's own parts with sample content; the list has one row with its menu and one
  swiped aside). Pressing an action there lights its row in the part's Content. The session list has Content only.

- **Parts** (`PARTS` in `designer-model.js`): chat card, widget window, launcher, header, each
  header button, agent messages, your messages, message box, text field, each message-box button,
  chips above the box, panels, the session list and Chat options. Each part lists every key its components hold in any layer,
  every `surface` expanded to the full surface schema and every `appearance` block to the
  validator's schema. Every key any template or look sets is an option too, so a part can be
  built from nothing to the level of any template. Every bubble, chip, header band and divider,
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
- **Phone sheet**: the sheet is the shared slide-in shelf from the bottom edge (`side: 'bottom'`). It starts closed to
  its handle and title, and closes to them with every pick, so the message box and the sample have the room; a tap or a
  swipe up on the handle opens it low, with a picked action's row in view. The save pill floats over its foot (`raise` in
  `save-pill.js`), and the last options scroll clear of it. The sample eases (0.2 s, as the shelf slides) to fit the
  room above it, so each change shows as it is made and Save stays in reach. A swipe on its handle
  or title makes it tall or low again, and a swipe down from low closes it; a tap on the handle
  switches between the two heights. In a narrow page column on a wider screen the sheet keeps to that column, starts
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
