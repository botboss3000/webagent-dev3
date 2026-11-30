# change_agent_setting

## Usage

- Save one setting of an agent the signed-in user manages (this conversation's agent unless `agent` names another one they manage), using the revision find_setting returned for the agent layer.
- The agent's owner checks apply.

Takes `setting`, the full `value` (for a width `{"width": 40, "unit": "%"}`), `params` when the setting has them (for example `{"tier": "free"}` or the chat appearance row's `{"layer": "common"}`) and the `revision` exactly as `find_setting` returned it — from a card's `review.revision` or from the chosen candidate's entry in a pick's `choices`. A conflict means the setting changed meanwhile: call `find_setting` again and show the new current value. A refusal for permission means that layer isn't open to this user: say so rather than trying another layer.

## Chat appearance values

- A colour is a tone name (`tint`, `accent`, `elev`, …), a `{"light": colour, "dark": colour}` pair, or `"none"` for no fill. A pair side is a hex value or a common colour name (`pink`, `violet`, `navy`, …), which is stored as hex.
- If a colour name is refused as "not a valid colour", send the same colour as its hex value instead (`pink` → `#ffc0cb`, `violet` → `#ee82ee`); never repeat the name, and never swap in a different colour. Likewise, if a name you need is not on the accepted list, give hex directly.
- Never send a single colour: if the user named one colour, ask for the light and dark pair first (find_setting proposes it).
- `value: null` resets one appearance value to the app's, so this agent inherits it again. That is the only way to remove an override; never write an empty string.
- The whole look (`web.look`) takes a look id from its choices; `"default"` clears every appearance override. Its card says how many keys it clears.
- A save can answer with `warnings` (contrast below 4.5:1 in a theme): the save still happened, so relay each warning and offer a fix; do not retry or undo it on your own.
- The result's `effective` is the value that now applies. Appearance changes show in the chat after a reload, not in the current message.
