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

## Decision for the user, after the first version

The first version has no protection against self-approval (user, 2026-12-27): on the development site an agent will be
able to click approval buttons with the rights of the person whose browser it uses. Test with a test account.

| | A. Block WebAgent altogether | B. Allow it with restrictions |
| --- | --- | --- |
| What agents can do | Nothing on WebAgent's own addresses; nobody can add them to a site list | Open and use the app, but not approve or raise access |
| Work | Small: today's block, kept outside development | Larger: marking, a server rule and tests |
| Chats on clients' websites | **Not covered** | Covered, if the marking also works in embedded chats |
| Agents helping with the app itself | Not possible in the person's browser | Possible |

A alone leaves the clients' websites open, so A also needs B's rule for embedded chats, or no agent control there.

### How B would work

1. The extension marks every request sent from the agent's own tabs, embedded chats included.
2. The server refuses approvals and permission changes that carry the mark. The list of addresses and who may use each
   (`src/api/credential_routes.rs`) is a natural place; a new address would have to state whether an agent's tab may use it.
3. The person approves in a tab of their own, the extension's side chat or on their phone.

Blocking only the chat's approval panel is not enough. Access can also be raised on Permissions & Actions
(remembered approvals), an agent's abilities and permissions, Manage account (site consent, connected agents), and
Builds and Host Admin (server requests, production releases).

Not tested yet: whether the marking is reliable in Chrome, in Firefox, and in a chat embedded on another site.

### Additions to either choice

- **Proof of the person** for critical approvals: a confirmation on another device or a passkey
  ([passkey-sign-in.md](passkey-sign-in.md)).
- **Risky clicks on other websites:** before a click that pays, sends, deletes or grants access, the agent asks in the
  chat. Neither A nor B covers these.

## Done when

Tests show that an agent in the person's browser cannot answer an approval, its own or another agent's, or widen its
permissions: in the app, in a chat embedded on another site, in a second tab, and right after the person hands back
control.
