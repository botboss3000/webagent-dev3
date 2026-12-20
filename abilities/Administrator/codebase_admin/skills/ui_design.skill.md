---
id: ui_design
title: UI design and controls
when_to_use: Use before building or changing any WebAgent UI to pick the topic skill that covers it.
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

Rules for every UI change: work at phone (360–412 px) and desktop width with one layout,
in dark and light mode; add a `*.browser.test.mjs` fixture beside the change and run
`build_release check=ui_test` before finish; ship through a broker task.
