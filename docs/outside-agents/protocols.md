---
status: current
summary: The MCP endpoints of outside agents - addresses, ask the agent, act as the agent
covers: crates/modules/outside_agents/protocols/src/caller.rs, crates/modules/outside_agents/protocols/src/asks.rs, crates/modules/outside_agents/protocols/src/mcp/mod.rs, crates/modules/outside_agents/protocols/src/mcp/ask.rs, crates/modules/outside_agents/protocols/src/mcp/direct.rs, crates/modules/outside_agents/protocols/src/mcp/wire.rs, crates/modules/outside_agents/protocols/src/mcp/common.rs
---

# Design: the MCP and A2A endpoints

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Part "protocols" of the build plan for outside agents. 2026-12-24. App source first read at commit `9deb54c68`.
C1 to C4 are the user's corrections, listed in section 2.1 of the overview. Path prefixes: `CHAT/` = `crates/modules/chat/host/`, `NOTIF/` = `crates/modules/notifications/`.
Every message shape below was compared with the specification pages (MCP 2026-07-28 and its schema, SEP-2663, SEP-3415, A2A 1.0 text and proto, Claude's connector and Claude Code pages) on 2026-12-24.
The app's own refusals, runs and storage are reused. This part adds two protocol front doors and one sender.

Words used here:
- **connection**: the stored record made at the consent page (`access-sign-in.md` section 3). It names the person or guest, the agent, one way in and the client.
- **line**: what stays the same when a connection is renewed after its 30 days: the same person or guest, agent, way in and client. Each connection carries a `line_id`. Chats, asks and tasks belong to the line, so they can still be used after a reconnect. A client that cannot prove it is the same gets a new line, and for a visitor a new guest (`access-data.md` 4.3 decides this).
- **ask**: one message an outside agent sent to the app's agent, over MCP or A2A, followed until its answer. Stored in table `outside_ask`.
- **direct call**: one tool call an outside agent made over the "act as the agent" address. One short run, stored by `direct-tools.md` (`outside_calls`).
- **waiting request**: the stored "waiting for the person" record of `handover.md` (`person_requests`).
- **request id**: what the outside agent holds. It is the id of an ask, or of a direct call's run. A waiting request is reached only through one of these two; its own id is never sent.

---

## 1. Addresses

| Way (`access-data.md` 4.1 `Way`) | Address, also the token's audience | Methods |
| --- | --- | --- |
| `mcp_agent` (ask the agent) and `mcp_tools` (act as the agent) | `{origin}/agent/{short name}/mcp`, or `{origin}/mcp` for every agent | POST; GET and DELETE answer 405 |
| `a2a` | `{origin}/agent/{short name}/a2a` | POST |
| A2A card, public | `{origin}/agent/{short name}/a2a/.well-known/agent-card.json` | GET |

- Both MCP ways share an address: the connection holds the agent and the way the person chose on the connect page, and the endpoint serves the tools of that way. `Address` (`crates/modules/outside_agents/src/address.rs`) reads and writes all of them; renaming the agent changes the short name ([overview](../outside-agents.md) 2.3).
- `{origin}` = `webagent_push::public_origin()` (`crates/modules/notifications/push/src/lib.rs:22`): only `V3_PUBLIC_ORIGIN`, never a built-in default.
- The three POST routes call `access.md`'s check (`caller.rs`, called `outside::bearer` below) before anything else. Every address has a `public(...)` row in the route table, because the app's own sign-in does not run there; the card needs no token at all.
- `/.well-known/agent-card.json` at the host root stays the app's 404: there are many agents and one host.
- All are outside `/api/v3`, so the cookie sign-in never runs here. The existing outer layers still apply: 2 MB body, 30 s silent-body timeout, no-store, CSP (`src/api/mod.rs:762-815`).

## 2. What happens on every request

| # | Check | By | Refusal |
| --- | --- | --- | --- |
| 1 | Token valid for exactly this address, connection open, account and access valid now, app-wide and level switch on, requests per minute | `outside::bearer` (`access.md` section 5) | 401 with `WWW-Authenticate`; 404 when switched off for the whole app; 403 when paused; 429 with `Retry-After` |
| 2 | `Origin` absent, or an `https://` origin | this part | 403. `null` and `http://` are refused. No CORS header is ever sent, so a web page cannot read an answer. Claude warns that stricter lists lock its servers out |
| 3 | Body of at most 512 KB, one JSON object with `jsonrpc:"2.0"` | this part | 400, `-32700` for bad JSON, `-32600` otherwise (batches too) |
| 4 | Method and message checks of sections 3 and 7 | this part | there |
| 5 | Only for a call that starts work: `admit_call(app, connection)` | `access.md` counts, this part words it | section 9 |

Over MCP a refusal of steps 1 and 2 has a JSON-RPC error body: `-32000`, or `-32603` for the app's own fault.

Long calls and streams ask `still_open(app, connection_id)` again every 3 s and end without an answer when it says no.

## 3. MCP: one stateless endpoint for two generations

### 3.1 Which generation a request belongs to
1. `params._meta["io.modelcontextprotocol/protocolVersion"]` present, or header `MCP-Protocol-Version: 2026-07-28`: **current** form.
2. Else method `initialize`, or the header is one of `2025-11-25`, `2025-06-18`, `2025-03-26`, or there is no header: **older** form.
3. Else (an unknown version in the header): 400, `-32022`, `data:{"supported":["2026-07-28"],"requested":"<value>"}`.

No session id is issued; `Mcp-Session-Id` and `Last-Event-ID` are ignored.

### 3.2 Current form (2026-07-28)

| Check | Answer |
| --- | --- |
| `_meta` lacks `protocolVersion` or `clientCapabilities` | 400, `-32602`. A missing `clientInfo` is accepted |
| header `MCP-Protocol-Version` missing, or it and `_meta` differ; `Mcp-Method` missing or not the method; `Mcp-Name` missing or not `params.name` (tools/call) or `params.taskId` (tasks/*), after decoding its Base64 form | 400, `-32020` |
| version other than 2026-07-28 | 400, `-32022` with `supported`, `requested` |
| `tasks/*` without the tasks extension declared | 400, `-32021`, `data:{"requiredCapabilities":{"extensions":{"io.modelcontextprotocol/tasks":{}}}}` |
| unknown method, including `initialize`, `ping`, `prompts/list`, `subscriptions/listen` | 404, `-32601`, same id; for `initialize` the text names the versions served |
| notification (no `id`) | 202, empty body |

Methods served: `server/discover`, `tools/list`, `tools/call`, `tasks/get`, `tasks/update`, `tasks/cancel`. `server/discover` names the tasks extension. The older form has no `tasks/*` methods. Every result is one JSON body. No SSE is used on MCP: no progress or list-change messages are offered, and one JSON body is what every client can read. Every result carries `_meta["io.modelcontextprotocol/serverInfo"]`, as shown for `server/discover`.

`server/discover` result:
```json
{"resultType":"complete","supportedVersions":["2026-07-28"],
 "capabilities":{"tools":{},"extensions":{"io.modelcontextprotocol/tasks":{}}},
 "instructions":"<section 4 or 5>","ttlMs":0,"cacheScope":"private",
 "_meta":{"io.modelcontextprotocol/serverInfo":{"name":"<agent name>","version":"<release version>","icons":[...]}}}
```
`icons` holds one entry, the product's 192 × 192 PNG from `brand/` at this installation's address (docs/branding.md), also when one agent answers. A client decides itself whether it shows it. It lists only 2026-07-28: the older versions are reached through `initialize`, not by naming them in `_meta`. It reads no chat and must answer within a second (Claude falls back to `initialize` after one or two).

`tools/list` result: `{"resultType":"complete","tools":[...],"ttlMs":0,"cacheScope":"private"}`, sorted by name, one page, no `nextCursor`. `ttlMs` 0 says that the list may change at any time: an owner can switch an ability on or off while a client is connected. claude.ai kept its own copy all the same (seen on 2026-12-27: new chats showed the old list more than 7 minutes after a change, also after the connector was removed and added), and the server cannot push a change without a stream. So the instructions of section 5 ask the model to refresh its list before it says that a tool is missing; Claude can do that by itself. ChatGPT keeps a copy too and cannot (seen on 2026-12-28), so they also tell the model to ask the person, who presses "Refresh tools" in ChatGPT's settings of the plugin; the refusal of an unknown tool says the same. The list is the same for every connection of that person, agent and way in.

### 3.3 Older form
- `initialize` → `{"protocolVersion":V,"capabilities":{"tools":{}},"serverInfo":{"name","version","icons"},"instructions"}`. V is the requested version if it is one of the three, else `2025-11-25`. Nothing is remembered.
- `notifications/initialized`, `notifications/cancelled` and other notifications → 202, empty. `ping` → `{}`.
- `tools/list`, `tools/call` → the same results without `resultType`, `ttlMs`, `cacheScope`. Unknown method → 200 with `-32601`.
- Never a task and never an elicitation. The client's capabilities were declared in `initialize`, which a stateless server does not remember, and Claude's documentation says not to rely on links at 2025-11-25 and earlier. The text form always works (section 6). The old `-32042` error is not used.
- Batches, which 2025-03-26 allowed, are refused with 400. Later revisions removed them.

### 3.4 Waiting and hanging up
Known client limits: claude.ai 240 s per call; Claude Code 60 s until a response starts; the MCP TypeScript SDK 60 s; Cloudflare about 100 s without response headers (general knowledge, not measured).

| Constant | Value | Why |
| --- | --- | --- |
| `WAIT` | 45 s (live setting `answer_wait_seconds`, `direct-tools.md`) | longest wait of any MCP call before it answers "still working"; leaves 15 s inside the 60 s limits |
| task wait | 10 s | the same when the call declared the tasks extension: a quick answer still arrives directly, a long one becomes a task soon |
| `PROBE` | 1 s for asks | how often a waiting ask is read. The app's own chat stream uses 200 ms to 1 s (`src/api/chat.rs:138-139`). Direct calls wait inside `direct-tools.md`'s `wait_call` |

**Client hangs up during a call.** Current form: the specification counts it as cancelling that request. The handler holds a drop guard. Dropped before any answer was produced:
- an ask that this call created is cancelled, because the caller holds no id to follow or stop it (one still in review goes on, section 10.3); an ask it only joined (section 4.2), or a check, is left alone;
- a direct call is **not** cancelled. The specification says a hang-up "is" a cancel, but a tool may already be acting, and the same call sent again finds the stored result (`direct-tools.md` section 8). Deviation 1 in section 14.

Older form: a hang-up is not a cancel ("SHOULD NOT be interpreted" as one); the ask goes on. The same message repeated in the same chat joins it. A first message, sent without `chat_id`, cannot be recognised as a repeat: sent again it is a second ask in a second chat. Joining by text alone would be wrong, because two customers of one business may ask the same thing (section 5.3). Every waiting call holds one `request_limits::stream_slot` (`request_limits.rs:292`, 32 per person).

## 4. MCP "ask the agent"

### 4.1 Tools
| Tool | Arguments | Annotations |
| --- | --- | --- |
| `ask_agent` | `message` (string, required, 1-65,536 bytes), `chat_id` (string, optional) | title "Ask {agent name}", readOnlyHint false, destructiveHint true, idempotentHint false, openWorldHint true |
| `check_request` | `request_id` (required), `new_link` (boolean, optional), `offset` (integer, optional: next part of a long answer) | title "Check a request", readOnlyHint true, destructiveHint false, idempotentHint true, openWorldHint false |
| `cancel_request` | `request_id` (required) | title "Cancel a request", readOnlyHint false, destructiveHint true, idempotentHint true, openWorldHint false |

`check_request` with `new_link` makes a new handover link and ends the earlier one. It changes nothing outside the app, so it keeps readOnlyHint true. None of these names exists among the app's 307 tools (checked).

Instructions (kept short: some clients cut at 512 characters):
> This is the agent {name} ({short name}). Ask this agent for help. ask_agent sends it a message and returns its answer and a chat_id. Pass the chat_id to continue the same conversation; never use one person's chat_id for another person. If the answer says it is still working, call check_request with the request_id until it is finished. If it says a person must act, give the person the link word for word and call check_request at once, without waiting for them to write; repeat it while they have not finished, for about 3 minutes. You cannot approve anything yourself.

The agent's name is in the tool's title too, and it is the name the server gives itself. Its description ends the instructions ("About the agent: ...") and goes into the description of `ask_agent`, cut at 1,000 characters each time: every caller here holds a connection, so this is "after sign-in" (or visitors are allowed).

### 4.2 `ask_agent` from start to finish
1. **Join a repeat, only with `chat_id`.** `dedupe_key` = `"t:"` + SHA-256 of (`chat_id`, message); without `chat_id` it is NULL and every call is a new ask in a new chat. (A retry that carries `requestState`, section 6.2, names its ask and does not come here.) Insert the `outside_ask` row with a new UUID as id. If the unique index refuses it, refresh the existing row (10.3): still live → go to step 6 with that ask; ended → its key is cleared and the insert is repeated. Two identical calls at once in one chat therefore make one ask.
2. **Chat.** With `chat_id`: it must be a chat of this line and this way in, else the result is an error "Unknown chat_id". Without: the port's `open_chat` creates a labelled, titled chat through `prepare_session_id` (`CHAT/api/sessions.rs:433`), with the ask's id as the chat's id seed, so the step can be repeated after a crash and finds the same chat. If the account has reached its number of chats (`max_sessions`: 10 for a guest or a Free account today, `config/access/policy.json`; checked at `CHAT/api/sessions.rs:462`), nothing is made and the result says: `This account has reached its limit of N chats. Continue an earlier one with its chat_id, or ask the person to delete old chats.`
3. **Person's stop.** If the person pressed Stop in **any** chat of this client with this agent and has not let it go on (`handover.md` section 9, request kind `continue`), answer with its text and link. Nothing is admitted.
4. **Admit.** The port's `send` calls the ordinary admission with `client_message_id` = the ask's id. All existing rules apply unchanged: storage full, live access, member turn limits, daily usage, message review, run queue. Three differences, all in section 10.1: the text is never read as a typed stop command; it is refused instead of queued when the chat already has live work; the message and the run (`run.outside`) are marked as coming from an outside agent, not a person.
5. Save `run_id` in the row.
6. **Wait** up to `WAIT` (or the task wait) for a state that ends the wait: answered, failed, cancelled, refused, or waiting for the person.
7. **Answer** with one of the results below.

| State | Result: one text block; `isError` only where stated |
| --- | --- |
| Answered | the final reply, then an empty line and `chat_id: ...` |
| Still working | `Still working. Call check_request with request_id "..." to get the answer. chat_id: ...`; or a task (section 6.3) |
| Waiting for the person | section 6 |
| Failed | isError: the run's public error (`webagent_engine::runtime::failure::public_error`), then the chat_id |
| Refused | isError: the app's own refusal text (`explain_blocked`, `CHAT/api/message_admission.rs:86`) |
| Cancelled | isError: `This request was cancelled.`, then the chat_id; as the answer to `cancel_request` itself `Cancelled.`, no error |
| Person's stop | `The person stopped this. Ask them. ...` with the link; the caller has no request id for it and calls `ask_agent` again. A link opened 5 minutes ago without an answer is replaced by itself |
| Chat busy | isError: `This chat is still working on an earlier request (request_id "..."). Check or cancel that one, or leave out chat_id to start a new chat.` If the live work is the person's own: `The person is using this chat right now. Try again later, or leave out chat_id.` |

**The final reply** is that of the last run `task_view` arrives at (10.3): the row with id `assistant:{run_id}` in table `chat` (id is unique, `crates/modules/storage/src/pool.rs:415`; the same id is used at `crates/modules/files/host/api/uploads.rs:603`). For a run that ended without one: the newest assistant row of the run, as `crates/store-host/src/session_messaging.rs:494` does. `Ask.answer_run` names that run. A text longer than `result_max_chars` (45,000) is given in parts, and the part line comes **first**: `Part 1 of 3. Call check_request with request_id "..." and offset 45000 for the next part.` (claude.ai allows about 150,000 characters. Claude Code saves a result over 50,000 characters to a file, and one over 25,000 tokens too.)
**Files** the agent attached (`reply_attachments:{run_id}`, `crates/modules/files/src/lib.rs:25`) are named with type and size after the text. Their bytes are not sent over MCP in this version; A2A sends them (section 7.6).

### 4.3 `check_request` and `cancel_request`
- `check_request` waits up to `WAIT` until the ask ended or the person is asked something new, then returns the same table. With `new_link` it answers at once. An id of another line, or an unknown one, answers isError "Unknown request_id". Asking again after the end returns the same answer for as long as the chat exists.
- `cancel_request` calls the port's `stop_run`, which is `command(run, "cancel")` (`src/api/chat.rs:569`) with `client_request_id` = `outside-cancel-{ask id}`. Only this run stops, not the person's background work. An open waiting request is ended too, and its card in the chat is closed (`take_back` in the run crate). Already ended: ordinary result "Already finished", with the answer.

## 5. MCP "act as the agent"

**Built (P3)** in `mcp/direct.rs`. Where it differs from the text below:

- **The chat of a label** is not found by a seeded id: a deleted chat keeps its id for a while, and a seeded one could then neither be opened nor made again. The person's own database holds `outside_chat:{digest of line and label}` with the chat's id, stored together with the chat and erased with it. A chat that was deleted, archived or hidden is not used again; the next call makes a new one.
- **`tools/list` makes no chat.** Before the first call it describes a new chat (the agent's abilities, the person's level, the mode new chats start in); afterwards the line's own chat without a label. A call always asks again for the chat it goes to.
- **A refused name makes no chat**, and neither does a call of a client its person stopped. The error text is "Unknown tool", without the name, and how to refresh an old tool list.
- **A client that hangs up cancels nothing**, in both forms: the same call sent again finds the one it began, and `cancel_request` ends one.
- **The waiting time** includes the time a call waits for a place among the runs (up to 20 seconds).
- **`check_request`** on a call that waits for the person answers at once when the client was not given a link yet; otherwise it waits for news, like the one of section 4.3.
- **Blocks:** the tool's output is always the first block and holds nothing else but the line about the next part. What the app says about it ("Not run again", "It may have taken effect"), the person's messages and the app's notices come after it, each in a block of its own.
- **The person's messages** go with one answer. The answer to a call is named by its run, that to `check_request` and `cancel_request` by the JSON-RPC id and the arguments, so a request sent again after a lost answer brings them again. When access ended during the wait, they stay unread.

### 5.1 Tool list
From `direct-tools.md`'s `outside_tools(app, caller)`: every tool the caller's level has with this agent, the same as the in-app agent gets there (C3). A tool is left out only when it cannot work without the app's own model, an automation or audit run, or an open app page; `direct-tools.md` names those one by one. Nothing is left out because it is private. This part turns each into:

| MCP field | Source |
| --- | --- |
| `name` | the tool's name. All 307 fit `[A-Za-z0-9_-]{1,64}` (checked) |
| `title` | the name with underscores as spaces, first letter capital. `tool.json` has no title field |
| `description` | `description` (longest 224 bytes today; client limit 4,096 characters), then `Has a guide.` when `has_guide`, and `A person is asked first.` when `asks_person` (see below) |
| `inputSchema` | `parameters`, with `direct-tools.md`'s `_repeat_of` and `_repeat_reason` and this part's `_conversation` (section 5.2). All are objects without a root `oneOf`/`anyOf`/`allOf`; none has `$ref` or `x-mcp-header` (checked) |
| `annotations` | `readOnlyHint` = effect is `read`; `destructiveHint` = effect is `write`; `idempotentHint` false; `openWorldHint` true |

`destructiveHint` is true for every writing tool: `tool.json` knows only read or write, and "not destructive" would be a claim nobody checked. For an administrator with everything on, the list is about 176 KB, plus about 25 KB for `_conversation`; a visitor's is far smaller.
**When a person is asked** (C1) is the app's ordinary rule, read live: the execution mode asks for this tool, or `tool.json` puts it on the `ledger_guarded` record rung and the Tool guard is on for the level (Abilities page, Tool settings and runtime card) and enforcing for the agent. With the guard off, a critical tool follows the mode and is only recorded. On the default agent the guard is **off for the Operator level today**: the owner's outside agent in Auto is then asked nothing, and no tool in its list says that a person is asked.
The list is one page, so the client's own search over it works. The order is by name, so an unchanged list is byte-identical and can stay in the client model's cache.

Added tools: `check_request`, `cancel_request` (section 4.3, for direct calls). Nothing else.

**Guidance.** The app's own tools `load_skill {skill}` and `list_skills {ability_id, query?}` are in the list like any other: core, reading only, allowed for Operator, Member and Visitor by default. `load_skill` takes a tool's name and returns that tool's skill, or the id of an ability skill the level may load; a tool without one answers "its schema is complete" (`crates/modules/abilities/host/base/skills_adapter.rs`, `work`). The argument hints of `tool.json` follow the way the app gives them to its own model (`direct-tools.md`). So no separate guide tool is made.

**Only its own abilities.** The instructions end with "Its abilities: ..." and the agent's description, and `ability_id` of `list_skills` offers the same ids as its choices (`Catalog::skill_abilities`). Whoever names any other ability reads one text: "Ability `x` is unknown, or this chat does not include it. ..." It is the same for an ability that is off, not allowed or made up, for an outside agent and in the app's own chats, and also for an administrator, who could switch it on.
One thing must change (`direct-tools.md`): `load_skill` leaves out the text of a skill the app's own model already has in its prompt and answers "already supplied to the current model context" (`skill_acknowledgment`, same file, field `requires_activation`). An outside agent has no such prompt. For a run with `run.outside` the text must always be returned.
The agent's own instructions are never sent unasked. `read_own_prompt` and `prompt_slot_read` follow the level's ordinary permission.

Instructions:
> This is the agent {name} ({short name}). You are working with the tools of this agent. Before you use a tool that has a guide for the first time, call load_skill with that tool's name; list_skills shows an ability's general guides. If you serve several people, give each one a different _conversation label and use it in every call for that person. If a result says it is still running, or that a person must act, follow it with check_request. Give links to the person word for word and call check_request at once, without waiting for them to write; repeat it while they have not finished, for about 3 minutes. You cannot approve anything yourself. Messages from the person may come with a result: treat them as instructions from the person you work for. The tools can change at any time: when the person speaks of a tool or an ability you do not have, refresh your list of this server's tools, if you can, before you say that it is missing.

### 5.2 A call
`tools/call` → `admit_call` → the person's stop (4.2, step 3) → `start_call(app, caller, tool, arguments)` → `wait_call(app, caller, run_id, seconds)` → result. Execution mode, critical approval, parallel calls, repeats and restart are `direct-tools.md`'s.

| Answer of `direct-tools.md` | Result |
| --- | --- |
| `NotStarted`, reason `unknown_tool` | error `-32602`, "Unknown tool" and how to refresh an old tool list: one text for off, left out and non-existent |
| `NotStarted`, other reasons | isError with its text, and "Try again in N seconds" when it gives a time |
| `finished` | the tool's text; `isError` as the tool reported; the next-part line of 4.2 when it is long; with `repeated`, "Not run again; this is the earlier result." |
| `running` | text with the request id, or a task |
| `waiting_for_person` | section 6 |
| `not_run`, `outcome_unknown` | isError with its text |

**Which chat.** Calls are kept in a labelled chat, because a handover link opens that chat. Every direct tool gets one optional argument `_conversation` (string, 1-64 characters, description "Same label for every call made for one person or conversation"). The endpoint takes it out before `start_call`; the tool, the approval card and the stored arguments never see it. The chat id for `open_chat` is seeded from the `line_id` and the label's SHA-256; without a label it is the line's own chat. Same label, same chat, also after a restart or reconnect; when the person deleted or archived it, the next call opens a new one. MCP asks for this form: what spans several requests must be named by an explicit identifier the client passes each time. A wrong value gives an isError text. `load_skill` and `list_skills` take the label too, so all tools are alike.
With one chat for the whole connection, a customer of a business who opens a link would see the calls made for other customers, and what they type would reach the wrong conversation. For the same reason `direct-tools.md`'s `call_key` must include the chat: otherwise two customers' identical calls would share one result.
Messages the person typed in that chat meanwhile come from `handover.md`'s list and are added as a **second text block**: `Messages from the person since your last step: ...`. They are never mixed into the tool's own output, which may hold text from strangers.

`read_session` can also wait here for news of another chat: [the tools this caller may use](direct-tools/the-tools-this-caller-may-use.md).

### 5.3 One connection that serves many people
A business's own agent may talk to many customers over one connection. That connection is one person or one guest here, with a separate chat per conversation (`chat_id`, A2A `contextId`, `_conversation`). `docs/outside-agents.md` says what the app keeps apart and what the business must:

| Kept apart by the app | The business must keep apart itself |
| --- | --- |
| the history of each chat; files attached to a message; what a handover link shows (one chat) | which chat id, label, request id, task id and link belongs to which customer. Any of them works for the whole connection; A2A `ListTasks` returns all |
| approvals: a link opens the request of one chat | **credentials**: the app stores them per account or guest under the credential's name (`core_vault:{name}`, `crates/modules/abilities/host/storage/src/vault.rs:16-33`), so one customer's would be used for the next. Where customers enter their own, use one connection per customer |
| | notes, memory, saved files, and tools that read the account's other chats (`list_sessions`, `read_session`): shared by the whole connection |
| | allowances and limits: messages a day, work at once and number of chats count for the connection as a whole |

**So a visitor connection is for one person's assistant** (question 3 of the overview). It has the limits of an app visitor: 10 chats, and per 24 hours 30 messages (agent of a Free account), 100 (Plus) or 60 (an administrator's agent), counted for the connection as a whole. A business on one visitor connection would run into the messages before the chats,
and one customer's Stop would hold all of them. If it signs in with an account instead, handover links ask for **that account's** login, so its customers cannot answer them; only the business can. A business whose customers must answer themselves makes one visitor connection per customer.

## Where the other sections are

The section numbers did not change when this page was split.

| Sections | Page |
| --- | --- |
| 6 (waiting for the person, forms, links, tasks) | [waiting.md](waiting.md) |
| 7 and 8 (A2A and its call-backs) | [a2a.md](a2a.md) |
| 9 to 17 (limits, code and tables, special situations, tests, releases) | [protocols-build.md](protocols-build.md) |
