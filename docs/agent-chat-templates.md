---
status: living
summary: Chat style templates on the Create agent page — the Chat style picker (No template, WebAgent default, saved looks), where the template files live and how a template is written into the new agent's web chat overlay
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

## Template files

Templates are static web files in `web/pages/new-agent/templates/`:

- `index.json` — `{templates: [{id, name, description}]}`, the picker's order.
- `<id>.json` — `{name, description, overlay}`; `overlay` is exactly the `overlay` an agent's
  `GET …/chat-config/web` returns.

The first seven were copied on 2026-12-16 from the admin user's landing-page demo agents:
Basil & Ember, Brightwater Tutoring, Manager console, Halftone Paper Co., Marlow Hair Studio,
Fernhill Animal Clinic and Juniper Hale. Editing those agents later does not change the
templates. To add a template, save the agent's overlay as a new `<id>.json` and add its row to
`index.json`.
