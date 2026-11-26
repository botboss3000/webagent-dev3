# Web chat appearance and configuration

How the `web/` chat surface is styled and configured: one surface schema, shared style
recipes, colour declared per component, and per-agent overrides. The machine-readable
version of this design lives in [`web-chat-config.json`](./web-chat-config.json); this
page explains it and says what is built and what is not.

Status: the surface layer is implemented and released. Per-agent overrides are specified
but not built. See [Implementation status](#implementation-status).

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
  "ink": "auto",
  "border": null,
  "elevation": null,
  "backdrop": { "blur_px": null, "saturate": null },
  "radius_px": null,
  "padding_px": null,
  "height_px": null
}
```

## Colour never lives in a style

A **style** describes how a surface is built: its outline, depth, blur and corner radius.
A **colour** is declared by the component, in its own file, next to the layout it belongs
to. That split is deliberate — if a recipe carried colour, editing a shared style would
silently repaint every agent that referenced it.

The shared recipes live in `config/web/chat/chat-appearance.json`:

| Style | Structure |
| --- | --- |
| `plain` | nothing: no border, no shadow, no blur, no radius |
| `panel` | elevation 1 — a card floating above the backdrop |
| `glass` | a line border plus `blur(14px)` backdrop |
| `chip` | pill radius, no border, no shadow |

## How a colour reaches an element

Three levels, and configuration only ever touches the first:

1. **Tone** — the config names a tone (`elev`, `tint`, `accent`, `danger`, `page`, …), a
   hex, an `rgb()`/`hsl()` literal, or a `{ "light": …, "dark": … }` pair.
2. **Token** — `web/shell/tokens.css` says what each tone means, once per theme. `tint` is
   `#e8e8e8` in light and `#2a2a2a` in dark.
3. **Declaration** — the resolver writes a CSS custom property on the element, and one
   shared rule paints from it.

So naming a tone is the normal path, and it works in both themes for free. A hex is allowed
for deliberate brand colour; a `{light, dark}` pair is the right way to say "near-black
surface" and get a near-white one in light mode. Anything reusable should become a named
tone in `chat-appearance.json`'s `tones` block rather than repeated as a hex.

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
It stays correct if the fill is changed later. `ink` also accepts `inherit` (take the
enclosing surface's ink), `theme` (`--fg-1`, the page's own text colour), or any tone or hex.

## Ink is inherited, not repeated

CSS custom properties inherit, so one `ink` on the composer covers every child: the field,
the buttons, the placeholder. A control that needs different text says so on itself — the
send button on an accent fill declares its own `auto` — and nothing else repeats a colour.

## Merge rules

| Rule | Meaning |
| --- | --- |
| objects merge | a profile overlay changes only the keys it names |
| arrays replace | a list of rows or controls is replaced whole |
| `null` | paint nothing for that key — a real value, not "unset" |
| omitted key | inherit from the style, then the component default |
| delete to inherit | an override stops overriding a key by not mentioning it |

Order: app base → profile (`desktop` / `mobile` / `widget`) → agent overlay.

## Per-agent overrides (specified, not built)

An agent may ship one override document, keyed by file path, with an optional `styles`
block so a custom look can be defined once and referenced by several components:

```json
{
  "styles": {
    "agent_glass": { "border": "line", "backdrop": { "blur_px": 18 }, "radius_px": 14 }
  },
  "web/chat/chat-footer.json": {
    "common": { "surface": { "style": "agent_glass", "fill": "#2563eb", "ink": "auto" } }
  }
}
```

One document, not one column per file: it gives a single revision fence and one atomic save,
it allows cross-file validation (a bubble naming a style the same document defines), and it
stays readable on a phone. In the agents table the cell is a summary — files overridden and
override count — and opening it uses the shared settings register, one row per JSON file,
showing the inherited value beside each key so an author can see what they are departing
from.

Validation: unknown style or tone names and malformed hex are rejected; a fill/ink pair with
poor contrast is warned rather than blocked; an unknown control id is dropped with one log
line rather than thrown; the save returns the resolved document.

### Storage: the existing per-agent store, schema deferred to the port

Decided: the overlay lives in the **existing revision-fenced per-agent config store**, as one
document per agent, rather than a new table. That inherits ownership and authorization
checks, atomic save and conflict detection, and keeps one answer to "what is this agent's
configuration".

Deferred to the `ui/` → `web/` port: the **document schema**. Today that store describes the
current `ui/` chat configuration — `chat.json` and the session-dropdown overlay — and a
`web/` appearance overlay is a different shape: file-path keys plus a `styles` block. Writing
that shape into the live store now would add a schema the port is about to replace, so the
overlay document kind, its serve-time merge and its validation land with the port:

1. a `web` document kind beside the existing ones, validated against this page's schema;
2. `GET /config/web/chat/<file>?agent=<id>` merging base → profile → agent, with `ETag` from
   the agent's config revision;
3. the editor on the agent's Config tab, one row per JSON file, inherited value beside each
   key.

Until then the appearance layer resolves from the app files alone, and an agent's overrides
simply do not apply — which is the current, honest behaviour.

## Resolution and swapping between agents

- **Cache key:** `(agent, profile, config revision)` — never a single global config.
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

Released: the resolver and its schema, `chat-appearance.json`, the composer bar, its
controls, both bubble sides, and the chat panel frame on both mounts — the desktop column and
the phone page (all read their paint from config; token styles previously hardcoded in
component CSS are gone). The chat mount also records `(profile, agent)` and replaces itself
when either changes.

Not built:

- per-agent overrides: storage, the serve-time merge and the editor — deferred to the port,
  see [Storage](#storage-the-existing-per-agent-store-schema-deferred-to-the-port);
- agent-keyed caches and the structural hash that chooses repaint over remount; the mount
  identity itself now exists, so replacing a surface for a different agent is possible;
- decoration keys beyond `backdrop`: `gradient`, `border.inner`, `texture`.

Nothing in this document has been verified in a browser yet; the evidence so far is the UI
fixtures and the code.
