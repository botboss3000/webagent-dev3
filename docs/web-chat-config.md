---
status: living (surface layer released)
summary: Web chat appearance and configuration: the per-agent welcome text and starter questions in an empty chat, surface schema, styles, per-agent overrides, background images behind any element, the shared control registry, line-based composer sizing (`min_lines`/`max_lines`, font/line height, padding on top), top-bottom fades, the control popover panel, the Chat configurator page (look and behaviour rows in one draft, the mock chat and widget preview with every element and panel, Save to JSON), the Chat designer page (press a part of the sample chat to edit it, a message box by the click, the options panel with the whole chat's options when nothing is picked, Common/Desktop/Mobile/Widget columns, its phone sheet on the shared shelf, Design and Content per part with the footer's and header's layout grid, the session list and Chat options drawn open), the composer's notices strip and staged files, the phone card's clipped corners following the composer pill, and the shared slide-in shelf (`web/components/shelf/`, from the left, right or bottom edge) that slides and fades the phone session shelf and sidebar drawer in and out inside the active view card so its per-agent corners and border frame them, and the header's session bar (`session-title`) and compact `session-button` control
covers: config/web/chat/*, config/web/looks.json, config/web/styles.json, config/web/chat-controls.json, config/web/chat-ui.settings.json, crates/modules/webapp/src/web_config.rs, crates/modules/webapp/src/chat_images.rs, crates/modules/chat/src/controls.rs, web/components/appearance/appearance.js, web/chat/elements/index.js, web/pages/agent/identity/chat-designer/designer-model.js, web/pages/agent/identity/chat-designer/arrangement.js, web/pages/agent/visitor-level.js, web/components/save-pill/save-pill.js
---

# Web chat appearance and configuration

How the `web/` chat surface is styled and configured: one surface schema, shared style
recipes, colour declared per component, and per-agent overrides. The live settings are
the files under `config/web/chat/` and `config/web/styles.json`; this page explains them
and says what is built and what is not.

Status: the surface layer is implemented and released. Per-agent overrides are built on the
server (storage, validation, the resolved serving route, the management API and the agent
tool) and in the browser (shared loader, agent-keyed memory, the embed descriptor), with the Chat
configurator and Chat designer pages as editors. See
[Implementation status](#implementation-status).

## The one idea

Every painted element — the composer bar, each control inside it, each message bubble, the
chat panel frame, and future ones such as a bubble gutter — accepts **the same `surface`
block**. No component invents its own appearance keys, and no component stylesheet declares
its own `background`, `border`, `box-shadow`, `border-radius` or `backdrop-filter` for a
configured surface.

```json
"surface": {
  "style": "panel",
  "fill": "elev",
  "image": null,
  "ink": "auto",
  "border": null,
  "elevation": null,
  "backdrop": { "blur_px": null, "saturate": null },
  "radius_px": null,
  "padding_px": null,
  "height_px": null,
  "margin_px": null,
  "border_tone": null,
  "border_width_px": null,
  "border_style": null,
  "shadows": null,
  "outline": null
}
```

`shadows` is the surface's own shadow list (at most 4, drawn in order), each
`{x_px, y_px, blur_px, spread_px, colour, inset}`: a hard offset ("sticker") is blur 0, a soft drop
has a large blur and a negative spread, a thin ring is offset 0, blur 0, spread 1–2. When set it
replaces `elevation`; `highlight` and `bevel_px` still add to it. `outline` is a second line apart
from the border, `{width_px, style, offset_px, colour}`; a negative `offset_px` draws it inside the
surface (the restaurant demo's inset frame). Widths may be fractional (1.5). Ranges: offsets and
spread −64–64, blur 0–128, outline width 0–16 and offset −32–32. Shadows draw outside the card, so a
card with a large or offset shadow needs a `margin_px` that leaves room for it.

`border` picks the weight token (line, hairline, strong); `border_tone` is a tone word (muted,
accent, danger, success) or a colour; `border_width_px` (0–16) sets an exact thickness and draws
an outline even with no `border` (0 draws none); `border_style` is solid (default), dashed,
dotted or double. `margin_px` (one number or four, top/right/bottom/left) is the gap to the
element's container; the shared resolver sets it and clears only a margin it set.

`image` paints a picture over the fill, on any surface; see [Background images](#background-images).

**The chat panel as a card.** `chat-shell.json`'s frame has two blocks. `surface` paints the
card, which is the mount's `.chat-surface` (fill, corners, outline, `margin_px`), so desktop, phone
and widget share one geometry. `surround` paints the mount round the card: `background` is what
shows past the card's margin and corners, and `clip` cuts the card's content to its corners
(`paintFrame` in `web/components/appearance/appearance.js`; CSS in `web/chat/chat.css`). The app's
values: desktop has a white (light) or `elev` (dark) card with 16 px corners, a hairline outline,
`margin_px` `[8, 8, 8, 0]` (the divider is its left gap) and the page as its surround; the phone
card is full width and clipped, with no surround of its own: the phone backdrop is the installed
app's system-bar colour (`theme_color` in `web/manifest.webmanifest`, which the shell copies into
`--system-bar`), so the card's 33 px corners reveal it and the content panel's 25 px corners reveal
the same colour. On a phone, the session shelf and the sidebar drawer use one shared slide-in shelf component
(`web/components/shelf/shelf.js` and `shelf.css`): the panel slides in from its left or right
edge while its backdrop fades, and slides back out before the persistent sidebar returns to
its home slot or the one-shot session shelf is removed; reduced motion keeps both immediate.
The shelf also comes from the bottom edge (`side: 'bottom'`), which the Chat designer's phone
sheet uses; the edge-swipe helper only follows sideways swipes, so a bottom shelf's caller handles
its own up-and-down swipe.
Both open inside whichever card is on stage — the content panel, or the shown agent's chat card
— so that card's own corners, border and clip frame them; the chat card's geometry comes from
the agent's resolved `chat-shell.json`.
The 33 px corners are fixed in the config; the composer's pill (26 px radius on a touch screen,
from 44 px buttons plus their 4 px margin, halved) keeps an 8 px gap to the card's sides, so the
pill's corner arc sits 34 px from the edges and the two arcs are concentric to within a pixel. The
composer's `margin_px` (`[0, 8, 8, 8]` in `chat-footer.json`) leaves the same 8 px below it. Both
numbers are fixed in the config, so a mount with different control sizes keeps the configured card
radius. The
widget keeps the plain frame but now has a 33 px clipped corner radius, so its content is clipped to rounded corners; the widget window still shows through the transparent surround. Agents override any of these per layout
(Chat configurator frame rows; overlay keys `frame.<layer>.surface.*` and
`frame.<layer>.surround.background` / `.clip`).
**The app follows the chat.** The sidebar, cards, pages and highlights take the colours of the
agent open in the chat panel (the desktop column, or the phone's chat page). When a chat finishes
painting, `web/chat/chat.js` announces its resolved `chat-shell.json` (`chat:look-applied`) and
`web/shell/app-palette.js` writes the palette's base colours onto `<body>`: the panel colour
(sidebar and cards) is `appearance.theme.base`, else `theme.colour`, else the card's `surface.fill`;
the page is one lightness step below it; the accent is `appearance.theme.accent`, else
`theme.brand`, moved toward the text colour when it would not read on the page (contrast below 3).
Text is black or white, whichever reads better. A tone name or null leaves the app's own value for
that theme, so `shared_default` shows what the app files say. Borders' width, shadows, corners,
fonts and images are not taken over. Corner chats, previews and website widgets never change the
app, and every chat on the page keeps its own look: its mount recomputes the palette from the app's
plain bases (`web/shell/tokens.css`). The last colours are remembered per browser so a reload opens
in them. A change of colours spreads across the app as a soft-edged circle from the chat, and the
light/dark switch does the same from its button (`web/shell/colour-wave.js`, a browser view
transition); on a phone's chat page, with reduced motion or without browser support it is instant.

The header, the messages and the message box sit on the card absolutely, so they would ignore its
padding. The card therefore publishes two values (`setCardInset` in `appearance.js`), which `chat.css`
and `header.css` use on the column, the phone page and the widget alike:

- `--card-inset`: the larger of the card's `padding_px` and the reach of an inward outline (negative
  `offset_px`: the outline's width plus the offset, less the border). The header, the messages and the
  message box all move in by it, so nothing touches the inset frame line.
- `--card-gap`: 8 px when the border is heavier than a hairline (over 1 px). It is padding on the header's
  rows and the notices strip, so text and buttons keep off the border while a coloured header band, the
  header divider and a docked message box still meet it. `band.surface.padding_px` replaces it.

A card with neither sets no value and keeps the edge-to-edge placement. `band.surface.padding_px` pads the
header's rows, not the band, so the divider under them is as wide as the band.

A card with its own ink (`frame.surface.ink` as a colour) marks itself `data-card-ink`: activity rows,
notices, labels and the buttons under a message sit straight on the card, so their greys are mixed from
the card's ink and fill. A dark card stays readable in the light theme.

## Background images

Every surface takes an `image`: the chat stage (`frame`), each side's bubbles, the message box, the
text field, every message-box and header button, the header's band and rows, the footer's bands and
side columns, and the chips. Each element has its own, and a layout or a style recipe can set or
change one like any other surface key.

```json
"image": { "src": "/chat-images/agent-1/0123…ef.webp", "fit": "cover", "position": "center",
           "tile_px": null, "opacity": 0.3 }
```

| Key | Meaning |
| --- | --- |
| `src` | the link of a picture (below), or a `{ "light": …, "dark": … }` pair of them; `""` on one side shows none in that theme |
| `fit` | `cover` (default: fills the element, cut to fit), `contain` (whole picture once), `stretch`, `tile` (repeats) |
| `tile_px` | how wide one tile is, 8–2000; the picture's own size when unset |
| `position` | `center`, a side, or a corner such as `top-left`; unset, a tile starts at the top left, so a pattern holds still while a reply grows, and anything else is centred |
| `opacity` | 0–1, default 1. Below 1 the fill colour (the page colour when there is no fill) is laid back over the picture, so text on it stays readable; the element itself does not fade |

On a phone the chat card shrinks while the keyboard is open, so a `cover` or `contain` picture on it is
fitted again to the smaller card; a tile starting at the top does not move.

Two places without a surface take the same block: `appearance.common.appearance.misc.image` paints
pop-ups, side sheets, approval and notice cards, and `widget.launcher`'s `launcher.image` paints the
website launcher (with `"icon": "none"` the picture is the whole button; `opacity` does not apply there).
The launcher can also be drawn from up to 12 pictures that move (`launcher.art`), and has a `surface` of
its own that takes only the keys a website button paints; see [Chat widget](chat-widget.md), "The button's look".

`auto` ink reads the fill, not the picture, so a surface with an image behind text should name its
`ink` or lower `opacity`. The save response warns once for each part that shows an image, because its
contrast cannot be measured.

**Links.** A look stores a link, never the picture. Two forms are accepted, and nothing else, so a
value can neither load another site nor add CSS (`link_ok` in
`crates/modules/webapp/src/chat_images.rs`; the browser checks the same pattern before painting):

- `/chat-images/<agent>/<id>.<ext>`: a picture kept with an agent;
- `/web/chat-images/<name>.<ext>`: a file shipped with the app in `web/chat-images/`, for the app's own
  files (`button-*.svg`, the pictures of the chat style templates' website buttons).

**The avatar picture.** Identity → Profile → Avatar picture sets one of the agent's pictures as its avatar
(`avatar_image` of `PUT /api/v3/models/agents/{id}/identity`: a link of this agent's or the app's, `""` for none; a plain
column beside `avatar_color`). `web/components/agent-avatar/agent-avatar.js` draws it wherever the agent's initial
stood: the sidebar, the session lists, the chat's header and Chat options button, and the website button when
`launcher.icon` is `avatar`. The avatar colour stays behind it, for drawings with a clear background. A header look
that paints the avatar control itself (`controls.agent-avatar.surface`) replaces that colour, not the picture.

**An agent's pictures** are plain files in `agent_data/<agent>/chat_images/`, so they count toward the
agent's storage and are deleted with it (`crates/modules/chat/host/chat_images.rs`):

| Call | Meaning |
| --- | --- |
| `GET /api/v3/agents/{id}/chat-images` | the pictures, newest first: `{id, src, bytes, media_type, in_use}` |
| `POST …/chat-images` body `{data}` (base64), `{svg}` (text) or `{attachment_id}` (an image sent in the caller's own chat) | keep one and return its `src` |
| `DELETE …/chat-images/{image}` | remove one; `409` while this agent's or the app's saved look, or the agent's avatar, shows it |

The same managers as the look's own API may call them; anyone else gets `404`. The format is read from
the bytes: PNG, JPEG, WebP, GIF, AVIF or SVG. An SVG with scripts, event handlers, embedded pages or
links to other files is refused. A JPEG loses its camera details, location included, but keeps the
turn a phone recorded. Limits are in `config/web/chat-images.json` (largest picture and SVG, how many
one agent keeps, and how far the designer shrinks a photo before sending it).

The Chat designer's agent keeps pictures the same way, through its `designer_add_picture` tool
(docs/designer-agent.md).

`GET /chat-images/{agent}/{file}` serves a picture to anyone who has its link, without a sign-in, because
a website visitor's browser asks for it. The links in a look are already public to whoever can open the
agent's chat or widget; the 32-digit random name keeps every other picture from being found. The
answer never changes under its link, so browsers keep it for a year, and it carries a sandboxing
content policy, so an SVG opened on its own runs nothing.

## Colour is the component's, a style is structure

A **style** describes how a surface is built: its outline, depth, blur and bevel.
A **colour** is declared by the component, in its own file, next to the layout it belongs
to. That split is deliberate — if a recipe carried colour, editing a shared style would
silently repaint every agent that referenced it. The two shared recipes `raised` and
`floating` do name a default fill tone (`elev`); a component's own `fill`, `null` included,
always wins over the recipe.

The shared recipes live in `config/web/styles.json`:

| Style | Structure |
| --- | --- |
| `flat` | elevation 0 |
| `raised` | fill `elev`, elevation 2, a top highlight |
| `floating` | fill `elev`, elevation 3, a hairline border, a top highlight |
| `glass` | fill alpha 0.5, `blur(8px)` and saturate 1.4, elevation 2, a 4px bevel |
| `glass_strong` | fill alpha 0.75, `blur(16px)` and saturate 1.2, elevation 2, a 4px bevel |

A surface that names no style, or a name the file does not have, paints from its own keys
only. An agent may add recipes of its own (see below).

## How a colour reaches an element

Three levels, and configuration only ever touches the first:

1. **Tone** — the config names a tone (`page`, `elev`, `tint`, `tint_2`, `tint_strong`,
   `accent`, `accent_soft`, `danger`), a hex, an `rgb()`/`hsl()` literal, or a
   `{ "light": …, "dark": … }` pair.
2. **Token** — `web/shell/tokens.css` says what each tone means, once per theme. `tint` is
   `#e8e8e8` in light and `#2a2a2a` in dark.
3. **Declaration** — the resolver writes a CSS custom property on the element, and one
   shared rule paints from it.

So naming a tone is the normal path, and it works in both themes for free. A hex is allowed
for deliberate brand colour; a `{light, dark}` pair is the right way to say "near-black
surface" and get a near-white one in light mode. A colour an agent chooses must be a tone or a pair, never a single literal
(see [Validation](#validation)).

### Worked example: blue in light, dark grey in dark

```json
"surface": {
  "style": "glass",
  "fill": { "light": "#2563eb", "dark": "#1c1c1c" },
  "fill_alpha": 0.55,
  "ink": "auto"
}
```

`auto` reads the colour that was actually painted and picks black or white by contrast, so
the blue gets white text (about 5.2:1) and the dark grey gets white text too (about 15:1).
It stays correct if the fill is changed later.

When `fill_alpha` is below 1 the colour the eye sees is the fill mixed over whatever is
behind it, so `auto` must judge contrast on that mix: the fill composited over the nearest
enclosing painted surface (or the page background `page`), not the fill alone. Over a
blurred backdrop the content behind can vary, so a surface with `fill_alpha` below 0.7 and
`backdrop.blur_px` set should name its `ink` explicitly rather than rely on `auto`. `ink` also accepts `inherit` (take the
enclosing surface's ink), `theme` (`--fg-1`, the page's own text colour), or any tone or hex.

## Ink is inherited, not repeated

CSS custom properties inherit, so one `ink` on the composer covers every child: the field,
the buttons, the placeholder. A control that needs different text says so on itself — the
send button on an accent fill declares its own `auto` — and nothing else repeats a colour.

## Controls per member level

`config/web/chat-controls.json` is the catalogue of every chat control, in six groups: `chat` (header,
message box, Chat options), `mine` and `replies` (the buttons under a person's and the agent's messages
and their More menus), `menu` and `swipe` (a session row) and `launcher`. For each setup (`full`,
`standard`, `simple`) `who` names the lowest member level that has the control; `fixed` controls are
always shown; the header's Share, Request help and People buttons are fixed too, and appear only when the open chat calls for them
([shared-conversations.md](shared-conversations.md)). An agent's own record is the chat-config document `controls`:
`{setup, who: {"chat.mode": "member"}}` (`GET/PATCH/DELETE /api/v3/agents/{id}/chat-config/controls`).
The rule is in `crates/modules/chat/src/controls.rs`.

- A person holds a control when some layout places it and `who` names their level or one below it.
  A control in no list is in the warehouse: nobody has it. A deleted level leaves it to operators.
  App administrators count as operators and always read costs, model names and context figures.
- **The server enforces it.** An action without its control answers 403: attach, dictation, mode, model,
  browser (`PUT /sessions/{id}/browser`; the controls then carry no `browser`, and a joined person who sees
  only a part of the chat gets neither), compaction, undo, fork, tasks, recorded actions, Main Notes, sub-agent chats, issue reports. Costs,
  model names and context figures are left out of that person's run rows, snapshot, usage and session
  statistics. Pin, rename and archive are refused only on a website: the app's All sessions page
  always offers them. A model or mode saved before its control was taken away stays stored but
  does not apply to that person's messages. Sub-agent and auditor chats keep theirs.
- Resolved files hold only what the reader has; `chat-shell.json` adds the list as `held`. The ETag
  covers it. `GET /sessions?profile=` adds `row_controls` per agent, so each row follows its own agent.
- A signed-out reader of the main agent or a share link gets that agent's look with a visitor's
  controls. Private and unknown agents answer the same app values.
- **Websites** follow the same rule: `website_actions` in the catalogue lets a website sign-in use the
  session and message actions its level holds, on its own chats with that agent; `false` refuses them all. Settings, builds and administrator sign-in stay refused.

`chat-sessions.json` (component `sessions`) orders a session row's right-click menu and swipe buttons;
`gutters` in `chat-messages.json` orders the buttons under each side's messages, with an optional
`more` list per side (else `more_menu.order` serves both). Each session detail (`tasks`, `builds`,
`artifacts`, `actions`, `main-notes`, `sub-agents`, `issues`) is a control of its own, as a Chat options
row or a button. App administrators also get debugging rows: ids and run facts in More, its diagnostics,
and Report an issue.

Setups: `full` (Everything) is the main agent's, `standard` every other agent's, `simple` a website chatbot. A
setup may carry its own arrangement (`arrange`, shaped as a `web` overlay), which the agent's lies over.

**Content in the Chat designer** (`arrangement.js` in `web/pages/agent/identity/chat-designer/`) edits both. A part
that holds controls (header, message box, each side's messages, the website launcher, the session list, Chat options) has
Content beside Design in its options: the header and the message box as their layout grid, the others as lists with
earlier, later, Remove and "Add a button"; the launcher one choice per corner. A control has one place in its group:
adding one that sits in the header, the message box or Chat options to another of them moves it there.
The save pill always holds the member level: Operators is the full arrangement; at a lower level Content only hides or
shows what the level above has, and the sample shows what that level sees. The look is the same for every level.
**Start with controls preset** above the sample picks a setup (Everything, Standard or Minimal, the title of `simple`);
over the agent's own arrangement it asks first, then clears that and its levels. Choosing a chat style keeps them (an
agent whose header and message box still sit as a chat style, or the app, laid them out gets the new style's layout:
`pickStyle` in `arrangement.js`).

The Abilities page has the same pill at its bottom right (`web/components/save-pill/`): its settings for every level wait for one Save there
(`web/pages/agent/abilities/draft.js`); forms with a Save of their own keep it.

The Models page has the pill too: below Operator it shows the level's models, defaults and
highest effort (docs/model-assignment.md, "Models per member level").

**While an agent takes no visitors** (Registered, `member_access.visitor_access` off; docs/person-limits.md, "Who
can use an agent"), the picker on these three pages lists Visitor greyed. Pressing it by mouse, touch or keyboard leaves the level as it is and opens a small dialog
that says so, with a link to the agent's Members and access page (it asks first when there are unsaved changes). The
Visitor settings are kept and can be edited again once visitors are let in. For the built-in
Designer, which is always private, the dialog says that instead. When the setting cannot be read, Visitor stays open. This is guidance on the page only:
the server still accepts a change to that level. The rule is `web/pages/agent/visitor-level.js`, the picker
`setLevel` in `web/components/save-pill/save-pill.js`.

## Merge rules

| Rule | Meaning |
| --- | --- |
| objects merge | a profile overlay changes only the keys it names |
| keyed lists merge by `id` | a list whose items all carry a string `id` (commands) merges item by item: an overlay changes the items it names, removes one with `{ "id": …, "removed": true }`, and items the app adds later still appear. The app's files hold no such list today: controls are an object keyed by control id, which merges by key |
| row lists replace | `rows` are layouts, so an agent overlay that names them replaces them whole; any control id the app had laid out and the new rows lose is appended to the last row's right cell, so a newly added app control is never silently hidden. A file whose layer sets `rows_may_drop: true` (the header) keeps the agent's rows exactly, so an agent may leave out any control, down to an empty header, except those its `rows_keep` names (`share`, `request-help` and `people`): a missing one is put back in the second row's right cell. This holds in every layout, the website widget's too. `header` lists `rows`; an agent's rows are checked as at most three rows of `left`, `center` and `right` control-id lists plus an optional row `surface` |
| other arrays replace | a list with no `id` is replaced whole |
| `null` | paint nothing for that key — a real value, not "unset". In an agent's stored overlay write it as `{"$none": true}`, because the store's merge patch uses a bare `null` to delete a key |
| omitted key | inherit from the style, then the component default |
| delete to inherit | an override stops overriding a key by not mentioning it |

Order: app base → profile (`desktop` / `mobile` / `widget`) → agent overlay.

`null` and "inherited" are two different states: `null` means "paint nothing" and is kept
through the merge, an omitted key means "take the value from the level below". An overlay
can only return a key to inherited by deleting it, so the editor must show the two
differently (an "inherited" label with the value it inherits, versus "none").

## Per-agent overrides (built, server side)

An agent may own one override document, keyed by **component name**, with an optional
`styles` block so a custom look can be defined once and referenced by several components.
Under a component the next level is a **layer** (`common`, `desktop`, `mobile` or `widget`)
and below that the component's own keys:

```json
{
  "styles": {
    "agent_glass": { "border": "line", "backdrop": { "blur_px": 18 }, "radius_px": 14 }
  },
  "composer": {
    "common": { "surface": { "style": "agent_glass", "fill": { "light": "#2563eb", "dark": "#1c1c1c" }, "ink": "auto" } }
  },
  "widget.window": {
    "common": { "window": { "background": { "light": "#ffffff", "dark": "#101828" }, "radius": 16, "theme": "dark" } }
  }
}
```

Component names, not config file paths, so splitting or renaming a config file never orphans
saved overrides. Each app file under `config/web/chat/` declares a `components` block — the
component names it owns and which of its keys an agent may override:

| File | Components (overridable keys) |
| --- | --- |
| `chat-footer.json` | `composer` (`surface`, `motion`, `idle`, `compact`, `primary`, `bar_shape`, `divider`, `buttons`), `controls` (`controls`), `chips` (`chips`) |
| `chat-messages.json` | `bubble.user` (`user`), `bubble.agent` (`agent`, `gap_px`), `gutters` (`gutters`) |
| `chat-sessions.json` | `sessions` (`menu`, `swipe`) |
| `chat-header.json` | `header` (`controls`, `rows`, `band`, `divider`, `title`, `buttons`) |
| `chat-shell.json` | `frame` (`surface`, `surround`), `theme` (`theme`), `appearance` (`appearance`) |
| `chat-widget.json` | `widget.layout` (`layout`, `panel`), `widget.window` (`window`), `widget.launcher` (`launcher`) |
| `chat-scroll.json`, `chat-session.json`, `screen-wake.json` | none: behaviour is not agent-overridable |

Bubble sides (`user`, `agent`) also take `tail_corner_px` (the sender's corner, bottom or with `tail_at: top` the top), `tail` (a drawn pointed tail at that corner), `accent_line` `{width_px, colour, gap_px}` (a line on the outer side) and `text` `{font, size_px, line_height}`; `font` must be a key from `config/web/fonts.json` and `colour` follows the colour rules below. The top-level `gap_px` spaces the messages.

An agent arranges its controls with the keys above: the header's `rows`, the composer stages,
`gutters` and `sessions`. Who has a control is not here but in the `controls` document
("Controls per member level" above), and models per level are in `model_levels`
(docs/model-assignment.md). Breakpoints, scroll and session behaviour are in no list, so an agent
cannot change them. Adding a key later is a config edit, not a schema change. A test checks that every listed key exists in its file.

One document, not one column per file: it gives a single revision fence and one atomic save,
it allows cross-file validation (a bubble naming a style the same document defines), and it
stays readable on a phone.

### Validation

Agent owners need not be administrators, so every value is untrusted input:

- colour values are parsed exactly, never by prefix: a tone name, `#rgb`/`#rrggbb`/`#rrggbbaa`,
  or `rgb()`/`rgba()`/`hsl()`/`hsla()` with numeric arguments only. Anything else — `url(…)`,
  `var(…)`, `;`, `{`, `}`, comments, other functions — is rejected, so a value can never add
  CSS or load an outside resource. `ink` also accepts `inherit`, `auto` and `theme`;
- numbers are range-checked: `fill_alpha` 0–1, `elevation` a whole number 0–4, composer `padding_top_px`, `padding_right_px`, `padding_bottom_px`, and `padding_left_px` 0–64, composer `scroll_top_fade_px` / `scroll_bottom_fade_px` 0–4, and composer line sizing `font_size_px` 0–64, `line_height_px` 0–200, `min_lines`/`max_lines` 0–20 (per stage `idle`/`compact`/`primary`; 0 means unconfigured and resolves to the usable default),
  `backdrop.blur_px` 0–64, `backdrop.saturate` 0–4, `radius_px` 0–64, `pill` or four corners [top-left, top-right, bottom-right, bottom-left], `padding_px`
  0–64 (one number or [vertical, horizontal]), `height_px` 0–200, `bevel_px` 0–16, `margin_px` 0–64 (one number or four), `border_width_px`
  0–16, and `border_style` one of solid, dashed, dotted, double; `shadows` at most 4 entries with x/y/spread −64–64 and blur 0–128; `outline` width 0–16 and offset −32–32;
- an `image` takes only the keys above, and its `src` only the two link forms;
- unknown style, tone, component, layer and surface key names are rejected, and so is a key
  outside the component's list;
- every other leaf must have the same JSON type as the app's value (where the app's value is
  `null`, any plain value is accepted); text is at most 200 characters, may not contain CSS
  hazards, and known words are checked (`enter_behavior`, `list_enter`, `theme`, `mode`,
  `shape`, `position`, `icon`, `easing`);
- in an agent overlay a single colour literal is refused: give a `{ light, dark }` pair or a
  tone name, so the colour is chosen for both themes;
- contrast of every changed fill/ink pair is computed in **both** themes (over the page when
  `fill_alpha` is below 1) and a poor result is returned as a warning in the save response,
  never blocked; `auto` ink is judged where it is painted;
- a control id under `controls` that the shipped file does not name (under `controls` or in `rows`) is dropped
  when resolved, with one log line, rather than refused;
- a bare `null` is refused: write `{ "$none": true }` to paint nothing, or patch the key to
  `null` to inherit the app's value again.

### Storage, management and the tool

The overlay lives in the existing revision-fenced per-agent config store as document kind
`web` (key `agent:<id>:ui_config:web`), beside `chat` and `session_dropdown`: the same
ownership checks, atomic save and conflict detection, the same 64 KiB limit and reserved-key
check, and the same merge patch (a patch `null` deletes a key).

| Call | Meaning |
| --- | --- |
| `GET /api/v3/agents/{id}/chat-config/web` | `{agent_id, document, overlay, revision, effective, inherited, warnings}` |
| `PATCH …/web` body `{patch, expected_revision}` | merge patch, same response; `400` with the reason when invalid, `409` when the revision moved |
| `DELETE …/web` body `{expected_revision}` | reset the overlay |

A caller who cannot manage the agent gets `404` (reading `welcome` is the exception, see its section). These routes, and the pictures' routes below, are open to every
signed-in manager of the agent, not only administrators (the Chat designer page); guests and test sign-ins are
refused, and the model documents `model_levels` and `model_backup` answer `404` to everyone but an administrator.
`effective` is `{components: {<name>:
{common, desktop, mobile, widget}}, styles}` — for each component and layer, the values its
keys resolve to — and `inherited` is the same without the agent's overlay, so an editor shows
the app's value beside the agent's. The tool `manage_agent_chat_config` takes `document:
"web"` and the same actions.

### Serving the resolved file

`GET /config/web/chat/<file>?agent=<id>&profile=<desktop|mobile|widget>` returns the flat
document for that mount, merged app `common` → app profile → the agent's `common` → the
agent's profile for the components the file owns (without `_instructions`, `version` or
`components`). When the agent defines `styles`, the document carries them under `styles` to be
laid over the shared recipes.

- Without `agent` and `profile` the raw file is served exactly as before.
- `profile` alone resolves the app's own values. `agent` without `profile`, or an unknown
  profile, is `400`; an unknown file is `404`.
- The agent's overlay applies only for a signed-in caller admitted to that agent (the
  session-creation authority). Anyone else — signed out, an expired sign-in, a widget
  bearer, an unknown agent — gets the app's values, never an error.
- `ETag` hashes every app base file, the file name, the profile and the agent's `web`
  revision; the response is `private, no-cache`, and a repeat with `If-None-Match` is `304`.
  Editing either an app file or the agent's overlay therefore reaches open browsers.
- An overlay the current app files no longer accept is ignored at read time and the app's
  values are served.

## Changing the look: settings, looks and the composer

The Configuration Controller can change this appearance in conversation. `find_setting` reads the
catalog's descriptors, so the keys an agent may change are declared once, in
`config/web/chat-ui.settings.json` (owner `agent_web_overlay` in
`config/configuration/settings-catalog.json`); `change_agent_setting` saves through the same
overlay save (fence, validator, contrast warnings) as the API and the editor.

- A descriptor names `pointer` in the resolved view (`/components/<component>/{layer}/...`) and
  `overlay_pointer` in the agent's sparse overlay (`/<component>/{layer}/...`). The save nests a
  merge patch along `overlay_pointer`, so `null` deletes just that key and the app's value applies.
- The `layer` parameter (`common`, `desktop`, `mobile`, `widget`) is read from the request the way
  `surface` is for `config/chat/chat-preferences.json` ("on my phone" → `mobile`, otherwise `common`).
- `type: "colour"` accepts a tone name (`page`, `elev`, `tint`, `tint_2`, `tint_strong`, `accent`,
  `accent_soft`, `danger`), a `{light, dark}` pair, or nothing painted. One named colour is not a
  value: the matcher asks for a light and a dark colour rather than guessing one. A pair side may
  also be a common colour name (`pink`, `violet`, `navy`, …): `config/web/colour-names.json`
  turns it into hex before the validator sees it, so the overlay still holds only tones and
  literal colours.
- `enum_from: "styles"` marks a style dropdown: the catalog's enum holds the shared recipes
  (`config/web/styles.json`) and the request may also name one of the agent's own `styles`.
- `whole_document: true` marks a setting with no pointer of its own. `web.look` is one: its value
  is a preset id from `config/web/looks.json` (or `default`), and the save is one merge patch of
  that preset over the agent's overlay, or a delete of every key for `default`.

Whole looks live in `config/web/looks.json` (a live data file). Each entry is `{id, label,
description, examples, patch}`, where `patch` has the shape of an agent overlay: an optional
`styles` block plus components and layers, built from tones and `{light, dark}` pairs only. The
presets are validated against the real app files when the configuration catalog loads (unit
tests in `crates/modules/webapp/src/web_config_tests.rs`: every preset passes the same validator
an agent does and warns on no contrast in either theme), and each save is validated again. The
editor shows the preset whose whole patch the overlay contains, otherwise `custom` (some
overrides) or `default` (none).

The rows are drawn from `GET /api/v3/config/settings?page=agent:<id>`: Identity → Chat
configurator lists the whole-look row, then the appearance rows and the chat behaviour rows for the
chosen surface, and holds every edit in its draft (next section but one); the All Settings pages draw a `colour` row (a tone dropdown or a light and dark pair) and the
whole-look dropdown. A saved value answers with `warnings` (contrast) and the `effective` value;
the chat repaints by itself: the session stream (section "Live look updates") sends
`config_updated` within about three seconds.

## Grouped appearance

`chat-shell.json` owns an `appearance` component (key `appearance`): one look for the whole chat in
five fixed groups, applied by `web/components/appearance/chat-look.js` after the shell's `theme`.
Every key defaults to `null`, and a null key writes nothing, so the app's own look stays until a key
is set (the app defaults are today's tokens).

| Part | Keys |
| --- | --- |
| `theme` | `base`, `accent` (colour or `{light, dark}`), `border_shift` (0–0.3, default 0.08 when a fill is set), `shape` (`radius_px`, `elevation` 0–4, `blur_px`, `saturate`, `fill_alpha`, `border` none/hairline/line/strong, `border_width_px` 0–16, `border_tone` derived/ink/colour, `inner_scale` 0–1), `font` (`family` from the font list, `size_px` 8–40), `states` (`hover.shift`, `pressed.shift`, `active.accent_mix`) |
| `composer` | the composer bar |
| `composer_controls` | every button inside the composer; `send` {`color`, `ink`} |
| `misc` | everything else: header and footer frames, chips band, popovers and the chat-options panels, action and notification panels, chip popups, dialogs, drawer, transcript cards |
| `messages.agent`, `messages.user` | the bubbles |

Each group takes `tone.shift` (−0.3–0.3), `color`, `ink`, `shape` and `font`.

- **Panels.** Once `theme.base` (or `misc.color`) is set, the panels the chat opens take the
  `misc` paint: floating pop-ups (`.popover`, chip menus, the session dropdown, confirm panels) get
  the fill, ink, a `border_width_px` border in the border colour (`shape.border_tone`: `derived`,
  the default, shades the fill by `border_shift`; `ink` uses the panel's text colour, black or white;
  or a colour / `{light, dark}` pair), the `misc` radius and the pop-up
  shadow; sheets on a screen edge (the session shelf, full message view, the Share, Request help and People panels) get the fill,
  ink and a line on their open side, no shadow. Without its own `tone.shift`, `misc` is one small
  step (0.04) from the base. The pop-up shadow is `misc.shadows` (a surface shadow list) when set,
  else the chat card's outer shadows (`frame` surface) at 0.6 of their offset, blur and spread
  (rings keep their size), else the `elevation` preset. Inside a painted panel the app tokens
  (`--bg-*`, `--fg-*`, `--border*`, `--accent-soft`) are redefined from the panel fill and ink, so
  rows, hover and selected states, separators and secondary text follow the theme. Cards in the
  transcript and above the message box take the text tokens (`--fg-*`) the same way. With a
  `misc`/`theme` colour the chat itself (header buttons, rows, hover and pressed states) also gets
  `--bg-tint`, `--bg-tint-2` and `--bg-tint-strong` as steps (6, 10, 16 %) from that fill toward the
  ink, so hover shades follow the colour in both themes; an unthemed chat keeps the app grey.

- **Colour.** A group's colour is its own `color`, else `theme.base`, else the page, moved by
  `tone.shift` in OKLCH lightness in the *raised* direction: lighter in the dark theme, darker in
  the light one, so one number reads as "stands off the page" in both. Borders are the fill moved a
  further `border_shift`. `auto` ink (the default once a fill is set) is computed in CSS from the
  painted colour: black on light fills, white on dark ones.
- **Shape.** `misc` takes `theme.shape` with its own `shape` laid over. Inside a panel, rows,
  buttons and inputs read `--ap-radius-inner`: concentric (outer radius less 8px) by default, or
  outer × `inner_scale`. The session shelf's swipe frame clips at its row's radius, so a template's
  small inner radius never cuts a row's border corners, and the shelf's popover rows and swipe
  buttons follow the inner radius too. A null radius on the composer, its controls and bubbles stays a pill
  (half the height of one line, or of the controls inside), never the panel radius.
- **Layers.** Outside `common` only `shape` keys may change: colours and fonts are the same in every
  layout for an agent.
- **Meaning colours** (danger, success, warning) are not configurable. On a coloured panel the danger
  red keeps its hue and turns lighter or darker with the panel, so a delete button stays readable.
- **Panels outside the chat.** A panel on `<body>` (popover, dialog, chip popup, dropdown list, help
  bubble) takes the look of what opened it: its opener calls `wearLook(panel, opener, kind)`
  (`web/components/appearance/panel-look.js`), which copies the chat's `--ap-*` values and its scope
  attribute when the opener is inside a chat, or inside a panel that already wears a chat's look, and
  leaves the app's look otherwise. `kind` (`data-panel`) says how it is painted: `popup` (colour,
  border, corners, shadow), `sheet` (colour and one line on its open side), `small` (colour only).
  The shared popover, dialog, dropdown and help bubble call it themselves; a dialog needs its `from`
  option, the button or panel that asks. Panels already open follow a changed look or theme.
  `#app-notifications` takes a mounted chat's look whenever it is applied, never that of a sample on
  the Components page. Tests: `web/components/appearance/chat-look.browser.test.mjs`;
  `web/components/appearance/panel-look.test.mjs` refuses a chat or shared file that puts a panel on
  `<body>` without saying whose look it takes.
- **How it paints.** The resolver writes `--ap-misc-{fill,border,shadow,backdrop,radius,ink}`,
  `--ap-radius-inner`, `--ap-composer-radius`, `--ap-{composer,controls,send,agent,user}-{fill,ink}`,
  `--accent` and `--font-sans` on the chat host, and one `<style id="ap-look-…">` scoped by
  `data-ap-look` for group colours, radii, elevation, font sizes and the states. The panel
  stylesheets read the `--ap-misc-*` values with today's value as fallback.
- **Validation** (`check_appearance` in `crates/modules/webapp/src/web_config.rs`): unknown groups and
  keys are refused, numbers are range-checked, colours use the exact colour grammar (a single literal
  needs a `{light, dark}` pair), fonts come from the font list. The font list (`config/web/fonts.json`, stacks in `web/components/appearance/fonts.js`, server `FONT_KEYS`) has system, inter, serif, rounded and mono plus the landing page faces fraunces, dm-serif-display, instrument-serif, dm-sans, lexend, nunito, space-grotesk, archivo, bricolage-grotesque, ibm-plex-sans, ibm-plex-mono, libre-baskerville and courier-prime; a chat links `web/vendor/fonts/display.css` the first time its look names one of those.

Settings rows: `web.appearance.*` in `config/web/chat-ui.settings.json` (base, accent, border
shift, panel radius/elevation/blur/alpha, inner scale, font, font size, hover shift, active accent,
and a `_shift` and `_color` row per group); shape rows take any layer, the rest `common` only.
Whole looks `soft_panels` and `ocean` in `config/web/looks.json` are written in this shape.

The Chat configurator page edits these groups through their setting rows (section "The Chat
configurator page").

## Lists and Markdown formatting

Every plain-text Markdown field in the app formats lists while typing, shows the centered-dot bullet and stores Markdown. The rules live in `web/chat/core/composer-lists.js` (pure over the text and caret offsets) and the shared textarea binding in `web/chat/composer/composer-lists.js`.

- **Triggers.** At the start of a line, after optional indentation, typing `- `, `* `, `+ `, `• ` or `1. ` / `1) ` turns the marker into the canonical form: a bullet becomes `• ` (U+2022 and a space) and an ordered marker becomes `N. `. Only trusted typing and keys are reformatted: paste, drop and IME composition are never rewritten, and a marker that arrives by paste keeps its own form (editing that line continues with the marker it has). Thematic breaks (`---`, `***`, `___`) and fenced code blocks are not list items.
- **Enter and exit.** Enter on a list item at or after its content starts a new item with the same marker (the same bullet, or the next number with the same delimiter); Enter on an empty item removes its marker and leaves an empty plain line. A caret inside the marker or a selection falls through to the browser's default. Shift+Enter is a soft line break. Ctrl/Cmd+Enter still sends in the composer.
- **Backspace.** Backspace right after an item's marker and spaces removes the marker and keeps the indentation and text. There is no Tab indentation, no item merging and no automatic renumbering.
- **Display and storage.** The composer, the wiki article editor and the rich-text-editor fields show and continue `• `; saving or sending converts bullet lines back to `- ` (copying a sent message copies `- `, and undoing a message returns its `- ` bullet lines to the composer as `• `). The wiki editor and rich-text fields also convert existing `- `, `*` and `+` bullet lines to `• ` on load and store `- ` on save; read-only rich-text fields show `• `. Fenced code blocks stay as written everywhere. The wiki's server-side Markdown renderer is unchanged.
- **`controls.input.list_enter`.** Per layer (`common`, `desktop`, `mobile`, `widget`), `"list"` (default) makes unmodified Enter continue or exit a list item even where `enter_behavior` sends; `"send"` leaves Enter to `enter_behavior` and continues lists on the newline keys (Shift+Enter, Enter in newline mode or on touch devices, virtual-keyboard newlines). Ctrl/Cmd+Enter always sends. The Chat designer's Ask box forces `"send"`. `list_enter` is a validated word in `check_text` and has a `web.controls.list_enter` descriptor in `config/web/chat-ui.settings.json` and value words in `config/inference/value-words.json`.
- **Rendered lists.** One stylesheet, `web/shared-assets/shared/css/markdown.css`, gives every rendered Markdown surface the same lists: a centered-dot bullet (`disc`), the same hanging indent (`1.4em`) and decimal numbers for ordered lists. It is loaded by chat bubbles (`web/chat/messages/messages.js`), the mini transcript (`web/chat/elements/index.js`), the admin Markdown preview (`web/admin/pages/file-manager/page.js`), wiki articles (`web/pages/wiki/page.js`) and the embedded wiki reader (`web/embed/embed.html`).
- **User messages.** Both the agent's and the user's bubbles render Markdown (sanitized, with code-block Copy buttons and fitted tables). Agent replies use the full Markdown pipeline including maths typesetting; user messages render plain GFM with line breaks (`marked` with `gfm` and `breaks`, no maths extensions) and no maths typesetting. Long user bubbles still fold with "See more": block Markdown content folds by height (`--user-clamp-lines` × the bubble's line height) instead of line clamping.

## Welcome and starter questions

An agent's managers write a welcome (up to 500 characters, line breaks allowed) and up to four
starter questions (up to 120 characters each, one line) on the agent's Identity page, section
Welcome, or with `manage_agent_chat_config` `document: "welcome"`. It is the per-agent document
kind `welcome` in the same revision-fenced store as `web` (`agent:<id>:ui_config:welcome`,
validated by `validate_welcome` in `crates/modules/chat/src/agent_config.rs`): only the keys
`text` and `starters`, no control characters.

- `GET /api/v3/agents/{id}/chat-config/welcome` answers a manager the editor view (with
  `welcome`, the trimmed `{text, starters}` or `null`) and anyone else admitted to the agent only
  `{agent_id, welcome}`; `PATCH`/`DELETE` need a manager, as for the other documents.
- The public widget descriptor (`GET /api/v3/embed/{id}/descriptor`) carries `welcome` only while
  the agent's website widget is enabled, otherwise `null`: public by design, like trigger rules.
- `web/chat/messages/welcome.js` draws it at the top of an empty transcript as a card, with
  `textContent` (no Markdown, no HTML, links not clickable), the text clamped to four lines with
  More. CSS hides it once the transcript has a row or shows a status line (Opening…, a chat that could not
  open); the guest line and the reason a new chat could not start show below it. It is never a message
  row, never saved and never sent to the model.
- A starter tap types the question into the message box and presses Send, so it takes the typed
  message's path: no guest or chat exists before it, and guest creation and rate limits apply.
- The website widget draws the text as soon as it opens, before the visitor has a guest account or a chat.
- In the website chat the starters join the suggestion row above the message box (first, while
  the chat is empty); page suggestions with the same text are not repeated, and a phone shows at
  most four chips in that row.

## Chips above the composer

`chat-footer.json` owns a `chips` component (`components.chips: ["chips"]`): `chips.surface`
paints the progress note's activity bar (`.chat-progress`) and the suggestion chips
(`.composer-suggestions`), placed by the `run-activity` or `progress` control in a stage's rows or
bands (`docs/live-activity.md`), read from the mount's resolved footer by
`web/chat/session/progress.js` and applied to buttons that arrive later too. Approval cards and
server notices sit in the composer's notices strip (`.chat-footer-notices`, kept across composer
rebuilds) and hide the above band while shown; staged files sit inside the composer bar. With no surface the
chips keep their own look; an agent sets it in its overlay as
`{"chips": {"common": {"chips": {"surface": {…}}}}}`.

## The control popover panel and the chat configurator

`web/components/control-popover-panel/` is the shell a control's popover view is built in: a
pinned head, a scrolling body and a pinned footer inside the popover's height cap, plus the
surface levers (recipe, fill, fill alpha, blur, saturate, border, elevation, highlight) and a
footer action row (an optional checkbox line above Reset and Save). Choice levers (recipe, fill, border,
elevation, highlight) are the app's own dropdown (`config-controls` `createSelect`, the one
setting rows use): its list floats on the page, so a popover's scroll never clips it, and the
popover treats a press in that list as inside (it stays open; Escape closes only the list). The Context view of Chat
options and the Components page's surface playground use it; other control panels may move
onto it as they are touched.

### Session sections and the Sessions switcher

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

### The Chat configurator page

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

### The Chat designer page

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

## Live look updates

An open chat repaints itself when its look changes, without a reload and without polling:

- **Version.** `webagent_chat::agent_config::look_version(app_digest, web_revision)` is twelve hex
  characters over the app's chat-file digest and the agent's committed `web` revision. It is
  computed, never stored: equal inputs give the same token, either change gives a new one.
- **Push.** The stream's existing three-second metadata wake-up compares that token with the one
  last sent on the stream. It costs a `stat` of `runtime/control/look/<agent>` (written by
  `chat_config::save` after a committed overlay change, on either process) and a stat-cached app
  digest; no query, no timer, no new connection. A difference sends one ephemeral SSE frame
  `event: config_updated` with `{"look_version", "scope": "agent"|"app"}` — no config content and
  no other agent's id. The frame is not persisted or replayed.
- **Catch-up.** The session snapshot carries `look_version` (and `live_update`), so a client that
  missed a frame, or was reconnecting, adopts the version from `recover()`. Save responses of the
  overlay route and the composer carry `look_version` too, so the tab that saved does not refetch
  what it wrote.
- **Repaint.** `web/chat/chat.js` ignores an equal version, defers while the tab is hidden or a
  draft is typed (the existing focus check repaints then), and otherwise waits a random part of
  `live_update.jitter_ms` before the same revalidation the focus check uses. The jitter keeps a
  whole user base from requesting the same files at once; a failed refetch keeps the current look.
- **Setting.** `chat_common.live_update` in `config/chat/chat-preferences.json`
  (`enabled` default true, `jitter_ms` default 5000, bounded 0–30000) is described in
  `config/chat/chat-preferences.settings.json`. `enabled: false` stops the server sending the frame and the
  client acting on it; mount and focus revalidation still run.
- **Embedded widget visitors** keep mount and focus revalidation: their iframe has no session
  stream to push on.

## Resolution and swapping between agents

- **Cache key:** `(agent, profile, app base revision, agent config revision)` — never a single
  global config, and a change to the app's own files invalidates every agent's entry.
- **Mount identity:** `(agent, profile)`. `mountChat` currently refuses to re-mount a host it
  has already filled, so this is the piece that must change for switching agents.
- **Structural hash:** over `style`, rows and control ids. Equal → repaint; different → remount.
- **Same agent, new session:** nothing to do — only messages change.
- **Different agent:** load that agent's merged config, then repaint or remount by that hash.
- **Retention:** keep the last few resolved configs so toggling between two agents needs no
  reload.

Which agent loads at startup — last visited, or a configured default — belongs to the app and
session layer, not here. The two constraints it places on this layer: the agent must be known
before the first mount (so the first paint is not the wrong agent's), and replacement must be
cheap and flicker-free.

## One control registry

`web/chat/controls/registry.js` is the only id → module map: `createControl(id, settings)` loads the control's module and returns its element (or nothing when the config switches it off or the id is unknown), and `loadControl(id)` returns the module itself for callers that need something other than `create`, such as a panel row (`panelItem`). The composer and the header both resolve their config ids through it, so a control is written once and a surface can place it by id in its config.

The window controls `window-grip`, `window-minimize`, `window-close` and `window-dock` (`controls/window/window.js`) put the corner window's buttons in the chat header. Each sends a bubbling `chat:window` event that the window (`chat/widget/window.js`) acts on; a website's embed forwards it to its loader as the `window` event, and inside an embed the grip is dragged by the website's own page: the embed reports the grip buttons' places as a `zones` window event and the window lays invisible drag areas over them (`.wa-chat-drag-zone`), so the drag never goes through messages from the moving frame (none while the frame is grown for a panel). In the app's own corner chat the grip's events reach the window directly. They show only inside a corner window (`.wa-chat-window`, or an embed document marked `data-chat-window`). The window has no bar of its own: right-click (or long-press) anywhere in the chat header opens the session menu, which inside a corner window starts with Move window (the window lays a sheet over the whole page on its own side, so even inside an embed the pointer is read there, and follows the pointer or arrow keys until a click, Enter or Escape; a drag or a move draws once per frame and saves the position when it ends), Minimize and Close, plus Dock chat in the app's own corner chat; with no session open yet the menu shows only those rows.

The header's own look comes from `chat-header.json` keys an agent may override (`header` lists `controls`, `rows`, `band`, `divider`, `title`, `buttons`): `band.surface` paints the whole header and `band.gap_px` spaces its rows; `divider.surface` draws the line under it from its border settings, set in by `divider.inset_px`; `title` sets font (a font-list key), weight, size, letter spacing, uppercase and alignment of the agent name and session title; `buttons.style` (plain, chip, outline, with `radius_px`) replaces every header control's surface when set. `controls.default` (or a named control) sets the box every placed button sits in: `size_px`/`size_px_coarse` for the visible circle, `space_px`/`space_px_coarse` for the room around it and `hit_px`/`hit_px_coarse` for the smallest touch target. On the phone that spacing is 11 px on touch and 16 px on a fine pointer, which puts the round sidebar button and the session title 33 px from the card's corner centre so their pill corners are concentric with the card's 33 px clipped corners; the transcript's mobile `padding_top_px` (72) clears the resulting 66 px row. The text controls `agent-name` (with `subtitle` and `dot`) and `agent-avatar` (`corners`, `size_px`) show the mounted agent and are never painted as buttons; `agent-avatar` alone takes a `surface` (fill, ink, `radius_px`) that replaces the agent's own colour. `session-button` is a compact three-line button that opens the session shelf, for headers without the session title (its old id `session-shelf` still resolves to it). `share`, `request-help` and `people` open the panels for sharing the chat, asking the agent's staff for help and seeing who is in it; below 420 px of width `request-help` shows only its icon; they take no space while hidden, in a website's chat too ([shared-conversations.md](shared-conversations.md)). Presets (Full, Simple, Branded, Bare) are overlay examples, not keys.

The composer (`chat-footer.json`, component `composer`) has three stages an agent may set: `primary` (required in the base; the layout once the text needs a second line, and the fallback for a missing stage), `idle` (empty and unfocused) and `compact` (in use while the text fits one line at the compact field's width; it returns from primary with 8 px to spare). Each stage has the bar's numbered `rows` and optional zones outside the bar: `left` / `right` side columns (numbered rows of ids, `align` top/middle/bottom, `fold`: on a screen narrower than 600 px they join the bar's last row) and `above` / `below` bands (numbered rows of `controls` with `wrap` wrap/scroll and `align` start/center/end), each with a `surface`. A row above the bar with `align` start or end moves the suggestion chips and the progress note to that side; with start the message box is as wide as the messages (`content_max_width`), so chips, box and replies share one left edge, and a docked box always spans the card. The server checks stages in `check_stage`; base stages set `rows_may_drop`, and the client puts the field and Send back if a stage loses them. `controls.chat-options` takes `icon` (`avatar` or an icon name such as `plus`), `context_ring` (default true) and `phone_surface` (`shelf`, the default: in the mobile profile the panel is a bottom sheet over the chat, with every row's view and each session-details section shown in place under Back; or `popover`, the desktop popover there too). The bar's look: `bar_shape` (pill default, box, docked, line), `divider` (`surface` border settings and `inset_px`, a line on the bar's top edge, stacked with the bar so no gap shows between them) and `buttons` (`style` plain/chip/outline/solid, `radius_px`) for footer buttons without their own surface. Any button may show a word instead of its icon (`controls.<id>.content` "text" and `text`); `controls.send.icon` is triangle or plane and `controls.stop.icon` square or octagon (outlined). `controls.input` takes `field_style` (plain, filled with its surface, underline), `font`, `placeholder_tone` (`{light, dark}` CSS colours for the placeholder text) and `list_enter` (`list` default, or `send`; see "Lists and Markdown formatting"); `chips` takes `font` and `weight` beside its `surface`.

## Built-in fallbacks

Config absence must never remove a surface.

| Situation | Behaviour |
| --- | --- |
| styles file unreachable | the component paints from its own keys only |
| unknown style name | contributes nothing; the element paints from its own keys |
| no `fill` | no background is painted |
| no `ink` | inherits the enclosing ink; at the root, the page text colour |
| no height, radius or padding | the component default applies, never a hardcoded config number |
| missing config or fetch failure | the mount continues, one log line, token styling stays |

## Performance

Resolving a surface happens once per mount, never per message: one small JSON fetch, one
in-memory merge, a handful of custom-property writes. Adding keys costs bytes, not requests.
The one real cost is `backdrop-filter`, which re-composites every frame content moves behind
it — so blur is limited to the composer and header by default and never used on bubbles.

## Implementation status

The per-agent documents an owner or operator saves are `chat`, `web`, `welcome`, `controls` and
`model_levels` (owner only), all at `/api/v3/agents/{id}/chat-config/{document}`.

Released: the resolver and its schema, `config/web/styles.json`, the composer bar, its
controls, both bubble sides, and the chat panel frame on both mounts — the desktop column and
the phone page (all read their paint from config; token styles previously hardcoded in
component CSS are gone). The chat mount also records `(profile, agent)` and replaces itself
when either changes.

Built (server side): the `web` overlay document kind and its validation, the keyed merge,
the component registry (`components` blocks in `config/web/chat/*.json` and the new
`chat-widget.json`), the resolved serving route with ETag and 304, the management API and
the `manage_agent_chat_config` tool. The code is `crates/modules/webapp/src/web_config.rs`
(pure), `crates/modules/chat` (storage and fence) and `src/api/optional_auth.rs` (optional
sign-in for the public route).

Known gaps in the released browser layer (to confirm in the browser check before changing code):

- `auto` ink reads the fill alone, ignoring `fill_alpha` and what is behind it
  (`luminanceOf` in `web/components/appearance/appearance.js` drops the alpha channel);
- the colour parser accepts any value that starts with `rgb(`/`hsl(`; the server now refuses
  anything else in an agent overlay, but the browser parser should match;
Built (browser): `web/components/chat-config/chat-config.js` is the one reader. It fetches the
resolved file with `agent` and `profile` (`cache: 'no-cache'`, so the ETag turns an unchanged file
into a 304), keeps the last eight (profile, agent) pairs in memory, and falls back to the caller's
built-in layout (never to nothing) when a fetch fails. `mountChat` revalidates on mount, on an
agent swap and when the tab is shown again (no polling), and paints the frame from the shell's
`surface` block; the footer, header and message files are read with the agent, the scroll and session
files (no agent-overridable component) without one. The embed descriptor returns
`{agent, config, widget, web_chat}` with each file resolved for the `widget` profile (no
`chat_common`), the iframe mounts that profile and reads the files from the descriptor, and a
`{light, dark}` pair in `window` or `launcher` follows the visitor's theme. A null in
`chat-widget.json` is unset.

The mount repaints a changed look by mounting again for the same session, not by the structural
hash below: a mount whose rows, controls or styles are unchanged is not told apart from one that
changed. A draft being typed postpones that remount until the next time the tab is shown.

Appearance variables (grouped redesign, in progress): chat stylesheets outside the
`[data-surface]` path read their panel paint from `--ap-misc-fill`, `--ap-misc-border`,
`--ap-misc-shadow`, `--ap-misc-backdrop`, `--ap-misc-radius`, `--ap-radius-inner` and
`--ap-composer-radius`, each with today's value as the fallback. Nothing sets them yet, so the
look is unchanged; the grouped `appearance.json` resolver will set them per group. Done so far:
composer, header, chips band, transcript cards and notices (task 1a); the popover shell, chat
options and its panels, action and notification panels, chip popups, session menu, drawer,
sharing and confirm dialogs (task 1b). The widget window keeps its own `chat-widget.json` paint.

Not built:

- the free-form editor on the agent's page: one row per component with the inherited value beside
  each key, and raw editing of the web overlay (Advanced there edits `chat.json` only);
- the structural hash that chooses repaint over remount;
- decoration keys beyond `backdrop` and `image`: `gradient`, `border.inner`.

The browser loader has node tests (`chat-config.test.mjs`) and a Chromium fixture at phone and desktop
size (`web/chat/chat-config.browser.test.mjs`); the server side is covered by unit tests and a live API
check.
