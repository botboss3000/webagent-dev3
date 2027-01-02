---
title: "Per-agent overrides (built, server side)"
status: living (surface layer released)
summary: "Per-agent overrides (built, server side), a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*
---

# Per-agent overrides (built, server side)

Part of [Web chat appearance and configuration](../web-chat-config.md).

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
| `chat-sessions.json` | `sessions` (`menu`, `swipe`, `views`) |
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

## Validation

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

## Storage, management and the tool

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

## Serving the resolved file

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
