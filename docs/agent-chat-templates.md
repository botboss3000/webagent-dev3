---
status: living
summary: Chat style templates on the Create agent page and Identity → Profile — the Chat style picker (No template, WebAgent default, saved looks), where the template files live, their template-styled session bar in desktop and phone headers, their compact Session button in the widget header, and how a template is written into the new agent's web chat overlay
covers: web/pages/new-agent/create-page.js, web/pages/new-agent/templates.js, web/pages/new-agent/templates/*, web/pages/agent/identity/page.js
---

# Chat style templates for new agents

The Create agent page (`web/pages/new-agent/create-page.js`, route `#/new-agent`) has a
**Chat style** row under Name and Description. It picks the starting look of the new agent's
chat:

| Choice | Effect |
| --- | --- |
| No template (preselected) | Nothing is written. The agent has an empty `web` overlay and follows the app's chat configuration files (`config/web/chat/*.json`). |
| WebAgent default | Same result as No template: the app's own JSON configuration is the default look, so the agent inherits it and later app changes reach it. |
| A saved template | After the agent is created, the template's `overlay` is saved as the agent's `web` chat overlay with `PATCH /api/v3/agents/{id}/chat-config/web` (`expected_revision: 0`). |

The template is applied through the existing overlay save described in
[Web chat appearance and configuration](web-chat-config.md), so the same ownership check,
validator, 64 KiB limit and contrast warnings apply. If that save fails the agent still exists
and the page says the chat style was not applied; the look can then be set under
Identity → Chat configurator. A copy of the full resolved app values is not used for WebAgent
default because the overlay validator refuses resolved-only keys.

## Changing an existing agent's style

Identity → Profile (`web/pages/agent/identity/page.js`) has a **Chat style template** row for
agents the caller can manage. Choosing an entry asks for confirmation, then replaces the
agent's whole chat look: the current `web` overlay is reset (`DELETE …/chat-config/web`) and the
template's overlay is saved onto it (`PATCH`, fenced by the returned revision). A template brings its own
header and message-box layout. An agent whose controls were arranged by hand keeps that arrangement
(it matches no template's; `pickStyle` in `chat-designer/arrangement.js`), and the website chat's layout
and size always stay. No template and
WebAgent default only reset it. The row always returns to "Choose a template…", because the
agent's look can drift from the template once edited in the Chat configurator. The shared
helpers are in `web/pages/new-agent/templates.js`.

Identity → Chat designer offers the same templates above its sample chat (**Start with template**), as a draft: picking one
replaces the draft by the same rule and redraws the sample (its Widget view takes the card's corners and
shadow, as the real window does), each part's options can then change any of its values,
and Save writes the result (docs/web-chat-config.md, "The Chat designer page").

## Template files

Templates are static web files in `web/pages/new-agent/templates/`:

- `index.json` — `{templates: [{id, name, description}]}`, the picker's order.
- `<id>.json` — `{name, description, overlay}`; `overlay` is exactly the `overlay` an agent's
  `GET …/chat-config/web` returns.

There is one template per landing-page demo (`web/landing/landing.css`), thirteen in all: Basil & Ember,
Brightwater Tutoring, Manager console, Halftone Paper Co., Marlow Hair Studio, Fernhill Animal Clinic,
Juniper Hale, Ridgeline Outfitters, Northgate Lofts, Paper Kite Press, Cedar & Pine Bookkeeping, Bayview
Community Library and Kestrel Web Studio. The admin account has an agent wearing each one. Editing such
an agent does not change its template.

Each template copies its demo's own values, light and dark: the chat card (not the demo page behind it),
border, corners and shadow, header band and divider, avatar, bubbles, suggestion chips, message box and
Send, and the website button: its shape, pictures, movements, message and count, and how its window opens
(docs/chat-widget.md, "The button's look"). What differs from the demo on purpose:

- the header keeps the session bar (`session-title`) in its desktop and phone layouts, styled with the template's own surface, and its website widget header uses the compact Session button (`session-button`); on a phone the sidebar button stands before the avatar;
- the message box also has the Chat options button (`chat-options`);
- on a phone a soft shadow is left out and the card fills the screen; a hard offset shadow keeps its room;
- drawings a chat style cannot make are left out: the tutor's and bookkeeper's ruled paper, the lofts'
  brick lines, the web studio's window dots and its `›` and `$` marks (a green line stands in for `›`).

The template's name shows on the agent as its own name; the header's subtitle line is part of the look.
Tests: `crates/modules/webapp/src/web_config_tests.rs` checks every template against the server's
validator, and `web/chat/chat-config.browser.test.mjs` measures each one at desktop and phone width
(header, divider, messages and message box meet the card's edges evenly, and the divider line sits
on the message box's top edge). `web/chat/composer/composer-layout.browser.test.mjs` checks the
divider line sits on the bar at any inset. `web/chat/session/shelf.browser.test.mjs` checks the
session shelf's swipe frame clips at its row's radius, and its buttons and popover rows follow the
inner radius, under a look.
`web/chat/widget/launcher-look.browser.test.mjs` draws each one's website button.

To add a template, save the agent's overlay as a new `<id>.json` and add its row to `index.json`.
