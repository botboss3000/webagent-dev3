---
status: current
summary: Connections of outside agents: the steps, the check on every request, visitors, switches, limits, cancel
covers: crates/modules/outside_agents/host/src/find.rs, crates/modules/outside_agents/host/src/icon.rs, crates/modules/outside_agents/host/src/card.rs, crates/modules/storage/src/agent_short_names.rs, web/pages/agent/dashboard/short-name.js, crates/modules/outside_agents/host/src/connections.rs, crates/modules/outside_agents/host/src/tokens.rs, crates/modules/outside_agents/host/src/visitor.rs, crates/modules/access/src/outside_access.rs, web/pages/agent/connections/outside-access.js
---

# Design, part ACCESS: connections, visitors and the switches

> **Built and live**; the switch for the whole app decides whether anybody can use it. Written as the design, so some sentences still say what will be built. The [overview](../outside-agents.md) wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

Section numbers are shared by the three pages of this part, so each number exists once: 1, 5, 7 to 11 and 13 in [access.md](access.md); 2, 3 and 6 in [access-sign-in.md](access-sign-in.md); 4 and 12 in [access-data.md](access-data.md).

C1 to C4 are the user's corrections, listed in section 2.1 of the overview. "P" = provisional choice; its alternative is given in one line.
Paths are relative to the checkout. Short names used on the three pages:

- **way**: one of the three ways in: `a2a` (A2A to the agent), `mcp_agent` (MCP, ask the agent), `mcp_tools` (MCP, act as the agent).
- **connection**: one saved record "this person (or guest) let this client use this agent through this way until this date".
- **line**: what stays the same when a connection is renewed: the same person or guest, agent, way and client. Chats, asks and tasks belong to the line, rights to the connection.
- **consent page**: the page `/oauth/authorize` where a person allows or refuses a connection.
- **app-wide switch**: `outside_agents.enabled` in `config/access/policy.json`.
- **level switch**: one of the three saved switches of a capability level.

## 1. Behaviour from start to finish

### 1.1 A signed-in person connects Claude or ChatGPT

1. The person copies an address from the agent (section 8) and adds it in Claude or ChatGPT.
2. The client calls the address without a token. Answer: HTTP 401 with
   `WWW-Authenticate: Bearer resource_metadata="<origin>/.well-known/oauth-protected-resource/<path of the address>", scope="agent"`.
3. The client reads that document, then `/.well-known/oauth-authorization-server`, identifies itself (client document or
   registration), and opens `/oauth/authorize?...` in the person's browser.
4. The consent page reads its own query and asks the server for a preview. Signed out: the sign-in form is on the
   page itself. `/mcp` stands for the app's own agent. Signed in: the page shows who is asking, for which agent, what it may do and until when.
5. **Allow** creates a one-minute code and sends the browser to the client's return address. **Cancel** sends it back with `access_denied`.
6. The client exchanges the code for a one-hour access token and a refresh token. **The connection exists from this moment.** The person
   gets an entry on the Notifications page and, with a confirmed address, a fixed-text mail.
7. Every call is checked again (section 5). After 30 days the connection ends whatever the client does, and it signs in again at step 2. A connection made with a fixed token skips steps 1-6 and ends when its maker chose ([tokens.md](tokens.md)).

### 1.2 A visitor connects

Same steps 1-3. A signed-out person sees the sign-in form and, only when this agent admits visitors for this way, **Continue as visitor**.
That button creates one guest in the person's own browser request, then continues at step 5. The browser gets no sign-in cookie for that guest, only the return cookie of section 7.
When this browser already connected the same client to this agent as a visitor, the page offers **Continue as the visitor you were** first and **Start as a new visitor** second.

### 1.3 How each vendor starts sign-in on an agent that also allows visitors

**Every address answers 401 without a token, visitors included.** Visitors get their token from the same page, so there is no "anonymous
first, sign in later" state. This matters because Claude starts sign-in only on HTTP 401 with `WWW-Authenticate`, and ChatGPT starts it
from the same 401 plus metadata. (P alternative: no-sign-in visitors. Then neither client would offer sign-in to members, all visitors
behind a vendor share its addresses, and each call would need another way to be told apart from other visitors.)

- **Claude** (web, desktop, phone): returns to `https://claude.ai/api/mcp/auth_callback`. Chooses client documents only when our metadata has
  `client_id_metadata_document_supported: true` **and** `none` in `token_endpoint_auth_methods_supported`; otherwise it registers.
- **Claude Code**: returns to `http://localhost:<any port>/callback` or `127.0.0.1`; the port is ignored when comparing.
- **ChatGPT**: client document `https://chatgpt.com/oauth/client.json`. It prefers `private_key_jwt` but also lists `none`; we must read
  `token_endpoint_auth_methods_supported`, not only `token_endpoint_auth_method`. Its shared return address needs the `iss` answer parameter.
- ChatGPT also reads `securitySchemes` on tools. With 401 on every request that is not needed; the protocols part may add it.

## 5. The check on every request

Built with P2 as `caller(app, origin, parts, address)` (`crates/modules/outside_agents/protocols/src/caller.rs`; other places call it `outside::bearer`). Each protocol's handler calls it before it reads the body and writes the refusal in its own form. The `Origin` check of `protocols.md` section 2 is in it too. It calls one function:

`check(store, token, resource, now) -> Standing`, in this order:
1. Token row: kind `access`, not expired. Connection: not ended, not expired, made at exactly this address (audience); the agent and the way come from the connection.
2. An address with a short name still leads to the connection's agent. Otherwise end the connection (`address_changed`): the owner changed the name. A code is refused at the exchange for the same reason.
   Account through `account_by_id`: active, approved, not a test account, same `generation`. Otherwise end the connection (`account_changed`).
3. App-wide switch.
4. `live_access(user, agent)` (`crates/modules/access/src/authority.rs:590`), which itself refuses guests when registration is not open, blocked people,
   stopped owners and inactive agents; then `admitted()`.
5. The level is not higher than the one the person allowed: the stored level still exists and the present one does not stand before it in the agent's order of levels (`capabilities.rs`, Operator first, Visitor last), and an account that was not an administrator still is none.
   Otherwise end the connection (`level_raised`): 401, so the client signs in again and the person sees the new level and the warnings. Line and chats stay. A lower level just goes on with less.
   `live_access.capability_level.outside_access` has this way on.
6. Caps (section 9). `admit_call` is separate and is called only for work that starts.

Then it gives the handler the app with `store = for_user` and `identity` set, and the connection, and calls `note_account`. After work started or ended the handler calls `wake`
(`webagent_engine::wake::notify(&app.control_dir)`, as root `src/wake.rs:5` does).

| Result | Answer |
| --- | --- |
| no, unknown, expired or ended token | 401 + `WWW-Authenticate` (with `error="invalid_token"` when one was sent) |
| token made at another address | 401, the same |
| app-wide switch off, no public address (`V3_PUBLIC_ORIGIN`), impossible short name | 404, with or without a token |
| `Origin` present and not `https://` | 403 |
| `Paused` by the level or the person's access | **403** "Outside access to this agent is switched off for you. Ask the agent's owner.", no `WWW-Authenticate`, so a client does not loop through sign-in |
| cap reached | 429 with `Retry-After`. Requests without a valid token count per caller address (`request_limits::outside_refused`), because hosted assistants share their addresses |

Two callers without an HTTP request use `still_open(app, connection_id) -> Standing` (steps 1 without a token, 2-5):
the **run's dispatch before each tool call and model call** (through `outside_allowed`, `direct-tools.md` 6.2), and **every open stream every 3 seconds**.
`carried_on(app, connection_id) -> Option<Connection>` is for work that starts later by itself (a notice, an automation): an open or paused connection gives itself; one that ended only because its 30 days were over gives the newest open connection of the same line; one that ended for any other reason gives none, and the work does not start. A stream also ends at token expiry.
`last_used_at` is written at most every 5 minutes per connection.
The app's Designer agent (`docs/designer-agent.md`) is never open to an outside agent: `rights` answers as for an agent the person may not use, so nobody can allow a connection to it and an existing one pauses.
Hidden chats (`designer_hidden`, `module_silent`) stay out of every session tool (R5): `in_scope` and `session_in_reach` in `abilities/Core/agent_management/tools/shared/orchestration.rs` answer as for an unknown id, for the app's own agents too (except the chat itself, and the sub agent of a silent chat that answers its parent), and `module_events` passes on no event of a `designer_hidden` chat, so no watch or automation follows one. Still to do with each protocol part that lists or reads chats (P1-P5).

## 7. Visitors

**Allowed when** registration is open **and** the Visitor level has this way on **and** the agent takes app visitors: Visitors chosen under Members & Access, and the shared link on with an owner's plan that allows
public visitors, or the app's own agent. The last three are exactly `guest_target(app, agent, true)` (`crates/modules/access/app/src/guest_rules.rs`; the consent page asks `guest_target_of`, the same rule on the store alone). A suspended owner and the Designer agent take none. Because it is the same rule,
`membership_from` (`crates/modules/access/src/membership.rs`) already gives such a guest the Visitor level: **no membership is written**, and turning visitors off
pauses these connections at the next call. An agent that takes visitors only through its website widget does not take outside-agent visitors; the Connections card says which setting to change (8.2).

`POST visitor {"request":"…","line":null}`: Origin check; `app.gate`; the rule above; then one of two paths.

- **New visitor**: the outside cap below; `create_outside_guest_account` in the agent's group of accounts (an ordinary guest whose account record has `outside_visitor: true`); `guest_entry_created`; `webagent_app_state::guest_created` (`crates/app-state/src/lib.rs:165`); then the code. These are the steps of the widget's
  `guest` (`src/api/embed.rs:1103-1167`) minus the membership. The answer sets the return cookie when the browser has none: `v3_outside`, 32 random bytes, HttpOnly, Secure, SameSite=Strict, path `/api/v3/oauth/consent`, 400 days. Only its SHA-256 is stored.
- **The earlier visitor** (`line` from `earlier_visitors`): the cookie's digest, agent, way and client must match a stored row whose guest still exists and is still a guest; then the code for that same guest. Nothing is created or counted.
  Otherwise 409 `{"error":"That earlier visit is no longer available. Start as a new visitor."}`

**One guest per connection (C4).** Later calls are known by the token alone, so any number of server addresses is one guest. There is never one guest for a product: another person has no such cookie and gets another guest.
The existing `v3_browser` id is not used as proof: it is kept in the guest log's details and a website widget may send its own (`src/api/embed.rs:1129`). A browser that lost its cookies, or another browser, is a new visitor.

**Counting.** Outside guests are not counted per address, per browser or app-wide. They have one cap per agent and day: the lowest of `visitors_per_agent_per_day`, the plan's ceiling and the agent's own "New guests per day" (`GuestTarget`).
They are written to the guest log with the outcome `admitted_outside`. The existing caps count only `admitted` (`crates/modules/accounts/src/guest_log.rs:119, 139, 163`), so app and widget guests are neither helped nor hurt, and an older release ignores these rows.
The general per-address request cap on `/api/` still applies to pressing the button.

**The agent's people limit.** An owner's plan allows a number of different people per agent in 30 days (`agent_users`, 20 on Free; `agent_admission` in `crates/modules/storage/host/src/requester_quota.rs`). Outside guests are not counted there and are not refused by it, or a stranger's outside agent could fill it with throw-away guests and shut out new members.
The guest's account record carries the mark (`LiveAccess::outside_visitor`), so a run the visitor starts by typing on the page behind a link takes no place either; the daily cap above is their limit. The number of people **at the same moment** and the owner's total of runs do count them, as they protect the server.

The guest's chats follow the agent's guest retention (30 days without use, by default). A direct tool call counts as use of its chat, though it writes no chat message (`direct-tools.md` 4.2). A guest is not removed while one of its connections is open, or ended less than 7 days ago, so renewing on day 30 finds the same guest. The guest clean-up (`src/api/accounts/guest_retention.rs:336`, next to `forget_visitor`) also ends the guest's connections and deletes their rows, tokens, links and pages (`kept_until` and `forget_guest` in `crates/modules/outside_agents/host/src/visitor.rs`).
A visitor who later registers in that browser does not take this guest over, since the browser never signs in as it.
**Consequence**: an outside agent running without any person needs a person once, in a browser, to press a button, and again every 30 days (same visitor, by the return cookie). Only a signed-in account can make a token that works longer ([tokens.md](tokens.md)).

## 8. The switches

### 8.1 Saved field
In `CapabilityLevel` (`crates/modules/access/src/capabilities.rs:13`):
```rust
#[serde(default, skip_serializing_if = "OutsideAccess::is_off")]
pub outside_access: OutsideAccess,
#[derive(Default)] #[serde(default, deny_unknown_fields)]
pub struct OutsideAccess { pub a2a: bool, pub mcp_agent: bool, pub mcp_tools: bool }
```
- All off in `Default` and in `refused()`. Not touched by `effective`, `follow_upper` or the ladder order check: a lower level may have a way that a higher one lacks.
- Saved by the existing `PUT /agents/{id}/capability-levels/{level}` (`src/api/ability_admin.rs:397`), with its authority check, revision and audit record. The body is the whole level, so no route is added.
- New custom levels copy another level at `web/pages/agent/members/levels.js`; the server forces the field off for a level id that did not exist, so the rule does not depend on the page.
- An administrator is not a level of its own. On each agent an administrator has the level that agent gives them (Operator on agents they own). Administrator tools need that level's `mcp_tools` switch.

### 8.2 Card on the Connections & Sharing page
The **Connections** card (`web/pages/agent/connections/outside-access.js`), after Shared conversations on the agent's Connections & Sharing page (`/agent/<name>/connections`), for people who manage the agent, for the level chosen in the page's save pill.
A switch is drafted until Save like the rest (`draft.js` names each change and sends the field only once a way is on). There is no card for the Designer agent.

- **Switches** (Ways to connect), all off at first: **Ask this agent (MCP)**, **Ask this agent (A2A)**, **Use its tools (MCP)**. The last one carries a warning: the assistant picks and runs the tools itself, also to
  change or send things; only for people you trust. For Operator, when the owner and the reader are administrators, it adds that administrators' tools are included.
- **Tool guard warning**, shown only while the guard is off for the level: "Critical tools run without asking" at this level, on this agent (its Task Progress setting) or "(set on <level above>)", with a **Change** link to the Abilities page. The card never changes that setting. A guard counts as `RuntimeLimits::meet` counts it.
- **Visitor level**: "Works without an account.", or, while visitors are not let in, "Visitors can't connect yet. Let them in under Members & Access." with a link to that page.
  While the agent takes no visitors, the page's picker does not open this level at all and says why ([web-chat-config.md](../web-chat-config.md), "Controls per member level").
- **App-wide switch off**: the card stays and says "Switched off for the whole app.", with a link to All Settings for an administrator and "Ask an administrator." for anyone else. Meanwhile a way can be switched off but not on, and no address is shown.
- **Links, all levels**: *This agent (MCP)* (`/agent/{short name}/mcp`), *This agent (A2A)* while that way is on, and, for the app's own agent only, *This app (MCP)* (`/mcp`). The app makes the short name; it changes when the agent is renamed. The app's own agent keeps its short name, normally the app's name in small letters. When no way is on for the level, the block says "Turn on a connection above first.". Each address has a Copy button, under the address at phone width.
- **Connected now, all levels**: the connections list (section 10) of everyone connected to this agent, the same at every level; its Cancel and Create a token act at once, apart from the draft.

The page's main read (`GET /agents/{id}/abilities`) carries what the card needs besides the level:
`outside_agents: {enabled, addresses: {common, mcp, a2a} | null, short_name, visitors, can_switch, administrator_tools}` (`crates/modules/outside_agents/host/src/card.rs`); `addresses` is null without a public https origin.

Members have the card **Connect your assistant** (`buildConnectCard` in `web/pages/agent/abilities/connect-assistant.js`) with the agent's own links on its **Permissions & Actions** page, only while their own level has a way on and the app-wide switch is on. While nothing is open to them the card is titled **Connected assistants** and shows only while they have a connection.
Its data is `outside_access: {addresses}` in `GET /agents/{id}/access-summary`: only the ways open to that person, absent when nothing is open.

**Short name** (the Dashboard's profile card, `web/pages/agent/dashboard/short-name.js`): shown with Copy, not typed. Saving another name for the agent, there or in the sidebar's menu, asks first, because the old links stop at once, the shared chat link included, and everyone connected through them has to connect again. Chats and website widgets go on: they use the agent's id.

### 8.3 App-wide switch and plan rule
`outside_agents.enabled` in `config/access/policy.json`, false at first; an administrator changes it in All Settings (`access.outside_agents.enabled`). The limits of the section are read from the same file and are not offered there;
keys and starting values are in section 3.2 of [interfaces.md](interfaces.md). Read by `Settings::live`; a missing or unreadable section means **off**.
**Plan rule: every plan.** The card says so, and that this use counts toward the level's limits and the owner's plan.

### 8.4 Switch off
Off means **paused**, not ended: calls get 403, streams close within 3 seconds, runs of the connection are refused at their next model or tool call, visitors cannot connect, handover pages refuse.
Back on within the 30 days, it works again without reconnecting. Nothing is hooked into the level save; everything reads the live value.
A call already running at that moment finishes, which is how access changes work today (`stop_runs_now`, `crates/app-runs/src/lib.rs:297`).

## 9. Limits

| What | Cap | Key |
| --- | --- | --- |
| Calls that start work (a message, a direct tool call) | `calls_per_minute` | connection. `admit_call(app, connection) -> Result<(), wait>` is called by the protocols part, which words the refusal |
| Any request with a valid token | `requests_per_minute` | connection |
| Open streams | 32, existing `stream_slot` (`request_limits.rs:292`) | person |
| `/oauth/*`, `/.well-known/*`, the public A2A card | existing per-address `api` cap | address: `per_address` (`request_limits.rs:179`) tests a small path list instead of `/api/` |
| `/mcp` and `/agent/*` without a valid token | the same cap, counted only on failure | address, because hosted assistants share addresses |
| Client document fetches and registrations | `setups_per_minute`, all callers together | app, `hit_shared` |
| Outside guests | own daily cap per agent | section 7 |

`/mcp` and `/agent/*` deliberately do not enter `per_address`. Counters live in memory and start at zero after a restart, like the existing ones. When the client address is unknown, only the app-wide counts apply; so one sender can use up
`setups_per_minute` and delay **new** connections for a minute at a time. Existing connections are not affected. This is an accepted risk to record under ANON-6.
Body size (2 MB) and the 30-second body timeout already cover all routes; registration and token bodies are capped at 16 KB.

## 10. Lists and cancel

Built (A7): `crates/modules/outside_agents/host/src/connections.rs`.

- **Manage account, "Connected agents"**: the component `web/components/connected-agents/`, also on the agent's own pages ([tokens.md](tokens.md), section 4), as a row in the group Account of `account-page.js`. Its list is headed "Account connections" there and "Agent connections" on an agent's page. Each entry: name; host with "(not checked)" when self-registered, or "By token"; then "way · whose" (the way in words with the agent's name, left out on the agent's own page; whose only for a person who manages the agent); then "Used <ago>" or "Not used yet" · "ends <date>[, or <date> if unused]" or "no end date"; **Cancel**. Paused entries say why, shortly ("Paused: switched off for the whole app.", switched off for the level, can't use the agent now; in the last case the agent has no name in the list).
  Left out for guests, and while outside agents are switched off and none is connected.
- A client the person stopped ([handover.md](handover.md), Stop) says so and has **Let it continue**, which uses the route of the chat in which Stop was pressed. It lets go every connection of that client with that agent.
- `GET` answers `{available, more, connections}` with the open and paused ones only, newest first, 100 at most (`more` says that there are older ones). Reading the list checks each one, so one whose basis is gone ends here too.
- `DELETE` answers `{"ended":true,"stopping":false}`, also when it had already ended; `stopping` is true when its running work could not be stopped at once and the minute pass tries again. Someone else's id is 404 "Connection not found", for an administrator too; whoever manages the agent cancels on the agent's page, by its own route. Both routes take a person's own sign-in only: guests, widgets, agent browsers and handover pages are refused.
- Confirm text: "Cancel <name>? It loses access now. Its running work and the automations it made stop. Chats stay." with **Keep it** and **Cancel connection**.
- Audit events `outside_connection_created` and `outside_connection_ended` (ids, way, reason, who; never a token) are added to `access_audit` (`crates/modules/access/src/repository.rs:127`).
- Connect notice: `Change::OutsideAgentConnected` (`crates/modules/accounts/src/sign_in_changes.rs:12`), written by the exchange. Its text is fixed, because the client's name is unverified; the name appears in the list.

**Cancel, `end(app, id, reason)`**
1. One transaction: `UPDATE … SET ended_at … WHERE ended_at IS NULL`, delete its token rows, audit. From here every check fails.
   The same transaction ends its handover links and pages.
2. `stop_work`: `stop_connection_runs` cancels the runs carrying this connection id, and `requests::end_for_connection` ends what they still ask the person for and closes it on their screen (`close_on_screen`). A person's Stop is no such request: it stays and holds the client when it connects again. An automation the connection made is paused when it is next due (`carried_on`).
   Then `close_chats` closes terminals, browser and host jobs of the line's chats (`stop_session_runs`), not while another connection of the line is open, and not in a chat where the person has unfinished work of their own. Cancel waits for the runs, not for this.
3. `stopped_at`. The minute pass (`service.rs`) does step 2 for every ended row without it, whatever ended it, writes `expired`, and prunes. So the runs of a connection that ended by itself, or was given up by its client, are stopped within about a minute; their next step is refused before that.

Today's stop functions select by account and agent only (`stop_runs`, :206), and stopping by agent would also stop the person's own chats. So `app-runs` has, since release H5b (Stop needed it first), `stop_connection_runs(caller, connections, cause)`, where `caller` is the app bound to the person's account. It ends the runs' background tasks too.
A write in progress goes to `recovery` as it does today, and is never repeated. The chats stay, readable and usable by the person in the app.

## 11. Restart, repeat, two at once, rollback

| Case | Result |
| --- | --- |
| Restart | Connections and tokens are in the database. The page's sealed request survives (same key). A cancel cut off between steps 1 and 3 is finished by the minute pass |
| Allow pressed twice | two codes; the unused one dies in 60 s; no connection without an exchange |
| Continue as visitor pressed twice | button disabled at once; a real double call makes two guests, both counted by the cap and cleaned up |
| Reconnect after 30 days | the same line: chats, requests and tasks usable again |
| Same code twice, at the same moment | the transaction lets one win; the other ends that connection. The client must sign in again (OAuth rule) |
| Same refresh twice within 60 s | both succeed; no sign-out from a lost answer. From the next refresh on only one of the two pairs lives |
| Cancel and refresh together | whichever commits first; the refresh re-reads `ended_at` inside its transaction, so no token outlives a cancel |
| Two connects at the cap | counted in the exchange transaction; the second gets `invalid_grant` with the reason |
| Password change, authenticator or passkey change, deactivation | generation changes (`second_factor.rs:178`, `access_records.rs:212`), all the person's connections end at their next use. A plan change does not; a raised role or level ends the connections of the agents concerned (section 5, step 5) |
| Agent deleted or stopped | paused by `live_access`; rows expire by date |
| Rollback, one release | The old release has no such addresses (404) and ignores the tables, the policy section and tokens. Forward again: connections work. A cancel is not possible meanwhile, but nothing answers either |
| Rollback past release A1 with a switch saved on | **Unsafe**: `CapabilityLevel` refuses unknown fields, so that agent's levels would not load. Hence A1 ships alone and early, and the rollback note says: switch all ways off first |
| Restoring an old backup | removed connections, tokens, links and pages return: the statements in `docs/restore-development.md` end them all before the start, as if the person had cancelled them, so nothing they began goes on. The minute pass stops the runs the backup held |

## 13. Not verified

- Nothing was run. No real Claude or ChatGPT connection was tried; their behaviour comes from their published pages and ChatGPT's client document, read on 2026-12-24.
- Which other clients use app-specific return addresses (`something://`) or lack `resource`. Those would be refused in v1. Cursor's page could not be read.
- Whether Cloudflare passes `/.well-known/*` and vendor server traffic to `/agent/*` unchallenged on the development domain.
- How clients present a plain 403 for a paused connection.
