---
status: spec
summary: Widget page triggers: events, rules, suggestions, the app's corner chat
covers: src/api/embed.rs, web/pages/agent/embedding/page.js, web/embed/triggers.js, web/embed/closed-chat.js, web/embed/loader.js, web/embed/embed-app.js, web/chat/widget/window.js, web/chat/messages/row-kinds.js, web/shell/site-chat.js, abilities/Core/agent_management/tools/manage_widget_triggers/*, abilities/Core/widget_control/plugin/lib.rs
---

# Widget page triggers

A website that embeds an agent's chat widget can tell the widget what the visitor does (a click,
a section viewed, an item added to the cart). The agent owner's **trigger rules** decide which of
those events become **suggestions**: short messages shown as chips above the widget's composer (after the
agent's starter questions while the chat is empty, without repeating one; see web-chat-config.md "Welcome and
starter questions") and
as bubbles by the closed launcher. Tapping one sends its text as the visitor's own message. Design:
the control project's `work/widget-triggers/design.md`; build status there too.

## Sending events from the page

The site sends an event name and plain data, never prompt text:

- `WebAgentWidget.trigger('cart_add', {sku: '488583', name: 'Microwave'})` (returns a promise of
  `{suggested: n}`). Names are 1-64 of `a-z 0-9 _ - .`; data is a plain object under 4 KB.
- `<button data-wa-trigger="about_us">`: a click on the element (or inside it) fires the event.
- `<section data-wa-view="pricing" data-wa-view-seconds="3">`: fires once per page when at least
  half of the element has been in view for that many seconds (default 2, at most 600). Elements
  added later are watched too.
- Other `data-wa-*` attributes on a tagged element are its data: `data-wa-sku="1"` gives `sku`,
  `data-wa-item-name` gives `item_name`.

The loader (`web/embed/loader.js`) forwards events to the widget page over the existing bridge
(`trigger` command). Events before the widget is ready wait for it. The page watching (tags and the
rules below) and the launcher bubbles are `watchPage` and `createLauncherBubbles` in
`web/chat/widget/window.js`, shared with the app's own corner chat (below). Websites may import the
JavaScript files of `web/chat/widget/` and the app's font files, and no other module
(`public_widget_file` in `src/api/mod.rs`).

## Rules that need no site code

A rule may carry a `match`; the loader then watches the page itself and fires the rule's `event`
(the site adds nothing but the script tag). `match` fields: `on` is `click` or `view` (with a CSS
`selector` up to 200 characters and/or `text` the element must contain, case-insensitive, up to
100), `load` (with `url`, text the page path, query and hash must contain), or `datalayer` (with
`datalayer_event`: a `window.dataLayer.push({event: ...})` entry, the Google Tag Manager
convention many shops already use; existing entries before the widget loaded are not replayed).
`url` also narrows the other kinds, and `load` fires again whenever a single-page app moves to a new
address (history navigation or a DOM change or hash change with a new path, query or hash, as hash routers use); `view` takes `seconds` (0-600, default 2) of at least half the
element in view, once per element and page. The data is `{text, url, title}` of the element or
page, or the data-layer entry's plain fields with its `ecommerce` object's and first `ecommerce.items`
entry's (`item_id`, `item_name`, `price`, ...); as always only the rule's declared fields are kept.
Selectors break when a site's layout changes; `data-wa-*` attributes or the JS call are steadier.

## Rules

Stored per agent as `agent:{id}:embed_triggers` (`{revision, rules}`), apart from the widget
settings, because saving those ends every live widget credential. Managers read and replace them
with `GET`/`PUT /api/v3/agents/{id}/embed/triggers` (`{expected_revision, rules}`,
revision fenced); Agents → the agent → Embedding Options → Page triggers edits the same JSON (saved with the page's save pill). An agent with the Agent Management ability can do the same with the `manage_widget_triggers` tool (read, then save at the revision, naming in `request.remove_rules` each stored rule it leaves out, or nothing is saved; approval required by default), which reaches these routes through the plugin host requests `agents.widget_triggers.read`/`write`. An agent with Widget Control (owners and operators only) can replace its own rules with `widget_settings_write` action `triggers` (naming in `remove_rules` each stored rule it leaves out), with no approval by default, recorded as `ledger_guarded` ([chat-widget.md](chat-widget.md), "Widget Control"). The rules are
public: the widget descriptor serves them (`triggers`) so the widget page can apply them, so a rule
must hold nothing secret. At most 100 rules. Rules saved before 2026-12-31 may
still carry `mode`: take it out before saving. Each rule (`TriggerRule` in `src/api/embed.rs`):

| Field | Meaning |
| --- | --- |
| `id` | Unique name; a newer suggestion from the same rule replaces the older one. |
| `event` | The page event it answers. |
| `text` | `template` (default) or `agent` (agent-written from `guidance`, later release; the template until then). |
| `template` | 1-280 characters; `{{field}}` takes a declared field's value. Every placeholder must name a declared field. |
| `guidance` | Optional, up to 1000 characters, for agent-written text. |
| `fields` | Up to 16 `{name, kind: text\|number, max_length: 1-500 (default 64)}`. Only these reach the text; anything else the page sends is dropped. |
| `lifetime` | `page`, `visit` (default: until the browser tab's session ends) or `days` with `days` 1-365. |
| `cooldown_seconds` | Optional, up to 30 days: the rule does not fire again for this visitor sooner. |
| `once_per_visitor` | Fire at most once per browser. |
| `match` | Optional no-code watch (see Rules that need no site code). |

## Suggestions in the widget

`web/embed/triggers.js` is the rule engine (tested by `web/embed/triggers.test.mjs`): it keeps only
declared fields (text cleaned of control characters and cut to `max_length`, numbers finite),
skips a rule whose template field is missing, applies cooldown and once-per-visitor from the
browser's own fire history, and stores suggestions by lifetime (`page` in memory, `visit` in
`sessionStorage`, `days` in `localStorage`, all per agent). At most 8 are kept, newest first.
Nothing reaches the server until the visitor taps a suggestion: the widget then sends the text
through the normal message path (creating a guest only then, as for a typed message).

The widget page shows them as a scrolling row of chips above the composer, each with a dismiss
cross. It reports the newest three to the host page (`suggestions` event), and the loader shows
them as bubbles above or beside the closed launcher (`launcher.bubble.place`; `.wa-suggest-bubbles` in `web/chat/widget/window.css`);
tapping a bubble opens the chat and sends it. Bubble and chip text is set as text, never markup.
Bridge commands: `trigger {event, data}`, `useSuggestion {id}`, `dismissSuggestion {id}`. A visitor who has to sign in
before sending gets the sign-in panel, and the suggestion stays.

No rule sends a message by itself: the visitor's tap does. **Known limit:** the bubbles by the closed launcher stand on
the website's own page, so the website's code can press one too, or use the same suggestion by command, also while the chat
is open. What it can send that way is the text of a rule, with the values it gives for the fields that rule declares:
never what waits in the message box, typed text or files, and never page text the visitor picked
([chat-widget.md](chat-widget.md), "What the website's code can do").

## The closed launcher

What happens in the visitor's chat while its window is closed shows by the launcher: a ring in the colour of a flag
(`data-flag`) and a bubble on top, above at most two suggestions. The widget page sends it to the host page as an `attention`
event (`flag`, `note`). `web/embed/closed-chat.js` decides what is new.

| What happened | Bubble |
| --- | --- |
| The agent's browser in the chat asks the person something ([browser-page.md](browser-page.md)) | "The agent asks you something", without what or where |
| A run ended and nobody else is or was in the chat | the run's notification note (its closing status, `config/engine/gates/closing_status.json`) |
| A run ended in a chat with others, whoever asked | "The agent answered in the chat"; only the ring after a failure, an error or a stop |
| Staff joined | "Someone from the team joined" |
| A new People message from staff, or from somebody else | "Someone from the team replied", "New message from someone in the chat" |
| A request for a person ended | "The request for a person has ended" |

The ring is green for complete, yellow for needs input or waiting, orange for unverified or incomplete, red for failed or error
and blue for the rest. One bubble stands at a time, the newest. Tapping it opens the chat; opening the chat or the bubble's cross
clears it.

**When the closed chat asks.** Only while the agent is at work (also while it waits, for an approval too, which itself shows nothing), a person is asked for (from the moment staff are told) or
others are in the chat, as the chat knew when its window closed. Then it reads `GET /sessions/{sid}?view=news` every 10
seconds, every 30 after ten quiet minutes, and not in a hidden tab, until none of the three is left. Otherwise it sends no such
request, so staff who join a chat nobody asked them into, or somebody who comes in by a link made earlier, show only once the
window opens. `view=news` holds the session row, whether the agent works, and `news`: ids and counts, no name and no text.

**On the website's next page** it goes on where it was, and what stood by the launcher stands there again until the visitor
answers it. That is kept for the visit, in the tab's `sessionStorage` of the widget's own page, which the website cannot read.

## In the app

An agent's chat button in the app's sidebar opens that agent's widget as a corner chat
(`web/shell/site-chat.js`); none appears by itself. It is separate from the chat column: the widget's launcher and floating window with the signed-in chat
mounted in place (no iframe, so it runs as the user, never as a guest). It opens only while
the agent's widget allows the app's origin, and takes that agent's widget
look from its public embed descriptor. It runs no page trigger rules and does not watch the page,
for any agent, open or closed. The descriptor itself carries trigger rules for the app's own
origin only when an administrator owns the agent. It is locked to that agent (its session list has
only that agent's sessions, in a session shelf that opens inside its window) and remembers its
open session in the browser (`webagent.site-chat.session`, with `:<agent id>` added for every agent but
the default one). The widget's `window.theme` forces light
or dark on its window and chat (`data-theme-mode`, which `web/shell/tokens.css` and the chat's
`{light, dark}` config values honour), whatever the page's theme; `window.background` recolours its
base as in the website widget; the column keeps the address bar, the chat toggle and the
screen-wake control. Its closed launcher stands 120 px above the bottom edge (a bottom position;
`body>.wa-chat-launcher` in `web/chat/widget/window.css`) so it never covers the chat column's
Send and microphone buttons, and higher while what a page's save pill opens is taller than that (`--save-pill-room`);
a launcher the user dragged keeps its place. While a chat composer
outside the corner chat holds a draft, the launcher is hidden, so a growing draft never runs under it.
At phone width (900 px and narrower) it also hides while a sheet or a dialog is open (`web/shell/shell.css`). A run that ends while the window is closed rings the launcher
and shows its note; the other bubbles above are for websites only.

Two chats on one page keep their own state: the composer's mounted profile and controls live on
its host (`host._composerMount`), the mode label and the context ring keep one entry per session,
repository notices go to the action panel of the chat whose client read them, and a host marked
`data-chat-secondary` leaves the address bar, chat toggle, notification colours and screen-wake
control to the column (`data-chat-lock-agent` keeps it on its agent).

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
