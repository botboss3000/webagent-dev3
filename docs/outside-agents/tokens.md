---
status: current
summary: Fixed tokens for outside agents without a sign-in of their own, and the list of an agent's connections - life, cancel if unused, replace, who sees and cancels what
covers: crates/modules/outside_agents/src/fixed.rs, crates/modules/outside_agents/host/src/fixed.rs, web/components/connected-agents/**
---

# Fixed tokens and the lists of connections

Most apps (Claude, ChatGPT, Gemini) need only an address: they open the connect page, where the person signs in and presses Allow ([access-sign-in.md](access-sign-in.md)). Some apps, such as Freebuff, have only a field for a token. For those a signed-in person makes a **fixed token** with **Create a token**. Both work side by side, at the same agent address.

## 1. What a fixed token is

A fixed token is an ordinary **connection** with one access token that is never renewed. Everything that holds for a connection holds for it: one person, one agent, one way in, the live check at every call ([access.md](access.md), section 5), the level's switches, the speed cap, the person's `connections_per_person`, and that it can approve nothing.

- It works only at the agent's own address (`/agent/{short name}/mcp`, or `/a2a` for A2A), or, for the app's own agent, also at `/mcp`.
- The text is `wat_` and 64 characters. Only its digest is stored, so nobody can read it again, not even its owner. It is shown once, with the address and a Copy button for each.
- Its client is `ClientFacts` with the client id `token:{id}`, the name the person typed, and no return address. Two tokens with the same name are two different clients.
- Making one writes the audit event `outside_connection_created` (`fixed_token: true`, never the token) and tells the person like any new connection: an entry on the Notifications page and a mail to a confirmed address.

## 2. How long it works

| Choice | Ends |
| --- | --- |
| 1 hour, 24 hours, 1 week (chosen at first), 1 month (30 days) | after that time |
| Custom | after the days and hours typed, 1 hour to 3,650 days |
| Forever | never by itself (`expires_at` holds the year 9999, and the lists show "no end date") |

The choices are the same for everybody, administrators included (user, 2026-12-28).

**Cancel if unused** is chosen per token: never, or after 7, 30 (chosen at first) or 90 days (the server takes 1 to 365). The count starts when the token is made and again at each use (`last_used_at`, written at most every 5 minutes). It is kept in the column `outside_connections.unused_after`. When the time is over the token is refused at once, and the minute pass writes the reason `unused`.

It also ends, whatever was chosen, when the person cancels it, changes the password, gets more rights on that agent, or when the agent gets another short name. While the app-wide switch or the level's switch is off, or the person may not use the agent, it is paused and works again afterwards.

**Replace** makes a new token and ends the old one in the same transaction (reason `person`), with the same name, chats, way, life counted from now, and choice for unused. Work the old one left running stops, because it may have leaked.

## 3. Who may make one

A signed-in account, for itself, for an agent and way that are open to it now. That is the same condition as for Allow on the connect page (`Door::stands`). Guests, widgets, agent browsers and handover pages cannot. An administrator first confirms that it is them, unless they did so in the last 10 minutes (403 with `reauth: true`, then `POST /api/v3/auth/reauth`).

## 4. Where connections are listed

One component, `web/components/connected-agents/`, on three pages:

| Page | Shows |
| --- | --- |
| Manage account, Connected agents (list "Account connections") | the person's own, with every agent |
| The agent's Connections and sharing page, card Connections, **Connected now, all levels** (list "Agent connections") | everybody's with this agent, for a person who manages it. The same at every level |
| The person's Permissions & Actions page for the agent | their own with this agent. Nothing is shown while there is none and no way in is open |

Each entry says the app, how it proved itself ("By token", or its host with "(not checked)"), what it does, when it was last used, when it ends and when it would cancel itself. A person who manages the agent also sees whose it is: the username, "a visitor" or "you". They can cancel any connection with the agent (reason `manager`), but not replace, read or continue somebody else's.

## 5. Routes

All take the person's own sign-in.

| Route | Does |
| --- | --- |
| `GET /api/v3/outside-connections`, `DELETE …/{id}` | the person's own, with every agent |
| `GET /api/v3/outside-agents/agents/{agent id}/connections` | those with one agent: `{available, manage, ways, short_name, more, connections}`. `ways` are the ones the person may make a token for |
| `DELETE /api/v3/outside-agents/agents/{agent id}/connections/{id}` | cancel one of them; 404 for a connection the person may not cancel |
| `GET /api/v3/outside-tokens/ways/{short name}` | the ways open to the person with that agent |
| `POST /api/v3/outside-tokens` | `{agent, way, name, seconds, unused_after}` (`agent` is the short name; null means forever, or never) → `{id, name, token, address, expires_at}` |
| `POST /api/v3/outside-tokens/{id}/replace` | the same answer, for a token of the person that still works |

Refusals: 400 for a name or time outside the limits, 403 when the way is not open, 404 for a connection that is gone, 409 when the person has too many connections.

## 6. What to know about the risk

Whoever holds the token can use the agent as that person until it ends. It has none of the alarms of the connect page, where tokens change every hour and a stolen one is noticed ([security.md](security.md), S7). What limits it: a short life, cancel if unused, "last used" in the lists, the notice when it is made, and Cancel, which works at once.

Tests: `host/src/fixed_tests.rs`, `src/fixed.rs`, `web/pages/account/account-page.browser.test.mjs`, `web/pages/agent/connections/outside-access.browser.test.mjs`.
