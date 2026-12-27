---
status: planned
summary: Security work after the first merged Browser Control version, so an agent controlling a browser can never approve its own requests, in WebAgent or in a chat on a client's website
---

# An agent must not approve its own requests (planned)

Nothing here is built. The user decided on 2026-12-27 to allow agents to control WebAgent itself during development
and to do this security work after the first version of the merged
[Browser Control](browser-control-merge.md). **It should be finished before agents on production can control
WebAgent's own pages.**

## The problem

In the person's own browser an agent acts with that person's sign-ins. A click by the agent looks to the server like a
click by the person. An agent that reaches an approval card could therefore answer it, or change its own permissions,
site list or budget. Text on a web page could also trick the agent into trying.

Blocking the WebAgent address does not solve all of it:

- **Chats on clients' websites.** The same approval cards appear there, on addresses that are not WebAgent's.
- **Other services.** Payments, sent messages and permission screens elsewhere are approvals too.
- **Several agents.** One agent could approve another one's request.

## Today

The extension never acts on WebAgent's own addresses, even when a site list names them (`APP_HOSTS` in
`web/browser-extension/core.js`, `blocked_hosts` in `crates/modules/browser/host/browser.rs`). The development
exception does not exist yet. When built, it must be limited to the development site and be off everywhere else.

## Options to work out

1. **Fixed block.** WebAgent's addresses cannot be added to a site list by anyone. Simple, but does not cover the
   chat on clients' websites.
2. **Approvals the agent's tabs cannot answer.** The server knows which tabs an agent controls and refuses an
   approval or a permission change from them. It must hold for every WebAgent chat, wherever it is embedded, and must
   not depend only on a check in the page or on the agent's instructions.
3. **Proof of the person.** Important approvals need something an agent in the browser cannot do, for example a
   confirmation on another device or a passkey ([passkey-sign-in.md](passkey-sign-in.md)).
4. **Risky clicks elsewhere.** Before a click that pays, sends, deletes or grants access, the agent asks in the chat.

Suggested: 2 as the hard limit everywhere, 3 for critical approvals, 4 for other websites, and 1 as the default
outside development.

## Done when

Tests show that an agent in the person's browser cannot answer an approval, its own or another agent's, or widen its
permissions: in the app, in a chat embedded on another site, in a second tab, and right after the person hands back
control.
