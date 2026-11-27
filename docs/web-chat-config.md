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

## Merge rules

| Rule | Meaning |
| --- | --- |
| objects merge | a profile overlay changes only the keys it names |
| keyed lists merge by `id` | a list whose items carry an `id` (controls, commands) merges item by item: an overlay changes the items it names, removes one with `{ "id": …, "removed": true }`, and items the app adds later still appear |
| row lists replace | `active` and `idle` rows are layouts, so an overlay that names them replaces them whole; any control id missing from every row is appended to the last row, so a newly added app control is never silently hidden |
| other arrays replace | a list with no `id` is replaced whole |
| `null` | paint nothing for that key — a real value, not "unset" |
| omitted key | inherit from the style, then the component default |
| delete to inherit | an override stops overriding a key by not mentioning it |

Order: app base → profile (`desktop` / `mobile` / `widget`) → agent overlay.

`null` and "inherited" are two different states: `null` means "paint nothing" and is kept
through the merge, an omitted key means "take the value from the level below". An overlay
can only return a key to inherited by deleting it, so the editor must show the two
differently (an "inherited" label with the value it inherits, versus "none").

## Per-agent overrides (specified, not built)

An agent may ship one override document, keyed by **component name**, with an optional
`styles` block so a custom look can be defined once and referenced by several components:

```json
{
  "styles": {
    "agent_glass": { "border": "line", "backdrop": { "blur_px": 18 }, "radius_px": 14 }
  },
  "composer": {
    "common": { "surface": { "style": "agent_glass", "fill": { "light": "#2563eb", "dark": "#1c1c1c" }, "ink": "auto" } }
  }
}
```

Component names, not config file paths, so splitting or renaming a config file during the
port never orphans saved overrides. Each app config file declares the component names it
owns (`composer` and `controls` in `chat-footer.json`, `bubble.user` and `bubble.agent` in
`chat-messages.json`, `header` in `chat-header.json`, `frame` in `chat-shell.json`); the
serve-time merge maps a name to its file.

One document, not one column per file: it gives a single revision fence and one atomic save,
it allows cross-file validation (a bubble naming a style the same document defines), and it
stays readable on a phone. In the agents table the cell is a summary — files overridden and
override count — and opening it uses the shared settings register, one row per JSON file,
showing the inherited value beside each key so an author can see what they are departing
from.

Validation (agent owners need not be administrators, so every value is untrusted input):

- colour values are parsed exactly, never by prefix: a tone name, `#rgb`/`#rrggbb`/`#rrggbbaa`,
  or `rgb()`/`rgba()`/`hsl()`/`hsla()` with numeric arguments only. Anything else — `url(…)`,
  `var(…)`, `;`, `{`, `}`, comments, other functions — is rejected, so a value can never add
  CSS or load an outside resource;
- numbers are range-checked (`fill_alpha` 0–1, `elevation` 0–4, blur, radius, padding and
  height within fixed bounds);
- unknown style, tone or component names are rejected;
- in an agent overlay a single colour literal is allowed only as a `{ light, dark }` pair or
  a tone name, so it is chosen for both themes; contrast of every fill/ink pair is computed
  in **both** themes (and, for `fill_alpha` below 1, over the surface behind it) and a poor
  result in either is warned rather than blocked;
- an unknown control id is dropped with one log line rather than thrown;
- the save returns the resolved document.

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
2. `GET /config/web/chat/<file>?agent=<id>` merging base → profile → agent, with an `ETag`
   from both the app base revision (the `config/web/chat/` files) and the agent's config
   revision, so editing either reaches open browsers;
3. the editor on the agent's Config tab, one row per JSON file, inherited value beside each
   key.

Until then the appearance layer resolves from the app files alone, and an agent's overrides
simply do not apply — which is the current, honest behaviour.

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

Known gaps in the released layer (to confirm in the browser check before changing code):

- `auto` ink reads the fill alone, ignoring `fill_alpha` and what is behind it
  (`luminanceOf` in `web/components/appearance/appearance.js` drops the alpha channel);
- the colour parser accepts any value that starts with `rgb(`/`hsl(`; it must become the
  exact parser described under [Per-agent overrides](#per-agent-overrides-specified-not-built)
  before any agent can write values;
- `{ light, dark }` pairs are resolved once at paint time, so switching theme while the
  chat is open keeps the old theme's colour until the next repaint.

Not built:

- per-agent overrides: storage, the serve-time merge, the component-name mapping and the
  editor — deferred to the port,
  see [Storage](#storage-the-existing-per-agent-store-schema-deferred-to-the-port);
- id-keyed list merging: the merge currently replaces every array, and it exists as four
  separate copies (`web/chat/messages/messages.js`, `web/chat/composer/composer.js`,
  `web/chat/header/header.js`, `web/shell/shell.js`); the new rules belong in one shared
  merge that all four import;
- agent-keyed caches and the structural hash that chooses repaint over remount; the mount
  identity itself now exists, so replacing a surface for a different agent is possible;
- decoration keys beyond `backdrop`: `gradient`, `border.inner`, `texture`.

Nothing in this document has been verified in a browser yet; the evidence so far is the UI
fixtures and the code.
