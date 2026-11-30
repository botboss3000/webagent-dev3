# find_setting

## Usage

- Find which setting a plain-language request means on a layer (the user's own, an agent the user manages, or the whole app) and what it would change: a card with current and proposed values, or a short described pick list.
- Changes nothing.

Answer kinds:

- `card`: one setting with `review.current`, `review.proposed` and `review.revision`. Tell the user the setting's description, the current value and the proposed value, then save it with the tool for that layer.
- `pick`: every close candidate setting with its description, best first. Ask which one the user means (offer_choices fits), then save it with that candidate's `revision` and `params` from `choices`; no second lookup is needed.
- `multiple`: the request holds several changes; `parts` has one answer (card or pick) per change, cards with their own `review`. Confirm and save each in turn.
- `other_page`: the setting lives on another layer; say which and try that layer if the user agrees.
- `out_of_range`: tell the user the limit; never save beyond it.
- `no_match`: say no setting matched and ask them to rephrase or name the setting.
- `review.proposed` is null for "bigger"/"smaller" with no amount: ask for a value.
- `review.unavailable` explains a setting that can't be changed on that layer yet.

## Chat appearance

- Appearance settings (the agent's web chat: message box, bubbles, header buttons, frame, embed widget) carry `params.layer`: `common` is the shared value, `desktop`, `mobile` and `widget` override it on that surface. Keep the params in the save call.
- `review.source` says where the value comes from: `agent` (this agent overrides it), `app` (the app's own value) or `common`. When the source is `agent`, `review.inherited` is the app's value the agent would fall back to, and `"reset"` wording ("reset it", "use the default") proposes no value, because the save is a reset.
- A colour needs a colour for both themes. "make my message box blue" comes back as a pick (or a card that asks for the value): ask the user for the light and dark values, or a tone name such as `tint` or `accent`, rather than guessing one. Naming what to paint ("fill", "text", "accent") as well as the colour gets a card for that setting. When the user names two colours ("light/dark background to pink and violet"), pick the setting from `choices`, then save the pair with the light colour first and the dark second.
- Colour names such as `pink` or `violet` are accepted and stored as hex. If a name is refused as not a valid colour, send that same colour as hex (`#ffc0cb`, `#ee82ee`) rather than repeating the name or choosing another colour.
- A whole look ("make my chat look like frosted glass") is the single `web.look` setting: its card describes the look, and `"default"` clears every appearance override.
- Saving an appearance value can return contrast warnings. They never block the save; relay them and offer a fix.
- Changing a reusable style recipe (an agent's own `styles`) stays with `manage_agent_chat_config`; find_setting only names the existing style.
