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

Moved to its own page: [The one idea](web-chat-config/the-one-idea.md).

## Background images

Moved to its own page: [Background images](web-chat-config/background-images.md).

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
(see [Validation](web-chat-config/per-agent-overrides.md#validation)).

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

Moved to its own page: [Controls per member level](web-chat-config/controls-per-member-level.md).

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

Moved to its own page: [Per-agent overrides (built, server side)](web-chat-config/per-agent-overrides.md).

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

Moved to its own page: [Grouped appearance](web-chat-config/grouped-appearance.md).

## Lists and Markdown formatting

Every plain-text Markdown field in the app formats lists while typing, shows the centered-dot bullet and stores Markdown. The rules live in `web/chat/core/composer-lists.js` (pure over the text and caret offsets) and the shared textarea binding in `web/chat/composer/composer-lists.js`.

- **Triggers.** At the start of a line, after optional indentation, typing `- `, `* `, `+ `, `• ` or `1. ` / `1) ` turns the marker into the canonical form: a bullet becomes `• ` (U+2022 and a space) and an ordered marker becomes `N. `. The line formats as soon as the space is typed, before any next line is started. Only trusted typing and keys are reformatted: paste, drop and IME composition are never rewritten, and a marker that arrives by paste keeps its own form (editing that line continues with the marker it has). Thematic breaks (`---`, `***`, `___`) and fenced code blocks are not list items.
- **Enter and exit.** Every way of starting a new line on a list item at or after its content starts — Enter, Shift+Enter, a newline from the on-screen keyboard or newline mode — continues the list with the same marker (the same bullet, or the next number with the same delimiter); on an empty item it removes the marker and leaves an empty plain line. A caret inside the marker or a selection falls through to the browser's default, and Shift+Enter on a non-list line is a plain line break. A continuation scrolls the field so the new line stays visible. Ctrl/Cmd+Enter still sends in the composer.
- **Backspace.** Backspace right after an item's marker and spaces removes the marker and keeps the indentation and text. There is no Tab indentation, no item merging and no automatic renumbering.
- **Display and storage.** The composer, the wiki article editor and the rich-text-editor fields show and continue `• `; saving or sending converts bullet lines back to `- ` (copying a sent message copies `- `, and undoing a message returns its `- ` bullet lines to the composer as `• `). The wiki editor and rich-text fields also convert existing `- `, `*` and `+` bullet lines to `• ` on load and store `- ` on save; read-only rich-text fields show `• `. Fenced code blocks stay as written everywhere. The wiki's server-side Markdown renderer is unchanged.
- **`controls.input.list_enter`.** Per layer (`common`, `desktop`, `mobile`, `widget`), `"list"` (default) makes unmodified Enter continue or exit a list item even where `enter_behavior` sends; `"send"` leaves Enter to `enter_behavior`. In both modes Shift+Enter and every other newline key continue a list item. Ctrl/Cmd+Enter always sends. The Chat designer's Ask box forces `"send"`. `list_enter` is a validated word in `check_text` and has a `web.controls.list_enter` descriptor in `config/web/chat-ui.settings.json` and value words in `config/inference/value-words.json`.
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

Moved to its own page: [The control popover panel and the chat configurator](web-chat-config/the-control-popover-panel-and-the.md).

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

Moved to its own page: [One control registry](web-chat-config/one-control-registry.md).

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
