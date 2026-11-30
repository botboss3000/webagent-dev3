# manage_agent_chat_config

## Usage

- Read, merge-patch or reset an agent's overlay of the chat preferences (chat) or the web chat appearance (web); the app's own JSON fills everything not overridden.
- chat: `{"chat_common":{"execution_mode":{"default_mode":"ask|plan|auto","confirm_auto_mode":true}},"chat_limits":{"attachments":{"max_file_size_mb":N,"max_per_message":N}}}`. An agent may lower an attachment limit, never raise it above the app's.
- Patch null removes a key (the app's value applies again).
- Requires agent administration and the current overlay revision for writes.
- web: `{"<component>": {"<common|desktop|mobile|widget>": {<keys>}}, "styles": {...}}` with components such as composer, controls, bubble.user, bubble.agent, header, frame, theme, widget.window, widget.launcher. A colour is a tone name (page, elev, tint, tint_2, tint_strong, accent, accent_soft, danger) or a `{"light": ..., "dark": ...}` pair of tones, `#rgb`/`#rrggbb`, rgb() or hsl(); a single hex is refused. Colour names are not translated here: send tone names or hex (the Configuration Controller tools accept names and store hex). To paint nothing, patch `{"$none": true}`. Read first: `effective` shows the resolved values and `inherited` the app's own.
- `theme` is the whole-chat component: its `colour` repaints everything inside the panel (background, bubbles, composer, header buttons, activity rows) from one colour, `ink`/`brand`/`strength.*` and `font` (family, mono, scale) drive text. A per-part `fill`/`ink` always wins over the theme, including a tone name or `{"light","dark"}` pair. Use `web.theme.*` settings (or this overlay) for whole-chat colour/font requests; use a part setting for one named part.
- A whole look is a preset in `config/web/looks.json` (glass, solid, minimal, soft, high_contrast, night). Its `patch` is an ordinary overlay patch: merge it in with one PATCH, or DELETE the overlay for the default look. Use this for several components at once; for one named value in a chat request, the Configuration Controller's `change_agent_setting` (`web.*` settings) and its `web.look` setting are the simpler path, and they validate and warn the same way.
- The save answers with `warnings` (contrast below 4.5:1 in a theme) and `effective`; warnings never block a save. If a stored overlay stops validating, the app answers the app's own values instead of failing.
