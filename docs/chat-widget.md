---
status: spec
summary: Website chat widget config, floating window, side panel or in-page layout, loader, returning visitors (resume tokens follow guest retention; one guest per website across its agents) and guest caps (shared with app guests)
covers: config/web/chat/chat-widget.json, web/chat/widget/window.js, web/chat/widget/window.css, web/chat/widget/launcher-look.js, web/chat/widget/launcher-icons.js, web/embed/loader.js, web/embed/embed-app.js, web/embed/auth-handoff.js, src/api/embed.rs, web/pages/agent/identity/embed.js, web/pages/agent/identity/widget-layout.js
---

# V3 chat widget

The widget mounts the actual V3 chat panel. `mountChat` in `web/chat/chat.js` owns chat behavior in docked, floating and iframe views; `web/chat/widget/window.js` owns only the window or side panel around it and the launchers. Float/Dock moves the mounted native panel, retaining its stream, draft and attachments. Minimize and Close hide it without cancelling a run. Stop remains explicit.

## Configure

Presentation reads the live `config/web/chat/chat-widget.json` (served at `/config/web/chat/chat-widget.json`); `layout`, `panel`, `window` and `launcher` sit under its `common` block, and a widget agent may override only those. Shipped values (abridged):

```json
{
  "layout": "floating",
  "panel": {"side":"right","width":400,"width_unit":"px","min_width":300,"make_room":"push","page_min_width":700,"start_open":false},
  "window": {"width":440,"width_unit":"px","height":620,"height_unit":"px","min_width":300,"min_height":320,"movable":true,"resizable":true,"radius":null,"background":null,"theme":null},
  "launcher": {"mode":"button","shape":"circle","position":"right","icon":"bot","art":[],"size_px":58,"label":"Chat","placeholder":"Type a message"}
}
```

Launcher modes are `button` and `pill`; shapes are `circle`, `rounded-square`, and `pill`. Position accepts `left`/`right` or `bottom-left`, `bottom-right`, `top-left`, `top-right`. Pill click expands the input; submission opens the same conversation and sends through normal admission. Failed sends retain the text. Configure header `rows` with `session_dropdown` and `new_session` to expose conversation controls; `minimize` and `close` are supported in the widget header. The shell always has accessible window controls. Launcher corner actions (`launcher.corner_buttons`, e.g. sessions, new_session, open_all/close_all, element_pickup) are rendered by `web/chat/widget/window.js` and enabled where configured. Dimensions are CSS pixels, or a share of the browser window (5 to 100) when `width_unit` or `height_unit` is `%`; they are the visitor's starting size, and apply until the visitor resizes the window. They are clamped to the visible viewport (the area an open phone keyboard leaves, iPhone included, via `visualViewport`) and minimums; the chosen size returns when the keyboard closes, since only moves and resizes save it. `window.radius` sets the outer corner radius in pixels (0–64). `window.background` is a CSS colour for the window and the chat surface, which derives its panel tints from it; `window.theme` (`light` or `dark`) is the agent's default text theme to suit that colour when the website leaves the theme on `auto`. Empty or invalid values keep the defaults. Arrow keys on the window grip move it; Shift+Arrow resizes it.

## The button's look

Every part of the closed button is `launcher` configuration, so each agent's website button can be its own. The app's own values draw the round robot button. `web/chat/widget/launcher-look.js` turns the values into styles inside the loader's Shadow DOM; the server checks them first (`check_art`, `LAUNCHER_NUMBERS` and `LAUNCHER_SURFACE_KEYS` in `crates/modules/webapp/src/web_config.rs`), and the browser again ignores what it does not know.

| Key | What it sets |
| --- | --- |
| `size_px` (36–120), `icon_size_px` (10–96) | the button and its icon; an unset icon is 47% of the button |
| `offset_x_px`, `offset_y_px` (0–200) | distance from the page's side, and from its bottom or top |
| `surface` | the button's paint: `fill`, `fill_alpha`, `ink`, `border_width_px`, `border_style`, `border_tone`, `radius_px`, `padding_px`, `shadows`, `outline`; `{}` keeps the app's |
| `icon` | `bot`, `avatar` (the agent's own avatar: its picture, or its initial on its colour), `none`, or a name in `BUTTON_ICONS` (`launcher-look.js`; the drawings are in `launcher-icons.js`, loaded only when one is used) |
| `image` | one picture behind the icon |
| `art` | up to 12 pictures drawn instead of the icon, the first at the back (below) |
| `glow`, `hover` (`grow`, `lift`, `tilt`, `none`), `entrance` (`none`, `pop`, `slide`, `fade`) | the soft light, the movement under the pointer, the first appearance |
| `font`, `label_size_px`, `label_weight`, `label_gap_px` | the text of a labelled button; an app font's face file is linked into the page once |
| `badge` `{enabled, surface}` | the count of waiting messages |
| `bubble` `{place, font, surface}` | the messages by the closed button, `above` it or `beside` it, never wider than the page |
| `corners` `{surface}` | the paint of the four hover actions (`corner_buttons` says which they are) |

`window.open_motion` (`none`, `pop`, `rise`, `bounce`, `spin`, `unfold`, `stamp`, `blur`, `wipe`) is how the chat window arrives. A visitor who asks for reduced motion gets no movement.

**Pictures.** Each entry of `art` is one picture laid over the button: `src` (an agent's `/chat-images/` link, the app's own `/web/chat-images/` file, or a `{light, dark}` pair; nothing else is ever loaded), `size_pct`, `x_pct` and `y_pct` against the button's size, `opacity`, and `origin_pct` `[across, down]`, the point it turns about. A picture can move in four ways, which add up:

- by itself: `idle` (`spin`, `wobble`, `blink`, `pulse`, `float`, `cursor`), one round in `idle_ms`;
- with the pointer: `pointer` (`look` slides toward it, `turn` points at it, `tilt` leans), by `pointer_amount`;
- while the pointer is close: `near` `{x_pct, y_pct, turn_deg, open_deg, scale_pct, opacity}`;
- when a message arrives: `news` (`bounce`, `shake`, `spin`, `lift`, `rise`, `pop`, `snip`, `flash`, `ripple`, `print`, `flip`), after `news_delay_ms`.

The thirteen chat style templates each draw their landing-page demo's button this way, from `web/chat-images/button-*.svg`. The owner edits all of it on Identity → Chat designer → Widget launcher.

## Side panel

With `layout: "panel"` the same iframe is drawn as a full-height panel at the `panel.side` edge of the page (`createFloatingChat`'s `sidePanel`, `panelBox`): square corners, no shadow, one thin line to the page, always a Close button in the header (`withPanelClose` adds one when the agent's header has none) and no Move or Minimize. The iframe never moves in the page, so nothing reloads. Closed, it shows the usual launcher.

- **Who chooses.** The agent owner, on Agents → Identity → Website chat widget → Layout and size. A website's own script tag wins: `data-layout="panel"` or `"floating"`, and `data-side="left"` or `"right"`. The app's own corner chat (`web/shell/site-chat.js`) always floats.
- **Width.** `panel.width` in px, or a share of the browser window with `width_unit: "%"`, never under `min_width`. The visitor drags the inner edge, or moves it with the arrow keys, unless `window.resizable` is false; their width is kept in the website's `localStorage`.
- **Making room.** `make_room: "push"` narrows the page: `makeRoom` sets the width and margins of the page's `<html>` and puts them back on close. Where that would leave the page under `page_min_width` px, or with `make_room: "over"`, the panel covers part of the page instead, with a shadow. A window narrower than 600 px, or a phone on its side, gets the floating window (`fitsPanel`).
- **What a narrower page does not move.** Elements fixed to the screen (`position: fixed`) and widths in `vw` still follow the whole window, and so do the page's media queries. The website's styles can follow the panel: while it pushes, `<html>` has `data-webagent-panel="left"` or `"right"` and `--webagent-panel-width`, for example `.menu { right: var(--webagent-panel-width, 0px) }` for a panel on the right. A `resize` event fires once the width settles, so sliders, maps and charts measure again.
- **Opening.** `start_open: true` opens it on a visitor's first page where it pushes, never where it would cover the page. For the rest of the visit (the tab's `sessionStorage`) it is open or closed as the visitor left it, and an open panel's room is made before the chat has loaded, so the page does not shift. Opening by itself takes no focus.
- **Inside.** The loader's `layout` command tells the chat which way it is drawn (`html[data-embed-panel]` in `embed.css`). The Wiki reader opens over the chat instead of widening the panel, and a panel grown for a pop-up covers the screen without the 8px margin.

## In the page

A website can give the chat a place of its own inside a page: an empty box, and `data-target` with that box's CSS selector on the script tag.

```html
<div id="chat" style="height:600px"></div>
<script src="https://dev.webagent.live/web/embed/loader.js" data-agent="AUTHORIZED_AGENT_ID" data-target="#chat" async></script>
```

- **Who chooses.** Only the website, since only it knows the box. `data-target` wins over `data-layout` and the owner's layout, so one page can hold the chat in a box while the site's other pages keep the floating window or side panel. The conversation is the same on all of them.
- **What it is.** The same iframe, drawn by `createInlineChat` (window.js) inside the box: always open, no launcher, no Move, Minimize or Close, corners from the agent's look, no shadow. It never takes the page's focus by itself. `WebAgentWidget.open()` brings it into view and focuses it; `minimize()` and `close()` do nothing. The `layout` event says `layout: "inline"`.
- **Size.** The box's own width and height, on phones too. A box without a height gets `min(600px, 80vh)`, one with only a `min-height` keeps that, and the chat is never under 320px tall.
- **Limits.** Pop-ups inside the chat stay inside its frame, because it scrolls with the page. Suggestions show above the message box only. Moving the box in the page reloads the chat (browsers reload a moved iframe).
- **No such box.** The loader waits for the page to finish loading, then says so in the browser console and draws the owner's usual layout.

In any layout, the next page of a visit (this tab) opens the conversation that was on screen; a new visit starts in the Main Chat.

On Agents → Identity → Website chat widget, explicitly enable embedding and list exact allowed origins, such as `https://example.com`. HTTP is accepted only for localhost development. People without an account can use the widget when the agent takes visitors (Agents → Members and access → Who can use this agent: Visitors) and the installation admits guests. Under Registered the widget shows sign-in instead, and earlier guests, their open connections included, are refused until Visitors is chosen again; people given a level above Visitor stay connected. On the app’s own site a widget that is not enabled takes visitors only when the agent’s open link does. The public descriptor says which it is in `visitors`. New guest accounts receive only this agent’s visitor membership; no abilities or tool permissions are added. The optional **New guests per day** setting (Agents → Members and access → Limits, `config.new_guests_per_day`, 1–100000) caps how many new guests this agent admits a day, its app visitors included; the owner's tier ceiling caps it when lower, and with neither the policy's `request_limits.default_guests_per_agent_per_day` (500) applies (`docs/person-limits.md`, "Guest limits"). At the cap the visitor sees "This agent is busy, try later". Saving these settings uses revision fencing and invalidates existing embed credentials; **Layout and size** on the same page is saved apart, into the agent's look overlay (`widget.layout`, `widget.window`), and disconnects no one. This authorizes a website location, never an agent ability.

## Install and control

```html
<script src="https://dev.webagent.live/web/embed/loader.js" data-agent="AUTHORIZED_AGENT_ID" async></script>
```

The loader isolates window/launcher CSS in a Shadow DOM and loads `/embed/AGENT_ID?origin=HOST_ORIGIN`. Only this dedicated route permits configured framing; native `/app` remains unframeable (the Browser Extension's side panel frames its own page, `/panel`, with the person's own sign-in: rule BROWSER-9 in [security-spec.md](security-spec.md)). The public descriptor exposes chat presentation only. Host CSP must permit the WebAgent script, module, stylesheet, descriptor connection and iframe.

**Light or dark is the website's choice.** Add `data-theme="light"`, `"dark"` or `"auto"` to the script tag, and call `WebAgentWidget.setTheme('light' | 'dark' | 'auto')` when the site's own theme changes. `auto` (also the default) uses the agent's `window.theme` when set, otherwise the visitor's system setting, and follows the system when it changes. Each change emits a `theme` event with the resolved `light` or `dark`. The iframe's `color-scheme` follows the resolved theme so a transparent frame never shows a white box. **Panels past the chat's edge.** While a panel is open on the chat page's `<body>` (a popover, dialog or chip popup), the chat sends a `frame` event and the loader grows the iframe to the visible screen less 8px, transparent outside the chat; the chat keeps its exact place inside it (the `frame` command carries its rectangle and corner radius, and `body.wa-frame-grown` positions it), so the panel can draw past the window's edge. When the last panel closes, or the host page resizes, the frame shrinks back so the page is clickable again. Screens under 600px wide, or with no room to gain, keep panels inside the frame. The shared popover stays open through that resize (`body.dataset.frameResizing`). **Page triggers.** The site can send events (`WebAgentWidget.trigger`, `data-wa-trigger`, `data-wa-view`) that the agent owner's rules turn into suggestions by the widget: see docs/widget-triggers.md. Acting on the host page itself is roadmap work (docs/roadmap/advanced-widget.md).

`window.WebAgentWidget` exposes asynchronous `open()`, `minimize()`, `close()`, `setTheme(theme)`, `setDraft(text)`, `send(text)`, `selectSession(sessionId)`, `newSession()`, `stop()`, `continue()`, `approve(approvalId, decision)` and `recover(runId, decision, output)`, `trigger(event, data)`, plus `on(event, listener)` and `destroy()`. Approval decisions are `approve` or `deny`; recovery uses the existing V3 decisions and optional known output. Only the selected conversation's pending approval or recovery run can be acted upon. Run events include IDs/statuses so the host can identify these controls; approval events include approval IDs and recovery eligibility but no tool arguments or raw diagnostics. All actions are policy checked.

The iframe bridge uses namespace `webagent.widget`, version 1, a fresh iframe channel, verified origins/windows, command IDs and acknowledgments. Duplicate IDs with changed input fail; identical commands within the bounded receipt cache reuse the result. A timeout is an uncertain UI result: inspect the session before retrying a mutation. Remounts withdraw the previous channel. Events include `ready`, `open`, `minimize`, `close`, `layout` (`layout`, `open`, and for a side panel `side`, `width` and `pushes`), `session`, `runs`, `sent`, `authentication`, and `error`; they contain no credentials or private diagnostics.

## Authentication and limitations

Guests follow existing app admission and agent-access policy. Restricted installations require sign-in. The embed has no sign-in strip: guests are admitted once they start typing (opening the page creates no guest account), and visitors with an account type `/login`, or `/signup` to create one, which opens a card above the message box (`web/chat/core/sign-in-panel.js`); it opens by itself where sign-in is required. The card holds no password field: its button opens a first-party popup, on Create account for `/signup`. There visitors sign in, review the verified agent/website, and click Connect. The popup (`/app?embed_auth=connect`) takes its challenge only from the widget frame that opened it, by a same-origin message, and after Connect hands that frame a one-time redemption code (`web/embed/auth-handoff.js`); opened any other way it only says to start Connect from the website's chat. The handshake needs the popup's `window.opener`, so `/app` must not send a `Cross-Origin-Opener-Policy` header that cuts it. A five-minute S256 challenge is redeemed once by the originating iframe, with that code (`POST /api/v3/embed/redeem` `{challenge_id, code_verifier, redeem_code}`); the frame closes the popup once it is connected, and also when sign-in fails or expires (the chat then says sign-in ended). Until then the popup says the connection is finishing, not done. Three wrong redemptions (verifier or code) end the attempt; the visitor types `/login` again. Embed credentials expire within one hour and stay in iframe memory; blocked third-party cookies do not prevent chat. **Returning visitors.** Every credential comes with a 72-character resume token that the widget keeps in its own `localStorage` (browsers keep it per website), so reloads, other pages of the site and later visits reconnect the same guest or sign-in and its chats: `POST /api/v3/embed/{agent}/resume` `{origin, resume_token}` issues a fresh credential and creates nothing. A token lasts the agent's guest retention from its last use: the owner's tier `owner_limits.guest_retention_days` (Free 30, Plus 365), or `request_limits.default_guest_retention_days` (30) on an administrator's agent or when the plan sets none (`docs/guest-accounts.md`, "Retention"); each resume renews it. It never outlives a signed-in visitor's source sign-in and works only on its own website. A signed-in visitor's token stored before Connect needed the popup's code is refused, and the visitor connects again (`CONNECT_VERSION` in `src/api/embed.rs`). **One guest per website:** a guest's token is also kept for the website (`webagent.widget.guest:<origin>`), and the other agents' widgets on that website that allow guest chat reconnect the same guest with it, gaining their visitor membership and creating nothing; a signed-in visitor's token works only for the agent it was connected to (`docs/guest-accounts.md`, "One guest per website"; agents of different owners on one website share the guest by default, an open question). A guest deleted by the retention pass loses its tokens and their credentials. One token keeps its newest four credentials live (tabs and page loads within the hour); older ones are removed. Expired or refused credentials renew from the token without leaving the open conversation. Saving widget settings ends live credentials, not resume tokens. Tokens are stored as encrypted `embed:resume:<digest>` records with a plain `embed_resume(key, user_id, expires_at)` index in `app.db`; each resume first prunes up to 64 expired tokens. Guest-to-account history migration and identity across different websites are not included.

**Abuse limits.** The guest, challenge, redeem and resume routes refuse a request without an `Origin` header (browsers always send the widget page's origin on these POSTs). Each route keeps its 30 requests a minute per agent and address group. New widget guests go through the same admission as app guests (`docs/guest-accounts.md`, "Admission") and never use the app's sign-up cap (`request_limits.new_accounts_per_day`): the per-agent cap above, then `request_limits.guests_per_address_per_day` (default 20, over all agents and the app), `guests_per_browser_per_day` (5, by a random id the widget keeps in its own `localStorage` and sends as `browser_id`) and, on an administrator's agent, `app_guests_per_day` (500). Nothing is created for a refused visitor. Scripts can still claim any origin; these caps bound what they cost.

Embed credentials are scoped to one account, agent and configured origin. The Chat options panel may change the conversation's mode and model. They reach only the routes the embedded chat calls, listed in `src/api/credential_routes.rs` (default deny, checked from the matched route before any handler runs): its conversations, messages, attachments, voice input, stop, run recovery and the visitor's own approval prompts. Pin, rename, archive, undo, fork, compaction, Main Notes and sub-agents work as in the app: only in the visitor's own conversations with that agent, and only where the agent's Chat designer shows the control to their member level (docs/web-chat-config.md, "Controls per member level"). Administrator routes, settings, permissions, session abilities, invitations, feedback and account routes are refused; administrator accounts cannot hold widget credentials. Changes to the account, source sign-in, embed configuration or live agent access revoke them; active streams recheck authorization periodically. Native cookies retain Strict SameSite and CSRF behavior. Authenticated attachment fetches become iframe-local blob URLs rather than putting credentials in asset URLs. Signed-in browser permission prompts still govern clipboard, microphone and media functions.

## Verify

Run `node --experimental-vm-modules --test web/chat/widget/widget.test.cjs web/chat/core/transcript-anchor.test.cjs` against unchanged task inputs. Rust security/router tests live in `api::embed::tests`; the broker runs the pinned locked Rust suite before a full release. Browser acceptance includes surface switching during a run, both themes, narrow viewport, resizing/moving, close/restore, both launcher modes, first-party sign-in, scoped session controls, forbidden-origin framing, hidden read acknowledgments and exactly one persisted final reply.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
