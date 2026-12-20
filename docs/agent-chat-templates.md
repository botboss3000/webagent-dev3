---
status: living
summary: Chat style templates on the Create agent page and Identity → Profile — the Chat style picker (No template, WebAgent default, saved looks), where the template files live and how a template is written into the new agent's web chat overlay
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
template's overlay is saved onto it (`PATCH`, fenced by the returned revision). No template and
WebAgent default only reset it. The row always returns to "Choose a template…", because the
agent's look can drift from the template once edited in the Chat configurator. The shared
helpers are in `web/pages/new-agent/templates.js`.

Identity → Chat designer offers the same templates above its sample chat, as a draft: picking one
replaces the draft and redraws the sample, each part's pop-up can then change any of its values,
and Save writes the result (docs/web-chat-config.md, "The Chat designer page").

## Template files

Templates are static web files in `web/pages/new-agent/templates/`:

- `index.json` — `{templates: [{id, name, description}]}`, the picker's order.
- `<id>.json` — `{name, description, overlay}`; `overlay` is exactly the `overlay` an agent's
  `GET …/chat-config/web` returns.

The first seven were copied on 2026-12-16 from the admin user's landing-page demo agents:
Basil & Ember, Brightwater Tutoring, Manager console, Halftone Paper Co., Marlow Hair Studio,
Fernhill Animal Clinic and Juniper Hale. Editing those agents later does not change the
templates. On 2026-12-19 each template's message bar gained the Chat options button
(`chat-options`) at the left of the row that holds Send, in every composer stage, because the
demo agents' bars predate it and the footer lets an agent's rows drop controls. On 2026-12-19 six more were added for the landing page's More demos: Ridgeline Outfitters, Northgate
Lofts, Paper Kite Press, Cedar & Pine Bookkeeping, Bayview Community Library and Kestrel Web Studio.
No demo agents existed for them, so their overlays were written from the landing page's own demo
styles (`web/landing/landing.css`), with their fonts (archivo, bricolage-grotesque, ibm-plex-sans,
ibm-plex-mono, libre-baskerville, courier-prime) added to the font list. A test in
`crates/modules/webapp/src/web_config_tests.rs` checks every template against the server's validator.
To add a template, save the agent's overlay as a new `<id>.json` and add its row to
`index.json`.
