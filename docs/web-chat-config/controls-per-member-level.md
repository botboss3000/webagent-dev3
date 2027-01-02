---
title: "Controls per member level"
status: living (surface layer released)
summary: "Controls per member level, a part of Web chat appearance and configuration"
index: false
covers: config/web/chat/*, config/web/chat-controls.json, crates/modules/chat/src/controls.rs, web/pages/agent/chat-designer/arrangement.js, web/pages/agent/visitor-level.js, web/components/save-pill/save-pill.js
---

# Controls per member level

Part of [Web chat appearance and configuration](../web-chat-config.md).

`config/web/chat-controls.json` is the catalogue of every chat control, in six groups: `chat` (header,
message box, Chat options), `mine` and `replies` (the buttons under a person's and the agent's messages
and their More menus), `menu` and `swipe` (a session row) and `launcher`. For each setup (`full`,
`standard`, `simple`) `who` names the lowest member level that has the control; `fixed` controls are
always shown; the header's Share, Request help and People buttons are fixed too, and appear only when the open chat calls for them
([shared-conversations.md](../shared-conversations.md)). An agent's own record is the chat-config document `controls`:
`{setup, who: {"chat.mode": "member"}}` (`GET/PATCH/DELETE /api/v3/agents/{id}/chat-config/controls`).
The rule is in `crates/modules/chat/src/controls.rs`.

- A person holds a control when some layout places it and `who` names their level or one below it.
  A control in no list is in the warehouse: nobody has it. A deleted level leaves it to operators.
  App administrators count as operators and always read costs, model names and context figures.
- **The server enforces it.** An action without its control answers 403: attach, dictation, mode, model,
  browser (`PUT /sessions/{id}/browser`; the controls then carry no `browser`, and a joined person who sees
  only a part of the chat gets neither), compaction, undo, fork, tasks, recorded actions, Main Notes, sub-agent chats, issue reports. Costs,
  model names and context figures are left out of that person's run rows, snapshot, usage and session
  statistics. Pin, rename and archive are refused only on a website: the app's All sessions page
  always offers them. A model or mode saved before its control was taken away stays stored but
  does not apply to that person's messages. Sub-agent and auditor chats keep theirs.
- Resolved files hold only what the reader has; `chat-shell.json` adds the list as `held`. The ETag
  covers it. `GET /sessions?profile=` adds `row_controls` per agent, so each row follows its own agent. The app's
  shelf asks for `mobile` or `desktop` by the window's width, a website's chat for the layout it is drawn in (`widget`).
- A signed-out reader of the main agent or a share link gets that agent's look with a visitor's
  controls. Private and unknown agents answer the same app values.
- **Websites** follow the same rule: `website_actions` in the catalogue lets a website sign-in use the
  session and message actions its level holds, on its own chats with that agent; `false` refuses them all. Settings, builds and administrator sign-in stay refused.

`chat-sessions.json` (component `sessions`) orders a session row's right-click menu and swipe buttons (its `views` is in `docs/session-sections.md`);
`gutters` in `chat-messages.json` orders the buttons under each side's messages, with an optional
`more` list per side (else `more_menu.order` serves both). Each session detail (`tasks`, `builds`,
`artifacts`, `actions`, `main-notes`, `sub-agents`, `issues`) is a control of its own, as a Chat options
row or a button. App administrators also get debugging rows: ids and run facts in More, its diagnostics,
and Report an issue.

Setups: `full` (Everything) is the main agent's, `standard` every other agent's, `simple` a website chatbot. A
setup may carry its own arrangement (`arrange`, shaped as a `web` overlay), which the agent's lies over.

**Content in the Chat designer** (`arrangement.js` in `web/pages/agent/chat-designer/`) edits both. A part
that holds controls (header, message box, each side's messages, the website launcher, the session list, Chat options) has
Content beside Design in its options: the header and the message box as their layout grid, the others as lists with
earlier, later, Remove and "Add a button"; the launcher one choice per corner. A control has one place in its group:
adding one that sits in the header, the message box or Chat options to another of them moves it there.
The save pill always holds the member level: Operators is the full arrangement; at a lower level Content only hides or
shows what the level above has, and the sample shows what that level sees. The look is the same for every level.
**Start with controls preset** above the sample picks a setup (Everything, Standard or Minimal, the title of `simple`);
over the agent's own arrangement it asks first, then clears that and its levels. Choosing a chat style keeps them (an
agent whose header and message box still sit as a chat style, or the app, laid them out gets the new style's layout:
`pickStyle` in `arrangement.js`).

The Abilities page has the same pill at its bottom right (`web/components/save-pill/`): its settings for every level wait for one Save there
(`web/pages/agent/abilities/draft.js`); forms with a Save of their own keep it.

The Models page has the pill too: below Operator it shows the level's models, defaults and
highest effort (docs/model-assignment.md, "Models per member level").

**While an agent takes no visitors** (Registered, `member_access.visitor_access` off; docs/person-limits.md, "Who
can use an agent"), the picker on these three pages lists Visitor greyed. Pressing it by mouse, touch or keyboard leaves the level as it is and opens a small dialog
that says so, with a link to the agent's Members & Access page (it asks first when there are unsaved changes). The
Visitor settings are kept and can be edited again once visitors are let in. For the built-in
Designer, which is always private, the dialog says that instead. When the setting cannot be read, Visitor stays open. This is guidance on the page only:
the server still accepts a change to that level. The rule is `web/pages/agent/visitor-level.js`, the picker
`setLevel` in `web/components/save-pill/save-pill.js`.
