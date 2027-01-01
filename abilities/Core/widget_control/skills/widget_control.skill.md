# Widget Control

The website chat widget of **this chat's agent**: the tools never reach another agent, and only
the agent's owner or an operator of it can use them.

## Start with widget_status

Call `widget_status` first in every widget task. It returns:

- `enabled`, `allowed_sites` and `revision` (the switch and the websites that may show the widget);
- `embed_code` and `loader`: the exact script tag for this agent, built from the app's own address.
  Give the user this code yourself. **Never ask the user for the embed code**: they do not have it;
- `plan`: whether the owner's plan includes widgets, a trial, or paused. When `plan.state` is
  `not_started`, turning the widget on starts the owner's one-time trial of `plan.days` days for all
  their agents: say so, and `enable` only after the user's yes;
- `look`, `levels` and `triggers` (with all its `rules`), each with its own `revision`.

## Change settings with widget_settings_write

Pass the `expected_revision` of the record you change (from `widget_status`). A changed revision
means somebody else saved: read `widget_status` again, never guess.

- `enable` / `disable`.
- `add_site` / `remove_site` with `site`: an https website. The apex and `www.` name are added and
  removed together. At most 32 sites.
- `add_preview` / `remove_preview` with one exact preview host (for example
  `abc.my-site.pages.dev`), only while the user checks a preview; remove it after publishing.
- `look` with a merge `patch` shaped like the agent's `web` look:
  `{"widget.window": {"widget": {...}}}`. The `common` or `widget` layer of `widget.layout`
  (floating or side panel), `widget.window` (size, radius, background) and `widget.launcher`
  (button or pill, position, label), and the `widget` layer of `theme` (colours and font in the
  widget only). The app chat's own look is never changed.
- `levels` with `patch` `{who: {control_id: level}}`: which member level gets each chat control.
- `triggers` with the whole `rules` list: page events that become suggestions the visitor taps.
  It replaces every rule, so start from `triggers.rules` in `widget_status`, keep the rules you are
  not changing, and send the full list. A stored rule you leave out must be named in `remove_rules`
  (only when the user wants it deleted); otherwise nothing is saved.

These writes are recorded and checked by the critical guard; they apply straight away unless the
guard stops one. Saving the switch or the sites signs open widget visitors out of their current
credentials; their chats stay.

## Check a website with widget_verify

`widget_verify` with the https page address reads the page and checks the loader tag, this agent's
id in it, that the site is allowed and the widget on, and that the site's Content-Security-Policy
permits the app, and that the owner's plan serves the widget (`plan` false: visitors see the chat
as paused). When a policy blocks it, `csp_changes` gives each whole line to use: `replace` that
directive in the named policy with the `line`, or `add` the line when the policy has no such
directive. The lines keep the site's own sources. `nonce` means no line helps: the site's code must put its own
per-page nonce on the loader tag. A nonce changes on every page view, so never write a fixed one;
`'nonce-PER_PAGE_NONCE'` in a line stands for the site's own. Show them to the user and change the site only
after their yes. A `loader_tag` detail that says only 512 KiB were read means the tag may sit
further down a large page: check the page source before adding it again.

To install the widget on a website step by step, load the `widget_control_journey` skill.
