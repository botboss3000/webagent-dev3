# manage_agent_chat_config

## Usage

- Read, merge-patch or reset an agent's overlay of chat.json (chat), the session dropdown JSON (session_dropdown) or the web chat appearance (web); base JSON fills everything not overridden.
- Patch null removes a key (the app's value applies again).
- Requires agent administration and the current overlay revision for writes.
- web: `{"<component>": {"<common|desktop|mobile|widget>": {<keys>}}, "styles": {...}}` with components such as composer, controls, bubble.user, bubble.agent, header, frame, widget.window, widget.launcher. A colour is a tone name (page, elev, tint, tint_2, tint_strong, accent, accent_soft, danger) or a `{"light": ..., "dark": ...}` pair of tones, `#rgb`/`#rrggbb`, rgb() or hsl(); a single hex is refused. To paint nothing, patch `{"$none": true}`. Read first: `effective` shows the resolved values and `inherited` the app's own.
