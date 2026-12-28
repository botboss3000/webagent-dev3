---
id: ui_design
title: UI design and controls
when_to_use: Use before building or changing any UI of this app to pick the topic skill that covers it.
default_mode: on_request
examples: add a button to the page; change the app's colours; build a list of options with toggles; fix the layout on mobile
keywords: ui, button, theme, layout, toggle list, mobile, live updates
minimum_access: registered
---

# UI design and controls

Frontend guidance for the v3 interface, split by topic; it grants no tool permissions.
Load the topic skill that matches the change with `load_skill`:

| Topic | Skill |
| --- | --- |
| `web/` layout, phone and desktop widths, buttons, tap/focus, haptics, borders, focus and scroll debugging, verification | `ui_layout` |
| Live-updating elements: push over polling, patch keyed rows, keep focus and scroll | `ui_live_updates` |
| Palette, dark and light mode, border tokens, edge fades, scroll corners, bottom bars, `body.kb-open` | `ui_theming` |
| Option lists (toggle rows), settings rows and the config-page layout | `ui_option_lists` |

Build from the shared components: read `/code/docs/ui-components.md` first. It says which component
to use for what and when a new one is justified. Use an existing one, or add an option to it, before
making anything by hand; a new one ships with its inventory entry (`web/components/components.js`)
and live example on the Components page. The build auditor holds a release that makes a standard
component again or leaves a new one out of the inventory.

Rules for every UI change: work at phone (360–412 px) and desktop width with one layout,
in dark and light mode; add a `*.browser.test.mjs` fixture beside the change and run
`build_release check=ui_test` before finish; ship through a broker task.
