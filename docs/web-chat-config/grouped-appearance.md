---
title: "Grouped appearance"
status: living (surface layer released)
summary: "Grouped appearance, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, config/web/looks.json, config/web/chat-ui.settings.json, crates/modules/webapp/src/web_config.rs
---

# Grouped appearance

Part of [Web chat appearance and configuration](../web-chat-config.md).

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

The agent's Chat designer page edits these groups on its sample chat (section "The Chat designer
page" in the-control-popover-panel-and-the.md).
