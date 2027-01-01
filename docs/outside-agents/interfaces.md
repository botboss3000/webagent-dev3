---
status: current
summary: Shared names, settings, tables, addresses and crate interfaces of outside-agent access
covers: crates/modules/outside_agents/src/*, crates/modules/outside_agents/host-storage/src/store.rs, crates/modules/outside_agents/host-storage/src/standing.rs
---

# Outside agents: shared data model and interfaces

> **Live.** Part of the [overview](../outside-agents.md), which says what is built and links every other page.

Section 3 of the overview. `ENG` = `crates/modules/engine/src`, `CHAT` = `crates/modules/chat/host`.

## 3. Shared data model and interfaces

### 3.1 Names and types

| Name | Exactly |
| --- | --- |
| way | `a2a`, `mcp_agent`, `mcp_tools` |
| connection | one saved permission: person or guest, agent, way, client; 30 days, or as chosen for a fixed token |
| line | stays the same across a renewed connection: same person or guest, agent, way and client. `line_id` |
| ask chat / direct chat | a chat of the ways `a2a` and `mcp_agent` / of the way `mcp_tools` |
| `session.outside_agent` | `{connection_id, line_id, way, name}`, set by the server when the chat is made. `connection_id` moves to the connection of the newest ask or call in that chat; the rest never changes |
| `session.outside_origin` | the same fields, on a chat that a run with `run.outside` opened (`start_session`, `start_spawn`). Server only, no label |
| `run.outside` | `{kind, connection_id, line_id, way, client_name, client_host, journaled?, answers?}`, server only. `kind`: `ask`, `call` (one direct call), `child` (work such a run caused: sub-agents, opened chats, sent messages, automations, runs started by a notice in an ask chat). `way` is the way of the connection, also for `child` |
| `Connection`, `Standing` | `access-data.md` 4.1, with `line_id`. `Caller` = `Connection` + chat id, built in one place |

Level field (`crates/modules/access/src/capabilities.rs`): `outside_access: {a2a, mcp_agent, mcp_tools}`, all false, not written while all are false.

### 3.2 Settings: `outside_agents` in `config/access/policy.json`

A missing or unreadable section means off. Goes live without a release.

| Key | Start | Meaning |
| --- | --- | --- |
| `enabled` | false | app-wide switch |
| `connections_per_person` | 20 | open connections |
| `calls_per_minute` | 60 | started work, per connection |
| `requests_per_minute` | 120 | any request, per connection |
| `setups_per_minute` | 60 | registrations and client document fetches, all callers together |
| `visitors_per_agent_per_day` | 50 | new outside guests; the plan's ceiling and the agent's own cap still apply |
| `max_open_calls` | 10 | unfinished direct calls per connection |
| `answer_wait_seconds` | 45 | how long a call waits before "still working" |
| `resend_seconds` | 60 | a repeated writing call gets the stored result |
| `burst_gap_minutes`, `burst_max_minutes` | 10, 60 | direct calls that count as one message (question 6) |
| `burst_max_calls` | 100 | calls in one such message where neither the level nor the owner's plan sets a step limit; where one does (Free 100, Plus 500), that number counts |
| `result_max_chars` | 45000 | longer results come in parts. Claude Code puts a result over 50,000 characters into a file |

### 3.3 Tables

| Table | Database | Release | Detail |
| --- | --- | --- | --- |
| `outside_connections`, `outside_tokens` | `app.db` | A3 | `access-data.md` 4.2 |
| `handover_links`, `handover_pages` | `app.db` | H3 | `handover.md` 3.3 |
| `outside_ask` | `app.db` | P1 | `protocols.md` 10.2 |
| `outside_task` / `outside_callback`, `outside_delivery` (exist) | `app.db` | P4 / P7 | same |
| `person_requests` | the person's own | H1 | `handover.md` 3.1 |
| `outside_messages` | the person's own | H1 | `handover.md` 3.4 |
| `outside_calls` | the person's own | R5 | `direct-tools.md` 4.2 |

All are `CREATE TABLE IF NOT EXISTS`, so older releases ignore them. `outside_connections.unused_after` was added on 2026-12-28 and is empty on older rows. One existing table gets one column with a default: `requester_run_slots.outside`, added like `queue_level` was (`requester_quota.rs`). Tokens are stored as SHA-256 only. No chat text, link or key is readable in `app.db`.

### 3.4 Addresses

| Address | For | Release |
| --- | --- | --- |
| `/mcp`, `/agent/{short name}/mcp`, `/agent/{short name}/a2a` | a connection made at that address; for MCP it says whether it asks the agent or uses its tools | P2, P3, P5; short names and `/mcp` 2026-12-26 |
| `/agent/{short name}/a2a/.well-known/agent-card.json` | public; the agent's name and description are in it only when visitors may use A2A there, otherwise after sign-in | P5 |
| `/.well-known/oauth-protected-resource/{path}`, `/.well-known/oauth-authorization-server`, `/oauth/{token,revoke,register}` | anyone | A4 |
| `/oauth/authorize`, `/api/v3/oauth/consent/{preview,icon,approve,visitor}` | the person's browser | A5, A6 |
| `/api/v3/agent-names/{short name}` | the agent of a shared chat link (`/agent/{short name}`; it opens the person’s newest chat with that agent, or an empty one): anyone, for agents that take visitors; otherwise anyone signed in (the chat itself decides who may use the agent) | 2026-12-26 |
| `/api/v3/outside-connections` (own list, cancel) | the person's sign-in | A7 |
| `/api/v3/outside-tokens`, `…/ways/{short name}`, `…/{id}/replace`; `/api/v3/outside-agents/agents/{agent}/connections` (list of one agent, cancel) | the person's sign-in; `tokens.md` 5 | 2026-12-28 |
| `/handover`, `/api/v3/handover/{inspect,visit,open,waiting}` | holder of a link | H3, H4 |
| `/api/v3/outside-agents/chats/{sid}/continue` | the person | H5b |
| `/api/v3/outside-agents/chats/{sid}/icon`: the picture of the chat's app, for the page behind a link | the person | after P8 |

Every address gets its row in `src/api/credential_routes.rs`. An outside connection is accepted on `/mcp` and `/agent/...` only.
Short names live in `agent_short_names` in `app.db` (`crates/modules/storage/src/agent_short_names.rs`): up to 30 characters of the agent's name in lowercase letters, digits and single hyphens, a hyphen, and 6 random characters without vowels and look-alikes (8 after three taken names in a row). Storing the name is what proves it is free. The app's own agent is `webagent`. `PUT /models/agents/{id}/identity` with another `name` makes another short name and answers `links_ended`. Deleting an agent frees none of its names.

### 3.5 Completion of a request to the person (F1, all chats)

One small new crate, `crates/modules/chat/person_requests` (package `webagent-person-requests`), owned by chat. It depends only on `webagent-host-core` and `webagent-chat`; credentials, Git, browser and storage code call it.
It is not put into `webagent-host-core`, whose own rule is "No module host code lives here" and which nearly every host crate is rebuilt from. H1 later adds its tables to the same crate.

```rust
/// Put a panel in the chat's one slot, in the caller's transaction. `state` names the run that asked.
pub async fn open_panel_in(tx, store, sid, state: &Value) -> Result<Opened>;   // Opened | Kept (a waiting request was left in place)
/// The same in a transaction of its own, for callers that have none.
pub async fn open_panel(store, sid, state: &Value) -> Result<Opened>;
/// Clear the slot when it still holds `request_id`, and stage the outcome notice, in the caller's transaction.
pub async fn close_panel(tx, store, sid, request_id, outcome: Outcome, reply: &str) -> Result<bool>;
```

- **What counts as waiting:** only the panels `credential`, `access_grant` and `site_allow`. A new one of these replaces a waiting one, which ends as "replaced" with its notice, in the same transaction. The slot's other users, `set_app_view` (a page request, 120 s) and `delegate_to_agent`
  (the card "handoff"), overwrite the slot silently today. From F1 on they leave a waiting request in place: `set_app_view` answers "The person has an open request in this chat; the page was not changed.", and the delegation itself goes ahead without the card. Replacing one of *them* is silent.
  `delegate_to_agent` writes inside an open transaction (`crates/store-host/src/session_messaging.rs:215-262`), so it uses `open_panel_in`.
- The notice is an ordinary document `background_notice:{sid}:request:{request_id}` with the fields finished host requests use (`crates/modules/administration/host/api/host_admin.rs:313`), plus the id of the run that asked. `deliver_notices` (`CHAT/session_messaging.rs:862`) already
  delivers such a document once, starts an idle agent or joins a running one, survives a crash, and tries again when admission is refused. No new table or delivery code. After the commit the handler calls the existing wake.
- Outcomes and their text; the value is never in it:
  "The person entered the credential NAME. It is stored; its value is not shown to you." / "The person allowed Git access to REPOSITORY." / "The person allowed HOST." / "NAME was already saved." / "The person removed the access." /
  "The person closed the request for NAME without answering. Do not ask again unless they bring it up." / "Another request took its place. Ask again after that one is answered, if you still need it."
- **Messages left.** The run that goes on belongs to the message that led to the request. So for these notices the message count is not checked (`enforce_turn_limits`, `CHAT/api/message_admission.rs:722`) and nothing is counted; access, plan and daily usage are still checked. Otherwise a person who used
  their last message would save a credential and nothing would happen, which C2 forbids. **So that this is no free loop** (ask, close, ask again), the new run starts with the step count of the run that asked: together they get the steps of one message (`run_limit_pause`, `ENG/workflow.rs:116`). The person can press Continue after that, as today.
- Forms: an answer already starts the agent, as the person's own message. A dismissed form stages the notice instead of the note that waits for the next message. Dismissed choice buttons stay as today: they are suggestions the agent does not wait for.
- Help requests: taking or ending one (`crates/modules/chat/host/storage/staff.rs`) stages the notice next to the person's notification.
- Git and website: the grant is saved first, then the panel is closed. A crash between leaves the panel open; pressing again gives the same result. "Remove access" (`DELETE /git-hosts/grants/{id}`) does not close its panel today: the card sends its chat and request id along, and the route closes that panel when its grant is the one removed.
- In a direct chat (H2) no notice is staged, because no model reads it: the outcome becomes the result of the waiting call.

### 3.6 Interfaces between the crates

| Function | Given by | Used by |
| --- | --- | --- |
| `outside::bearer`, `still_open(app, connection_id)`, `carried_on(app, connection_id)` (row 26 of 2.2), `admit_call(app, connection)`, `visitors_allowed(app, agent, way)`, `end(app, id, reason)` | access | protocols, run, handover |
| `outside_allowed(run, access)`: the live check of a run with `run.outside`, by its kind and its own `way` (R3) | run | engine, approval route |
| `outside_tools(app, caller)`, `start_call`, `wait_call` | run | protocols (P3), access (A7) |
| `open_in`, `settle_in`, `sync_run_in`, `approval_outcome` | requests | engine storage, chat, panels |
| `task_view(store, run_id)`, `open_request(run_id)`, `link_for(request, new)`, `open_continue(connection)`, `end_for_connection(id)` | handover | protocols, access |
| `ChatPort` (`open_chat`, `send`, `admitted`, `stop_run`, `store_file`) | protocols defines it, root implements it in `CHAT/api/outside_port.rs`, because the chat code is not a crate | protocols |
| `stop_connection_runs(caller, connections, cause)` in `crates/app-runs`: cancels every unfinished run with one of those connections in `run.outside`; `stop_ended` uses it when a connection ends. `held(store, tx, connection)` in `/host`: the request that holds a stopped client. `messages::take(store, sid, answer)` in `person_requests`: what the person typed | handover (H5b) | access (A7), run (R5) |
| `start_call(app, tools, from, chat, tool, args)`, `wait_call(app, from, run, seconds, offset, answer)`, `cancel(app, tools, from, run, answer)` in `/run`; the list of tools is `Tools.offered(app, from, chat)`, the chat of a conversation label `Tools.chat` and `Tools.open_chat`, all in `CHAT/api/outside_calls_port.rs` | run (R5) | protocols (P3) |
| Removing the call-backs of a connection that ends: two triggers on `outside_connections` (`protocols.md` 10.2), so nobody calls anything | protocols (P7) | access |
| `https::read` and `https::post`: one https request to a checked, pinned public address | `/host`, so that the crates below `platform` do not wait for an https library | client documents (A4), call-backs (P7), session call-backs |

New crates: `crates/modules/chat/person_requests` (F1), and `crates/modules/outside_agents` (rules) with its `/host-storage` (connection records and the live check, which the chat and automation code also use), `/host` (sign-in, handover pages), `/run` and `/protocols`. Root only merges routers, implements `ChatPort` and starts two services.
