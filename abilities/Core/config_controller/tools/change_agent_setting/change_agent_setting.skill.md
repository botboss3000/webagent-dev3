# change_agent_setting

## Usage

- Save one setting of an agent the signed-in user manages (this conversation's agent unless `agent` names another one they manage), using the revision find_setting returned.
- One setting per call, only what the user asked for; never guess a value the user did not give. Report the setting, the old value and the new value.
- Echo the `params` of the card or choice exactly. A wrong `layer` saves on Common without an error.
- A conflict means the setting changed meanwhile: call find_setting again and show the new current value. A permission refusal means that layer is not open to this user: say so, do not try another layer.
- A call can be held while the user answers an approval card; that decision is theirs, so wait for it rather than repeating the call.
- A save that comes back `uncertain` may or may not have happened: do not retry it. Look the setting up again with find_setting, say what it now holds, and let the user settle the action in the chat's Actions panel.
- A save may answer `warnings` (a contrast problem in one theme) and `effective`. Both are real: relay each warning and offer a fix, and use `effective` to confirm; do not undo or retry to silence a warning.

## Appearance

- `value: null` removes this agent's appearance override, so the app's value applies again; an empty string is refused. The other value shapes are in this tool's `value` argument hint.
- The whole look (`web.look`) takes one of its choice ids; `default` clears every appearance override.
- Whole-chat colour or font requests use `web.theme.*` (`web.theme.colour`, `web.theme.ink`, `web.theme.brand`, `web.theme.font`, `web.theme.font_mono`, `web.theme.font_scale`, `web.theme.strength_*`): one setting repaints the background, bubbles, composer, header buttons and activity rows together, and one font change drives all text. Use a part setting (`web.frame.fill`, `web.composer.fill`, `web.bubble.*.fill`, ...) only when the user names that one part. `web.theme.colour` accepts a `{light, dark}` pair or a tone/name; a single hex is refused.
- `web.theme.reset_overrides` clears all per-part colour overrides so parts follow the theme again.
- On an agent another owner runs, only that owner's agents can be changed.
- Appearance changes reach a chat that is open on that agent within a few seconds (a hidden tab or one with a draft repaints when it is shown again); they do not change this message.
