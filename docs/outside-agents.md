---
status: current
summary: Outside agents use a WebAgent agent over MCP and A2A - overview, decisions, releases
covers: crates/modules/outside_agents/src/*, crates/modules/outside_agents/host/src/lib.rs, crates/modules/outside_agents/host/src/service.rs, crates/modules/outside_agents/host-storage/src/store.rs, crates/modules/outside_agents/host-storage/src/standing.rs, crates/modules/access/src/outside_access.rs, config/access/policy.json
---

# Build plan: outside agents use a WebAgent agent (MCP and A2A)

Approved by the user on 2026-12-24 for building in small releases. **All parts are live. The switch for the whole app is off until the user turns it on**, except while a test runs. Each release marked its row in section 6 when it was done.
Clients that work: section 7.1. Statements about the app were checked by reading source at `9deb54c68` and `30a753214`, not by running it.

| Document | Holds |
| --- | --- |
| [security.md](outside-agents/security.md) | **Read first.** Every known security issue, how the plan handles it, the stronger method where that is not enough, and what must be settled before switching on |
| [access.md](outside-agents/access.md) | sign-in, consent page, connections, visitors, switches per level |
| [direct-tools.md](outside-agents/direct-tools.md) | running the agent's tools for an outside caller, with the table of every writing tool |
| [handover.md](outside-agents/handover.md) | requests to the person, the link, its page, typed messages, stop |
| [protocols.md](outside-agents/protocols.md) | the MCP and A2A endpoints and call-backs |

Where they differ, this overview wins over the four parts. Folders: `ENG` = `crates/modules/engine/src`, `CHAT` = `crates/modules/chat/host`.

## 1. What gets built

**First, a fix for the app itself.** Today, after you save a credential, the card says "Tell the agent to continue" and nothing happens until you write. After the first release, saving or refusing a credential, Git access, website access, a form or a
help request finishes the waiting action like a background task: the agent is told the outcome and carries on by itself, in every chat.

**Then, three ways for an outside agent** (Claude, ChatGPT, a client's own agent) to use one of your agents. Each is a switch per capability level on the agent's Abilities page, all off at first:

1. **Ask this agent (MCP)**: it sends messages, your agent does the thinking and answers.
2. **Ask this agent (A2A)**: the same, for software that speaks A2A, with call-backs.
3. **Use this agent's tools directly (MCP)**: the outside agent does the thinking and runs the tools the level has, with their guidance. The app's own model is not used.

The person connects once in the browser: signs in (or presses "Continue as visitor"), sees what is allowed, presses Allow. A connection lasts 30 days and can be cancelled at any time. It also ends when the person's rights on that agent are raised, so more power always needs a new Allow. Each visitor connection is one guest, whatever addresses the outside agent
calls from, and the same browser gets the same guest back after a reconnect.

**When a person is needed**, the outside agent gets a link to hand over. It opens a small page with the approval, credential or form ready, and from there the whole chat. A form or choice is shown inside the outside agent itself where it can do that. The person can read, answer, type and stop; Stop ends this outside agent's open work for that person with this agent, in all its chats, and refuses new work from it until the person lets it continue. The link works once, for an hour. A member's or operator's link asks for their own
sign-in; a visitor's link is enough by itself. The outside agent can never approve through its connection, and never sees a credential.

**What asks you first** is the app's one existing rule: the execution mode, plus tools marked `critical` in their `tool.json` while the Tool guard (Abilities page, Runtime section) is on for the level.
**Stated plainly: the Tool guard is off today for the Operator level of the default agent. Your own outside agent in Auto mode would be asked nothing, not even for a source publish** (question 1).

Chats of outside agents are in your normal chat list with the agent's name on them. Use counts against the same allowance as the person's own chats, with a speed cap on top.

## 2. Decisions

### 2.1 Agreed with the user

| Topic | Decision |
| --- | --- |
| Ways in | A2A to the agent, MCP to the agent, MCP to its tools; one switch each per capability level, all off at first. MCP and A2A only, no protocol of our own |
| Direct tool use | opens every tool the level has, administrator tools included for administrators; no switch per ability or tool |
| Approvals | the agent's execution mode decides; critical tools as in C1 |
| Link of a visitor | the link alone is enough. A credential may be entered there, with a warning above the field |
| Link of a member or operator | that person's own sign-in; the connection itself can never approve |
| Link life | one hour, one use; a new one can be asked for while the request waits |
| Page behind the link | only what waits, in the look of the connect page, and a link to the full chat, where the person can read, type and stop |
| Connection | 30 days, then reconnect; the person can cancel it at any time |
| Call-back address (A2A) | must return a code first; private networks blocked; the final answer is included |
| Discovery | public only when the agent allows visitors, otherwise after sign-in |
| Limits | the person's own allowance and payer, plus a cap on calls per minute |
| Chats | in the normal list, labelled with the outside agent's name |

Corrections by the user (they win over everything else):

- **C1. Critical tools** are the ones marked `critical` in their `tool.json`, governed by the Tool guard switch (Abilities page, Runtime section) of the caller's level. Guard on: a critical call from outside always waits for the person. Guard off: it follows the mode like any other tool. No second list for outside agents.
- **C2. A credential or other request to the person finishes like a background task**: saving or refusing it completes the waiting action and the agent carries on by itself, in the app's own chats too.
- **C3. Tools and their guidance are open** to whoever the level allows. A tool is left out only when it cannot work outside the app. The agent's own instructions are not sent unasked.
- **C4. One anonymous user per outside-agent connection**, whatever addresses it calls from. Never one for everybody who uses the same product.

### 2.2 Contradictions between the designs, settled

| # | Point | Settled | Why |
| --- | --- | --- | --- |
| 1 | When a critical tool asks | `guard_mode` and `apply_guard` as they are (`ENG/runtime/critical_guard.rs:74, 102`). An outside call never counts as asked for by the person, and no model judges it. Guard off or "record": the mode decides, the call is recorded | C1 |
| 2 | Exempting `request_credential` and `request_site`, which are critical | No exemption. With the guard on the person approves and then answers, on the same open page | one rule |
| 3 | Tools left out | Nine that cannot work outside: `background_calls_read`, `background_calls_cancel`, `recall_compacted`, `context_assets`, `set_app_view`, `remember_automation_state`, `prebuild_audit_task_view`, `prebuild_audit_verdict`, `prebuild_audit_dispute_result`. Reasons: `direct-tools.md` 11 | C3 |
| 4 | Guidance | The ordinary `load_skill` and `list_skills`. `load_skill` returns the full text to an outside run; today it may answer only "already supplied" | C3 |
| 5 | Switching to Auto from outside | Needs nothing new: the engine always asks for it (`ENG/runtime/run.rs:2724`) | read in code |
| 6 | Scripts as a way round an approval | Needs nothing new: a script step is a reading tool or `browser_input`, never a critical tool (`crates/modules/abilities/src/scripts.rs:94`). A test keeps it so | read in code |
| 7 | What follows an answered panel | One completion path for all chats, built first (F1). Ask chats: the agent runs on. Direct calls: the waiting call ends with the outcome. The run that goes on belongs to the message that was already counted, also when no messages are left (3.5) | C2 |
| 8 | Second panel while one waits | A second request to the person replaces the first, everywhere; the first ends as "replaced" and is reported. No refusal, no queue. A page request (`set_app_view`) or the handover card of `delegate_to_agent` is no request to the person: it never replaces one and never causes a notice | same rule in every chat |
| 9 | Which id the outside agent gets | The ask id or the direct call's run id. The id in `person_requests` stays inside. One `check_request`, built by the protocols part | a caller told "still running" has no other id |
| 10 | Names of the ways | `a2a`, `mcp_agent`, `mcp_tools` | one spelling |
| 11 | Place of the settings | Section `outside_agents` in `config/access/policy.json`; no new file | an older release keeps an unknown section (test `saved_policy_extensions_survive_validation`) |
| 12 | Waiting asks hold a run slot | They give it back while they wait for the person, and take it again when the answer arrives. The chat itself stays blocked by its unfinished run. No separate limit on open asks: the person's runs at once, the agent's people at once and the owner's total apply as to any chat | a waiting ask would otherwise block the owner's other members and visitors for up to 24 hours (`requester_quota.rs`, owner total: 2 on Free) |
| 13 | Speed cap | Counted once, by `admit_call`, 60 a minute. `check_request` counts only as a request | was counted twice, 30 and 60 |
| 14 | MCP before 2026-07-28 | Plain text with the link; no error -32042 | the endpoint is stateless and cannot know what the client declared |
| 15 | MCP task without URL elicitation, or a visitor | The task completes with the text and link. Visitors never get URL elicitation; a form or choice is shown inside the outside agent to everyone, as it holds no link (user, 2026-12-27) | that form forbids links that already carry access |
| 16 | Links per request | 24. Over A2A a read makes a new link when the last one ran out, or was opened at least 5 minutes ago while the request still waits | A2A clients poll for up to a day and cannot ask for a new link |
| 17 | Message to a busy chat | Refused as "busy", never queued | it could slip into the person's own run |
| 18 | Whose chats | Chats, asks and calls belong to the **line** (3.1), rights to the connection | C4 |
| 19 | Proof of a returning visitor | A new secret cookie `v3_outside`, not `v3_browser` | the `v3_browser` id is kept in the guest log's details, and a website widget can send its own (`src/api/embed.rs:1129`) |
| 20 | Counting new outside guests | Outcome `admitted_outside`, own cap per agent and day | existing caps count only `admitted` (`crates/modules/accounts/src/guest_log.rs:119, 139, 163`) |
| 21 | Same direct call sent twice | "Same" includes the chat; the optional `_conversation` label picks the chat | two customers of one business must not share a result |
| 22 | Saved approvals ("Remember") | Do not count for outside runs and are not offered | the present rule for runs another agent's message started (`ENG/runtime/policy.rs` ~294) |
| 23 | Website access | The outcome is a background notice, no longer a message in the person's name | C2; one path |
| 24 | How far Stop reaches | All ways and chats of that client, for this person and agent, until "Let NAME continue" | a caller could otherwise go on in a new chat a second later |
| 25 | Work that starts later: automations, watched chats, notices | Carries the mark of the outside agent that caused it (`run.outside`, kind `child`): critical calls are never taken as the person's wish, and the work ends with the connection | `watch_sessions` is not critical and may run for 30 days; the guard's model would read its stored text as the person's task (`crates/modules/actions/host-storage/src/storage.rs:343-362`) |
| 26 | A connection whose 30 days are over, and one that was cancelled | Later work goes on under a renewed connection of the same line. After a cancel it does not | the person proved again who they are; a cancel is a "no" |
| 27 | `decline` from an MCP client | Like `cancel`: the request stays open. Only `cancel_request`, `tasks/cancel` or the person in the app ends it | Claude answers `decline` by itself when it cannot show the request |

### 2.3 Provisional, by the planning session

- Every plan may use the feature. A lower level may have a way that a higher one lacks. App-specific return addresses (`something://`) are refused in the first version.
- **A2A is served in version 1.0 only, and the app gives out no client ID and secret.** Gemini Enterprise speaks 0.3 and asks for a client ID and secret; Copilot Studio asks for both and documents the 0.3 method name. Neither can connect (question 9).
- **Visitors can connect only to an agent that its shared app link opens to them** (Members and access: Visitors chosen and Share a WebAgent link on; the app's own agent needs no link). An agent that takes visitors only through its website widget does not qualify. The Abilities card names the setting.
- **Short names (user, 2026-12-26).** Every agent has a unique short name in its links, made from its name when it is created and changeable under Identity, Profile. The addresses with the agent's id and the separate address for tools are gone. After a change the links with the old name lead nowhere at once and their connections end; a name an agent once had is never given to another agent.
- **One common address (user, 2026-12-26).** `/mcp` names no agent: the person looks for it on the connect page. An agent is found there by strangers only when its owner switched on **Can be found by name** (Abilities page, off at first), and by people who are not signed in only while it also takes visitors. Whoever already belongs to an agent finds it after signing in.
- **Ask or tools is chosen on the page (user, 2026-12-26)**, not by the address, and only when both MCP ways are open to that person; **Ask this agent** is preselected. The choice is part of the connection. A2A has its own address and no common one.
- **Only the person sees and cancels their connections** (Account page). An agent's owner uses the level switch, or removes the member; an administrator uses the app-wide switch. The lists for owners and administrators in the first draft were not agreed, so they are left out.

## 3. Shared data model and interfaces

### 3.1 Names and types

| Name | Exactly |
| --- | --- |
| way | `a2a`, `mcp_agent`, `mcp_tools` |
| connection | one saved permission: person or guest, agent, way, client, 30 days |
| line | stays the same across a renewed connection: same person or guest, agent, way and client. `line_id` |
| ask chat / direct chat | a chat of the ways `a2a` and `mcp_agent` / of the way `mcp_tools` |
| `session.outside_agent` | `{connection_id, line_id, way, name}`, set by the server when the chat is made. `connection_id` moves to the connection of the newest ask or call in that chat; the rest never changes |
| `session.outside_origin` | the same fields, on a chat that a run with `run.outside` opened (`start_session`, `start_spawn`). Server only, no label |
| `run.outside` | `{kind, connection_id, line_id, way, client_name, client_host, journaled?, answers?}`, server only. `kind`: `ask`, `call` (one direct call), `child` (work such a run caused: sub-agents, opened chats, sent messages, automations, runs started by a notice in an ask chat). `way` is the way of the connection, also for `child` |
| `Connection`, `Standing` | `access.md` 4.1, with `line_id`. `Caller` = `Connection` + chat id, built in one place |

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
| `outside_connections`, `outside_tokens` | `app.db` | A3 | `access.md` 4.2 |
| `handover_links`, `handover_pages` | `app.db` | H3 | `handover.md` 3.3 |
| `outside_ask` | `app.db` | P1 | `protocols.md` 10.2 |
| `outside_task` / `outside_callback`, `outside_delivery` (exist) | `app.db` | P4 / P7 | same |
| `person_requests` | the person's own | H1 | `handover.md` 3.1 |
| `outside_messages` | the person's own | H1 | `handover.md` 3.4 |
| `outside_calls` | the person's own | R5 | `direct-tools.md` 4.2 |

All are `CREATE TABLE IF NOT EXISTS`, so older releases ignore them. One existing table gets one column with a default: `requester_run_slots.outside`, added like `page_event` was (`requester_quota.rs:208`). Tokens are stored as SHA-256 only. No chat text, link or key is readable in `app.db`.

### 3.4 Addresses

| Address | For | Release |
| --- | --- | --- |
| `/mcp`, `/a/{short name}/mcp`, `/a/{short name}/a2a` | a connection made at that address; for MCP it says whether it asks the agent or uses its tools | P2, P3, P5; short names and `/mcp` 2026-12-26 |
| `/a/{short name}/a2a/.well-known/agent-card.json` | public; the agent's name and description are in it only when visitors may use A2A there, otherwise after sign-in | P5 |
| `/.well-known/oauth-protected-resource/{path}`, `/.well-known/oauth-authorization-server`, `/oauth/{token,revoke,register}` | anyone | A4 |
| `/oauth/authorize`, `/api/v3/oauth/consent/{preview,agents,icon,approve,visitor}` | the person's browser | A5, A6 |
| `/api/v3/agent-names/{short name}` | the agent of a shared chat link (`/app#/chat/{short name}`; it opens the person’s newest chat with that agent, or an empty one): anyone, for agents that take visitors; otherwise anyone signed in (the chat itself decides who may use the agent) | 2026-12-26 |
| `PUT /api/v3/models/agents/{id}/short-name`, `POST …/short-name/check`, `PUT …/findable` | whoever manages the agent | 2026-12-26 |
| `/api/v3/outside-connections` (own list, cancel) | the person's sign-in | A7 |
| `/handover`, `/api/v3/handover/{inspect,visit,open,waiting}` | holder of a link | H3, H4 |
| `/api/v3/outside-agents/chats/{sid}/continue` | the person | H5b |
| `/api/v3/outside-agents/chats/{sid}/icon`: the picture of the chat's app, for the page behind a link | the person | after P8 |

Every address gets its row in `src/api/credential_routes.rs`. An outside connection is accepted on `/mcp` and `/a/...` only.
Short names live in `agent_short_names` and the search switch in `agent_findable`, both in `app.db` (`crates/modules/storage/src/agent_short_names.rs`): 3 to 40 characters, lowercase letters, digits and single hyphens, at least one letter; some names are reserved; 20 names in all per agent. Deleting an agent frees none of its names.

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

## 4. The parts

- **Requests to the person (F1).** Section 3.5. No design file.
- **Access.** Sign-in, consent page, connections, visitors, switches, lists: `access.md` 1-10. A run's rights are read live at each step, so ending a connection or switching off works at once. For all three ways the consent page states whether the Tool guard is on, and warns an administrator: by asking the agent, a caller reaches the same tools as by calling them.
  A new visitor's browser gets the `v3_outside` cookie (32 random bytes, HttpOnly, Secure, SameSite=Strict, only its digest stored). Later the page offers "Continue as the visitor you were". Another browser is another guest: **there is never one guest for all users of a product.**
- **Run.** Direct calls: `direct-tools.md` 4-13. Each call is one short run that starts at the tool step and can never reach a model, with three barriers in the engine. An ask and the work it causes are ordinary model runs, with the ordinary checks plus the live check of their connection. Approvals, ledger, repeat guard, recovery and limits are the app's own. Section 14 there lists every
  administrator and writing tool with what it does in Auto.
- **Handover.** Stored requests, links, page, label, typed messages, stop and continue: `handover.md` 3-12.
- **Protocols.** The three endpoints, waiting for the person, call-backs: `protocols.md` 1-13. Hand-written, no new library.

**A business that serves many people over one connection** is one person or one guest here, with a separate chat per conversation. The app keeps apart the chat history, attached files, approvals and what a link shows. The business must keep apart itself: which chat id,
label, request id and link belongs to which customer. Shared by the whole connection: **stored credentials**, notes, saved files, tools that read other chats, and all limits. Where customers enter their own credentials, it needs one connection per customer.
Stop, pressed by any one of them on the handover page, holds the whole connection. A visitor connection is therefore meant for **one person's assistant**; a business signs in with an account, or makes one connection per customer (question 3).
`docs/outside-agents.md` says this (`protocols.md` 5.3).

## 5. Security rules and how each is proven

Each is a test in the build unless stated. Full lists: `access.md` 12.1, `direct-tools.md` 13, `handover.md` 11, `protocols.md` 12.

| Rule | Proof |
| --- | --- |
| The connection opens nothing else in the app | its credential kind against every route row: refused everywhere but at the address it was made at |
| It can never approve or enter a credential, and it answers a form only with what its person filled in inside it, marked as such (`protocols.md` 6.2) | the handlers refuse the kind; such an answer is not the person's own request for the Tool guard; after `check_request`, elicitation "accept", a task update and a chat message saying "approved", the row still waits and the tool did not run |
| Critical tools follow the one rule | every tool with `critical: true`: guard enforcing gives a card in Ask, Auto and custom modes, single and parallel; guard off or record follows the mode, is recorded, 0 model calls. The same for a watch made with `watch_sessions` from an ask chat and from a chat the ask opened |
| A direct call never uses the app's model | the test provider counts 0 calls over success, refusal, card, restart and cancel; reading a model key for such a run is an error |
| Rights are live | switch off each of app switch, level switch, connection, account, membership, ability, tool: before start, while a card waits, between approval and execution, for each kind (`ask`, `call`, `child`) and way. Nothing runs; streams close within 3 s |
| Work caused earlier ends with the connection | an automation, a watched chat, and one notice of each source in an ask chat, with the connection cancelled first: no run starts. With the 30 days over: no run until the person connected again |
| More power needs a new Allow | a member made Operator or administrator: the next call gets 401, and the consent page shows the new level and the warning |
| Stop is not passed by a new chat | after Stop: a call without a chat id, with a new label, over another way and in another chat are all refused until "Let NAME continue" |
| Waiting costs others nothing | an owner's total of 2 and two visitor asks waiting for approval: a member's message still starts; the approved ask takes its place in line again; no second run starts in the waiting chat |
| One message buys one message's work | call number (step limit + 1) of a burst starts a new counted message; ask, close, ask again stops at one message's steps; a guest with no messages left who saves a credential still sees the agent go on |
| Strangers never meet | two guests of the same product, two accounts, two clients of one account: every read answers "unknown", in the same words as for a made-up id |
| One guest per connection | three addresses, one guest; a reconnect with the cookie returns the same guest and chats; another browser, client, agent or a forged line does not |
| Conversations of one connection stay apart | the same call under two labels gives two runs in two chats; a link never shows the other chat |
| A secret stays inside | a marker credential, saved during an in-app chat, an ask and a direct call, appears in no notice, result, stream, call-back, log or event |
| Links are single use and not logged | 20 parallel tries give one opening; the token is gone from the address bar; marker search over logs and the raw `app.db` |
| A person's link shows nothing without sign-in | `inspect` and `open` for an account link return no name, need or chat text |
| A visitor link says where a secret goes | the credential and Git forms on that page show the sentence of `handover.md` 6.2 above the field, at both widths |
| Nothing runs twice | 20 identical calls at once give 1 run; a crash between each pair of steps; a lost answer sent again |
| Call-backs reach no private network or stranger | private, mapped and mixed addresses, redirects, a name that changes its address; no delivery before the code came back |
| Guidance is what the level allows | the list equals the in-app list minus the nine named tools; `load_skill` refused for an ability that is off; the agent's instructions appear only through a tool the level has |
| A lost phone or changed password ends access | a changed account generation ends every connection at its next use |
| A stolen refresh token shows itself | two refreshes within 60 s, then both chains refreshed: the connection ends as `token_reuse` |

`docs/security-spec.md` gets the new rules and the accepted risks of section 9, in the releases that make them true.

## 6. Releases

Each is one broker task, reviewed, with its checks passed on unchanged inputs. All of them except F1 change nothing for users until the app-wide switch and a level switch are on. "Rollback: plain" = the older release ignores what was added.
No release waits for a live test, and none needs an idle app or a place ahead of others in the queue. New crates add one line each to the root `Cargo.toml`; when two tasks collide there, only those lines are redone.

| # | Scope | Main files | Tests | Finished when | Needs | Rollback |
| --- | --- | --- | --- | --- | --- | --- |
| **F1** ✅ done | Requests to the person finish by themselves, in the app's own chats | new `crates/modules/chat/person_requests`; `crates/modules/abilities/host/{vault.rs,storage/src/vault.rs}`; `request_credential.rs`, `set_app_view.rs`; `src/api/git_hosts.rs`; `git_hosts/host`; `browser/host/browser.rs`; `storage/host/src/base_task.rs`; `crates/store-host/src/{session_messaging,followup_queue}.rs`; `CHAT/session_messaging.rs`, `CHAT/api/message_admission.rs`; `CHAT/storage/shared_chat.rs`; `web/chat/core/chat-action-panel.js:197, 233, 311`; the request tools' skills; docs | per kind: save, refuse, replaced, already saved, pressed twice, crash after commit, restart; agent idle and running; **guest with no messages left: delivered**; ask-close-ask ends at one message's step limit; `set_app_view` twice, before and after a credential request: no notice, the open form stays; `delegate_to_agent` still commits; no secret in the notice | in a test chat, saving a credential starts the agent's next step without a message | - | plain; staged notices are ordinary ones |
| **F2** | Dropped: the user wants no further `critical` marks for now (question 2) | - | - | - | - | - |
| **A1** ✅ done | Level field and settings section, no reader. **Alone and early.** The section is not written to `policy.json` and not offered in All Settings until something reads it | `crates/modules/access/src/{outside_access,capabilities,configuration}.rs`, `config/access/policy.settings.json` | saved levels byte-equal; missing or broken section is off | live, levels unchanged | - | plain while no switch is on; **once one is on, switch all ways off first**: older code refuses the unknown field and that agent's levels would not load |
| **A2** ✅ done | Credential kind of a connection; five handlers refuse it | `crates/modules/access/src/identity.rs`, the five handlers | kind against every route | existing sign-in tests unchanged | - | plain |
| **R1** ✅ done | Two moves without behaviour change: list of offered tools, message-count functions | `ENG/runtime/offered.rs`, `webagent-app-access` | tool list byte-equal over levels and modes | a normal chat shows the same tools | - | plain |
| **R2** ✅ done | Engine rules for outside runs, **by kind**. `call`: never a model, stopped means cancelled. All kinds: critical by the guard, ledger origin, the live check beside or in place of the model grant; without R3 that check says no (design R2 and R3) | `ENG/runtime/{outside,run,batch,mod,policy,ports}.rs`, `ENG/tools/dispatch.rs`, `crates/modules/actions`, `crates/store-host` | `direct-tools.md` 13, rows 1-3; a run of kind `ask` or `child` keeps its model steps and its ordinary model grant | nothing can create such a run yet; tests pass | - | plain |
| **H1** ✅ done | Tables `person_requests` and `outside_messages` with their functions; stored requests for approvals; an outside run that waits is not parked and gives its slot back | `/person_requests`; `ENG/ports.rs`; `ENG/runtime/scheduler.rs`; `store-host/src/engine.rs`; `storage/host/src/requester_quota.rs` | outcome table; two at once; ordinary runs gain no statement; the slot row of section 5 | one row per question, settled in the same commit | F1 | plain; an approval decided by the older release is settled at the next read, and an older release holds the slot while a card waits, as today |
| **A3** ✅ done | Connections, tokens, lines, refresh, cancel, live check, end when the level is raised. Nothing mounted | new rules and `/host` crates | two at once, restart, replay, line kept on renewal, level raised, both chains of a double refresh | store tests pass | A1, A2 | plain |
| **H2** ✅ done | Requests for panels, forms and help; which run received the answer; `task_view` | F1's functions, `base_task.rs`, `CHAT/session_messaging.rs`, `crates/store-host/src/followup_queue.rs` | per kind; crash; two accounts; the person answers before the asking run ends (the finished reply is reported); a typed message waiting beside the notice | an answer in a test ask chat starts one run and `task_view` follows it | F1, H1 | plain |
| **R3** ✅ done | The live check of outside runs, and work they cause: `outside_allowed` for every kind and way; marks on opened chats, sub-agents, sent messages, automations, and on every run a notice starts in an ask chat | `crates/modules/chat/access`; `CHAT/session_messaging.rs`; `store-host/src/session_messaging.rs`; `crates/modules/extensions/host/modules.rs`; `abilities/Core/automation/service/engine.rs`; `/host` (`carried_on`) | section 5's rows "Rights are live", "Work caused earlier" and the watch in "Critical tools"; one test per notice source | tests pass, with whole direct calls run through the loop, also over a restart (before R3 every one is refused); nothing can create such a run yet | A3, R2, H2, H5a | plain while nothing is on; an older automation service drops the mark from an automation it changes, so cancel the connections first |
| **H5a** ✅ done | Label: chat field, list, chip; empty direct chats are listed | `CHAT/api/sessions.rs`, `store-host/src/session.rs`, session row | a client cannot set it; markup stays text; phone and desktop | a labelled test chat shows at both widths | - | plain; the label is not drawn |
| **R4** ✅ done | Notices and builds in a direct chat never start a model; a notice in the person's own chat for work an outside agent caused keeps its mark | `CHAT/session_messaging.rs`, `CHAT/api/message_admission.rs`, `person_requests/src/messages.rs`, `store-host/src/{followup_queue,actions_ledger}.rs`, `ENG/runtime/recovery.rs` | each notice source: stored, 0 model calls; a build result lands in the call; the person's own notice beside an outside agent's | tests pass | R2, H1, H5a | plain |
| **A4** ✅ done | Sign-in documents, registration, token addresses, shared https request | rules, `/host`, `request_limits.rs`, route table | switch off: 404 or 503; a scripted client registers | documents served in tests | A3 | plain |
| **A5** ✅ done | Consent page for signed-in people | `web/connect/`, `web/shell/sign-in/sign-in.js`, `/host` | connect, call, refresh, cancel; phone and desktop | a scripted client completes it | A4 | plain |
| **A6** ✅ done | Visitors: return cookie, own cap, clean-up. Outside guests neither use nor need one of the agent's 30-day people places | `/host`, `accounts/src/guest_log.rs`, `guest_retention.rs`, `requester_quota.rs` (`agent_admission`) | C4 rows of section 5; app and widget caps unchanged; 20 outside guests on a Free owner's agent leave its 20 people places free; no guest is removed while its connection is open | reconnect returns the same guest | A5, H5a | plain; outside guests stay ordinary guests |
| **H3** ✅ done | Links, page credential, allowed routes | `/host`, `src/api/{auth,chat,credential_routes}.rs`, `access/src/identity.rs` | one use under 20 tries; exact route list; other chats 404; "Remove access" only for the grant this chat's open request names | only the listed routes open | A3, H1 | plain |
| **H4** ✅ done | Handover page, visitor and account | `web/handover/` | every state at 390 px and desktop, light and dark; reload; other account; the sentence above a credential field | page tests pass at both widths (by hand on dev in P4, when a connection can make a link) | H2, H3 | plain |
| **H5b** ✅ done | Typed messages to the outside agent; Stop for the whole client and "Let NAME continue"; `stop_connection_runs` | `CHAT/api/message_admission.rs`, `session_stop.rs`, composer, `crates/app-runs` | delivered once; the Stop row of section 5; the person's own runs go on | "Not read yet" turns to read | A3, H1, H5a | plain |
| **R5** ✅ done | Direct calls: start, repeat, bursts, limits, waiting, parts, tool list; full text from `load_skill`; a direct call counts as use of a guest's chat | new `/run` crate; `skills_adapter.rs`; `src/api/accounts/guest_retention.rs` | rest of `direct-tools.md` 13; cancel during a write, and just after the result was saved; a guest with daily direct calls for 31 days keeps chat and guest; time per call recorded | tests pass; no route calls it | R1, R3, R4 | `direct-tools.md` 12: nothing runs, a call shows as "not run" |
| **P1** ✅ done | Asks: crate, `outside_ask`, `ChatPort` | new `/protocols` crate, `CHAT/api/outside_port.rs`, `send_message` | "stop" is asked, busy refused, repeat gives one run; an agent with only one way on still answers asks of that way; connection ended in the middle of an ask stops it | a test ask runs and is read back | R3 | plain; running asks finish as ordinary runs |
| **P2** ✅ done | `/a/{agent}/mcp`, text form | `/protocols` | `protocols.md` 2-4, 9, 11 | Inspector and Claude Code get an answer on dev | A5, P1, H5b | plain |
| **P3** ✅ done | `/a/{agent}/mcp-tools`, text form (the address of its own went on 2026-12-26: 3.4) | `/protocols` | `protocols.md` 5, per level | Claude Code loads a guide and runs a reading tool | A5, R5, H5b | plain |
| **P4** ✅ done | Waiting for the person over MCP: text, URL elicitation, tasks | `/protocols`, `outside_task`; tools refuse `/handover` | all capability combinations, visitor and account; a `decline` leaves the request open | an approval and a credential request finished by the person, as visitor and as account, at phone and desktop width; the caller gets the result | A6, H4, P2, P3 | plain; ids stay readable later |
| **P5** ✅ done | A2A: card, tasks, streaming, files | `/protocols` | `protocols.md` 7 | `a2a-sdk` script and required compatibility rows pass | A6, P1, H5b | plain |
| **P6** ✅ done | A2A waiting for the person | `/protocols` | 7.4 there; renewed links; a link opened and its page lost: a new one after 5 minutes | the same approval through `a2a-sdk` | H4, P5 | plain |
| **P7** ✅ done | A2A call-backs | `/protocols` | sections 8 and 12 there | the test receiver gets the final answer; without the code, nothing | P5 | plain; waiting deliveries go out later |
| **A7** ✅ done | The person's list and cancel on the Account page; the work of every ended connection is stopped; restore step | `/host` (`connections.rs`, `service.rs`), `person_requests/src/requests.rs`, `web/pages/account/connected-agents.js`, `docs/restore-development.md` | cancel stops that connection's run and not the person's own | done at both widths | H3, H5b (R5's calls stop as runs) | plain |
| **A8** ✅ done | Card on the Abilities page; address block ("How people connect" since 2026-12-26); the app-wide switch in All Settings | `web/pages/agent/abilities/{outside-access,connect-assistant}.js`, `/host` `card.rs`, `config/access/` | save, draft, both widths; guard text follows the setting | a level without the way gets 403 | A1, P2, P3, P5 | plain |
| **P8** | Real-client acceptance (section 7), docs current, list of clients that work | `docs/outside-agents.md`, recorded requests in tests | section 7 | the user has the list and decides on the switch | all | - |

**In parallel:**

1. F1 first. A1 beside it (they share no file).
2. Four lanes: **access** A2, A3, A4, A5, A6 · **run** R1, R2, then R3 and R4, then R5 · **handover** H1, H2, H3, H4 · **chat** H5a, H5b. The lanes meet at R3 (needs A3, H2 and H5a) and at A6 and H5b (need H5a).
3. After P1: **MCP** P2, P3, P4 beside **A2A** P5, P6, P7 (question 9). A7 and A8 beside them. P8 last.

R2 and R4 both edit `run.rs`; F1, R4, H5b and P1 edit `message_admission.rs`; F1, H2, R3 and R4 edit `CHAT/session_messaging.rs`; H1 and A6 edit `requester_quota.rs`: within each group, one after another.

## 7. Live test plan

On the development app, with two test agents made for this: one owned by the shared test account (steps 1-3, 5-7), and one owned by the development administrator login (step 4), because an ordinary user's agent has no administrator tools. Levels and Tool guard are changed only on these two; the default agent is not touched. The test session removes the second agent at the end. All in chats made by the test. No existing chat is opened, no in-app agent does the work, and nothing needs an idle app. The app-wide switch is one yes/no, so during the test only the two test agents
have a level switch on. The sidekick's test app is not used, except that a small call-back receiver may run on that computer.

| Step | What is seen once |
| --- | --- |
| 1. After F1 | in a test chat: credential saved, refused and replaced; Git and website access allowed; a form dismissed. The agent goes on by itself each time |
| 2. Visitor | connect, ask, visitor link, approval, credential, typed message, stop (a new chat is refused too), continue; reconnect returns the same chats; a second browser does not see them |
| 3. Member | connect with sign-in, account link signed out and signed in, cancel from the Account page |
| 4. Administrator, on the administrator's test agent | the warning on the consent page of an "Ask" way and of direct use; a reading administrator tool; a harmless critical tool with the Tool guard on (asks) and off (does not ask) |
| 5. Direct calls | guide loaded, long result in parts, same call sent twice, switch off during a call, an app restart by an ordinary release while a card waits |
| 6. Clients | MCP conformance suite, MCP Inspector, Claude Code, `a2a-sdk`, A2A compatibility kit, call-back receiver. **By the user in their own accounts:** claude.ai and ChatGPT |
| 7. Pages | consent, handover, lists, Abilities card, chip: phone width and desktop |

### 7.1 Clients tried on the development app (2026-12-25)

| Client | Way | Seen |
| --- | --- | --- |
| Claude Code (`claude -p`, address and token in an MCP configuration file) | both MCP ways | asks and gets the answer in the call; loads a guide, reads, corrects a refused form, hands the person the link |
| MCP Inspector 2.20.0, command line | tools directly | lists and calls tools |
| MCP conformance suite 0.2.0, versions 2026-07-28 and 2025-11-25 | tools directly | every failed scenario needs a sample tool, prompt or resource of the suite's own test server, which this app does not have. `resources/*` and `prompts/*` answer "Method not found" on purpose |
| `a2a-sdk` 1.4.1 (Python) | A2A | card, send, stream, get, list, the signed-in card |
| A2A test kit (`a2a-tck` at `5e6f37c`), rules marked "must", JSON-RPC | A2A | 51 passed, 12 failed: five need the kit's own sample agent, four send one `messageId` for different messages, which this app refuses; one reports the refused unknown `contextId` that its own text asks for; one stream timed out behind the test's buffering stand-in for sign-in, and streams were seen working with `a2a-sdk`. The last, the error code for a wrong `Content-Type`, was corrected to `-32005` |
| A receiver made for the test | A2A call-backs | refused without the code; then "working" and "completed", signed |
| claude.ai (2026-12-27, added by the user) | tools directly, signed in and as a visitor | connects, loads guides, calls tools, hands over the link; the person answers behind it. It keeps its own copy of the tool list: an ability switched on later stays unseen until Claude refreshes the list (`protocols.md` 3.2) |
| ChatGPT (2026-12-28, Free plan, added by the user) | tools directly, signed in | connects, lists and calls the tools, gets one refusal for every skill it may not see. The link is clickable, also while ChatGPT still works, and opens in the tab of the last link. Told to go on checking, it gets the answer without a message from the person. It keeps its own copy of the tool list, also in new chats, and cannot refresh it itself: the person presses "Refresh tools" in the plugin's settings, which then counts for open chats too |

Seen by hand, at phone width: a visitor connects, answers over the link in another browser, writes a message, says "stop"; the same browser comes back as the same visitor and another one cannot; an account link signed out and
signed in; the list under Manage account with Cancel. Also renewing, revoking, one level's switch off, five equal writes at once (one ran). Pressing Approve, entering a credential and "Let NAME continue" are left to the user, as only a person may decide those.

## 8. Switching everything off

- **App-wide:** `outside_agents.enabled` = false (All Settings). New requests are refused, streams close within 3 seconds, runs stop at their next step, automations it made start nothing, links and handover pages stop, call-backs wait. No release or restart. Switching on again resumes; nobody reconnects.
- **One level:** its switch on the Abilities page. **One connection:** Cancel in the list, for good; the automations it made are paused with that reason. **For now:** Stop in one of its chats, until "Let NAME continue"; automations it made earlier go on, they end with Cancel.
- A tool already running at that moment finishes, as with every access change today. Chats stay, and their owner can read them.
- F1 is a fix of the app and stays on.
- **Before going back to a release older than A1:** switch every way off on every agent first.

## 9. Accepted risks

1. A visitor's outside agent with a browser can open its own link and approve (accepted by the user).
2. An outside agent that controls the person's **own signed-in browser** can press Approve. The app cannot tell it from the person (question 7).
3. With the Tool guard off, nothing asks in Auto mode. Tools such as `shell`, `python`, `build_work` and `build_release` are not marked critical, so they run unasked in Auto even with the guard on (questions 1 and 2).
4. Injected text can mislead the outside agent's model; the app cannot see that. The mode, the guard, the level's tools and the ledger are what limits it.
5. Direct tool use lets the outside agent read the person's other chats and notes through ordinary tools. The consent page says so.
6. Every client chooses its own name. The page therefore shows the proven address of a client document in its title, says so when even the address is unproven, and always says "Continue only if you just started this yourself."
7. Someone can use up the app-wide limit for new sign-ins and delay **new** connections by a minute at a time. Existing ones are not affected.
8. Outside guests have no address limit, only the cap per agent and day. One person can use up an agent's daily number of new outside visitors, and each of those guests has its own message allowance, which the agent's owner pays. They do not take run slots while they wait, nor people places of members.
9. Someone else at the same browser can continue as the earlier visitor, as with an app guest today.
10. **A visitor link can be sent to somebody else.** An outside agent could ask for "Your OpenAI key" and pass the link to a stranger, who types the key on a real page of this app; it then belongs to the sender's visitor connection. The page says so above the field (question 8).
11. A `host_admin` change waits for an administrator **except while an allow-all window is open** that covers the chat; a window for everyone covers outside agents too (`build-service/host_helper.py:326, 1849`; question 2).
12. Any one customer of a business can hold its whole visitor connection by pressing Stop.
13. Whoever steals a refresh token and uses it within a minute of the real client has access until the real client next refreshes, at most about an hour; then the connection ends.
14. A repeated ask without a chat id starts a second chat. Critical and duplicate-protected tools are still held by the action ledger.

**Unknown until tried:** how claude.ai shows a form (6.2 of `protocols.md`) in each of its plans; how Claude and ChatGPT react to a paused connection (403) and a rate limit (429); whether Cloudflare passes vendor servers and long waits; whether a client that starts several programs at once refreshes from each and so ends its own connection (risk 13's rule). P2 and P8 answer these.

## 10. Questions and their answers

Answered by the user on 2026-12-24, or decided by the planning session and shown to the user without objection ("planning").

1. **Tool guard on for operators of the default agent?** User: **leave it off**. The owner's outside agent in Auto mode is then asked nothing; the consent page says so ([security.md](outside-agents/security.md), S1).
2. **More `critical` marks?** Planning: **none for now** (S1). A window that allows all host requests should be opened for one chat, not for everyone, while an outside agent of the owner is connected (S5).
3. **What a visitor connection is for:** planning: **one person's assistant**, with today's visitor limits.
4. **Administrator confirms "it is you" when connecting:** planning: **yes**, password or passkey, once per connection, all three ways. User, 2026-12-26: a sign-in from the last 10 minutes counts, so nobody types the password twice.
5. **A visitor presses a button in a browser every 30 days:** planning: enough for the first version.
6. **Counting direct calls:** planning: calls less than 10 minutes apart are one message, for at most an hour and at most as many calls as one message may take steps (100 on Free, 500 on Plus).
7. **An outside agent that controls the person's own signed-in browser can press Approve:** planning: accepted for the first version (S2).
8. **Credentials through a visitor's link:** user: **yes, with a warning** (S4).
9. **A2A:** user: **build version 1.0 as agreed**; Gemini Enterprise and Copilot Studio when there is a use for one.

## 11. Review record

36 findings of the review, each checked against the code or the product's own documentation. "Fixed" = the plan was wrong and is corrected; "question" = also put to the user.

| # | Finding | Outcome |
| --- | --- | --- |
| 1 | `watch_sessions`: an outside agent writes the text the Tool guard later takes for the person's request | Fixed. Automations carry the mark of the outside agent and end with its connection: 2.2 rows 25-26, R3, section 5 |
| 2 | Runs started by ordinary notices in an ask chat carry no connection | Fixed. Every run a notice starts there is marked and checked: 3.1, R3 |
| 3 | "Ask this agent" shows an administrator no warning, guard statement or confirmation | Fixed for all three ways: section 4, question 4 |
| 4 | A connection gains power when the account is raised later | Fixed. It ends and needs a new Allow: section 1, section 5, A3 |
| 5 | Stop is bypassed with a new chat or label | Fixed. Stop holds the client in all chats and ways: 2.2 row 24, H5b |
| 6 | Closed or answered panels give free model runs without end | Fixed. The continued run shares the steps of the message it belongs to: 3.5 |
| 7 | Waiting visitor asks fill the owner's runs at once, outside guests the 30-day people limit | Fixed. A waiting ask gives its slot back; outside guests take no people place: 2.2 row 12, H1, A6 |
| 8 | One message buys up to 3,600 direct calls | Fixed. A burst also ends at the step limit: 3.2, question 6 |
| 9 | The visitor link can be used to collect a stranger's credential | Fixed with a warning above the field; question 8, risk 10 |
| 10 | A client document may call itself "Claude" without a warning | Fixed. The proven address leads, the sentence is on every page: risk 6, `access.md` 3 |
| 11 | A stolen refresh token used within 60 seconds gives a second, unseen chain | Fixed. The other chain is retired and its use ends the connection: A3, risk 13 |
| 12 | Waiting asks hold shared slots; the "runs at once - 1" rule limits a number that no longer exists | Fixed, rule dropped: `account_run_limit` serves test accounts only (`crates/modules/access/src/authority.rs:317`) |
| 13 | No release implements the live check for asks | Fixed. New release R3, rules by kind |
| 14 | `task_view` follows a request back to the same run | Fixed. It follows only a different run: H2 |
| 15 | The run is stamped in a function that never sees it | Fixed. It is stamped where the run is made, in `followup_consume`: H2 |
| 16 | Page requests share the panel slot and would start runs | Fixed. Only the three request panels count: 3.5 |
| 17 | `open_panel` has no transaction argument | Fixed. `open_panel_in`: 3.5 |
| 18 | An answered request is not continued when no messages are left | Fixed. The message count is not checked for it: 3.5 |
| 19 | State `recovery` is covered by no rule | Fixed. "Outcome unknown", kept for repeats, not counted as open: `direct-tools.md` 5, 7, 8 |
| 20 | `outside_messages` is created after its first use | Fixed. Made in H1 |
| 21 | A cancel that lands after the result was saved | Fixed. The saved result wins: `direct-tools.md` 7 |
| 22 | `person_panel.rs` in a crate that excludes module code | Fixed. Own small crate: 3.5 |
| 23 | No examined ready-made A2A product can connect | Confirmed in both products' documentation. Question 9 |
| 24 | A visitor's chat and guest are deleted after 30 days of daily direct use | Fixed. A direct call counts as use; no guest goes while its connection is open: R5, A6 |
| 25 | `visitor_chats` is in no release | Fixed. Setting dropped, see 26 |
| 26 | Question 3 leaves out the message limit | Fixed. Question 3 rewritten with the numbers |
| 27 | A lost page locks an A2A visitor out for an hour | Fixed. New link 5 minutes after the last was opened: 2.2 row 16, P6 |
| 28 | Claude can answer `decline` by itself | Fixed. `decline` ends nothing: 2.2 row 27, P4 |
| 29 | Missing dependencies in the release table | Fixed. Table and lanes redrawn |
| 30 | `host_admin` runs unasked while an allow-all window is open | Fixed. Risk 11, question 2 |
| 31 | The administrator test cannot use the ordinary account's agent | Fixed. Second test agent: section 7 |
| 32 | An app page ends a waiting request; an old one causes a false "replaced" | Fixed with 16 |
| 33 | "Remove access" cannot be answered on the visitor's page | Fixed. Allowed for the grant the open request names: H3; F1 closes the panel |
| 34 | Agents with only a website widget are closed to outside visitors | Fixed. Stated in 2.3 and on the Abilities card |
| 35 | Result size above Claude Code's limit | Fixed. 45,000; its documentation says 50,000 |
| 36 | The administrator's list is not a decision | Fixed. Dropped, and the owner's list with it: 2.3 |
