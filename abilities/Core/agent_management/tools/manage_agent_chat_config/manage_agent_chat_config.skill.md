# manage_agent_chat_config

## Usage

- Read, merge-patch or reset an agent's overlay of the chat preferences (chat) or the web chat appearance (web); the app's own JSON fills everything not overridden.
- chat: `{"chat_common":{"execution_mode":{"default_mode":"ask|plan|auto","confirm_auto_mode":true}},"chat_limits":{"attachments":{"max_file_size_mb":N,"max_per_message":N}}}`. An agent may lower an attachment limit, never raise it above the app's.
- Patch null removes a key (the app's value applies again).
- Requires agent administration and the current overlay revision for writes.
- web: `{"<component>": {"<common|desktop|mobile|widget>": {<keys>}}, "styles": {...}}` with components such as composer, controls, bubble.user, bubble.agent, header, frame, widget.window, widget.launcher. A colour is a tone name (page, elev, tint, tint_2, tint_strong, accent, accent_soft, danger) or a `{"light": ..., "dark": ...}` pair of tones, `#rgb`/`#rrggbb`, rgb() or hsl(); a single hex is refused. To paint nothing, patch `{"$none": true}`. Read first: `effective` shows the resolved values and `inherited` the app's own.
