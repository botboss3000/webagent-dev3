---
title: "The one idea"
status: living (surface layer released)
summary: "The one idea, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, web/components/appearance/appearance.js
---

# The one idea

Part of [Web chat appearance and configuration](../web-chat-config.md).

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

`image` paints a picture over the fill, on any surface; see [Background images](../web-chat-config.md#background-images).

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
The shelf also comes from the bottom edge (`side: 'bottom'`), which the chat's own
options and the Chat designer's phone sheet use. Its look and handle (`.shelf-grip`) are the shelf's: round at the top, a soft
shadow and no border; the edge-swipe helper only follows sideways swipes, so a bottom shelf's caller handles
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
(the Chat designer's chat card and widget window options; overlay keys `frame.<layer>.surface.*` and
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
