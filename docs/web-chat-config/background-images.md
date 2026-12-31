---
title: "Background images"
status: living (surface layer released)
summary: "Background images, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, crates/modules/webapp/src/chat_images.rs
---

# Background images

Part of [Web chat appearance and configuration](../web-chat-config.md).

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
its own that takes only the keys a website button paints; see [Chat widget](../chat-widget.md), "The button's look".

`auto` ink reads the fill, not the picture, so a surface with an image behind text should name its
`ink` or lower `opacity`. The save response warns once for each part that shows an image, because its
contrast cannot be measured.

**Links.** A look stores a link, never the picture. Two forms are accepted, and nothing else, so a
value can neither load another site nor add CSS (`link_ok` in
`crates/modules/webapp/src/chat_images.rs`; the browser checks the same pattern before painting):

- `/chat-images/<agent>/<id>.<ext>`: a picture kept with an agent;
- `/web/chat-images/<name>.<ext>`: a file shipped with the app in `web/chat-images/`, for the app's own
  files (`button-*.svg`, the pictures of the chat style templates' website buttons).

**The avatar picture.** The picture button on the Dashboard's profile card sets one of the agent's pictures as its avatar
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
