---
status: planned
summary: MCP and A2A endpoints, waiting, call-backs (outside agents, part of the plan)
covers: crates/modules/outside_agents/protocols/src/*, crates/modules/outside_agents/host/src/card.rs, crates/web-egress/src/lib.rs, crates/modules/chat/host/api/outside_port.rs
---

# Design: the MCP and A2A endpoints

> **Planned.** Nothing here is live until its release is marked done in the [overview](../outside-agents.md), which wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.
>
> **Built: P1**, the shared core of an ask (sections 10.1 to 10.3 say what exists), **P2**, "ask the agent" over MCP with ordinary text (sections 1 to 4 and 6.1, limits of 9), **P3**, "act as the agent" over MCP with ordinary text (section 5), **P4**, waiting for the person over MCP with URL elicitation and tasks (section 6), **P5**, the A2A address with its card (section 7), **P6**, links to the person over A2A (section 7.4), and **P7**, A2A call-backs (section 8). The app-wide switch is off at first, and then every address answers 404.

Part "protocols" of the build plan for outside agents. 2026-12-24. App source read at commit `9deb54c68`; nothing was built, changed or tested live.
C1 to C4 are the user's corrections, listed in section 2.1 of the overview. Path prefixes: `CHAT/` = `crates/modules/chat/host/`, `NOTIF/` = `crates/modules/notifications/`.
Read against `access.md`, `direct-tools.md` and `handover.md` as they stood on 2026-12-24, 20:04. They were corrected afterwards; the overview is the authority where a file still differs.
Every message shape below was compared with the specification pages (MCP 2026-07-28 and its schema, SEP-2663, SEP-3415, A2A 1.0 text and proto, Claude's connector and Claude Code pages) on 2026-12-24.
The app's own refusals, runs and storage are reused. This part adds two protocol front doors and one sender.

Words used here:
- **connection**: the stored record made at the consent page (`access.md`). It names the person or guest, the agent, one way in and the client.
- **line**: what stays the same when a connection is renewed after its 30 days: the same person or guest, agent, way in and client. Each connection carries a `line_id`. Chats, asks and tasks belong to the line, so they can still be used after a reconnect. A client that cannot prove it is the same gets a new line, and for a visitor a new guest (`access.md` decides this).
- **ask**: one message an outside agent sent to the app's agent, over MCP or A2A, followed until its answer. Stored in table `outside_ask`.
- **direct call**: one tool call an outside agent made over the "act as the agent" address. One short run, stored by `direct-tools.md` (`outside_calls`).
- **waiting request**: the stored "waiting for the person" record of `handover.md` (`person_requests`).
- **request id**: what the outside agent holds. It is the id of an ask, or of a direct call's run. A waiting request is reached only through one of these two; its own id is never sent.

---

## 1. Addresses

| Way (`access.md` `Way`) | Address, also the token's audience | Methods |
| --- | --- | --- |
| `mcp_agent` (ask the agent) and `mcp_tools` (act as the agent) | `{origin}/a/{short name}/mcp`, or `{origin}/mcp` for every agent | POST; GET and DELETE answer 405 |
| `a2a` | `{origin}/a/{short name}/a2a` | POST |
| A2A card, public | `{origin}/a/{short name}/a2a/.well-known/agent-card.json` | GET |

- Both MCP ways share an address: the connection holds the agent and the way the person chose on the connect page, and the endpoint serves the tools of that way. `Address` (`crates/modules/outside_agents/src/address.rs`) reads and writes all of them; the owner changes the short name ([overview](../outside-agents.md) 2.3).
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
| `WAIT_TASK` | 10 s | the same when the call declared the tasks extension: a quick answer still arrives directly, a long one becomes a task soon |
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
6. **Wait** up to `WAIT` (or `WAIT_TASK`) for a state that ends the wait: answered, failed, cancelled, refused, or waiting for the person.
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
**When a person is asked** (C1) is the app's ordinary rule, read live: the execution mode asks for this tool, or `tool.json` marks it `critical` and the Tool guard is on for the level (Abilities page, Runtime section) and enforcing for the agent. With the guard off, a critical tool follows the mode and is only recorded. On the default agent the guard is **off for the Operator level today**: the owner's outside agent in Auto is then asked nothing, and no tool in its list says that a person is asked.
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

## 6. Waiting for the person, over MCP

It covers approvals, credentials, Git access, website access and forms. Once the person saved, allowed, answered or refused, **the waiting action ends by itself** (C2); nobody has to tell the agent to continue:
- in an ask, the agent goes on with the outcome and the ask moves on to its answer;
- in a direct call to a request tool (`request_credential` and the like), that call ends: state `finished`, with the outcome as text: entered, already saved, allowed, closed without an answer, replaced by another request, or not answered in time. Never the secret. The outside agent then calls the tool that needed it;
- an approved direct call runs and its result is the answer.

One stored waiting request; how the person is asked depends on what **this one call** declared in `clientCapabilities`, on the kind of request, and on whether the person has an account:

| The call declares | A form or choice | Anything else, person with an account | Anything else, visitor |
| --- | --- | --- | --- |
| `elicitation.form` and `elicitation.url` | the form itself (6.2) | the link as a question (6.3) | text with the link (6.1) |
| `elicitation.form` only | the form itself | text with the link | text with the link |
| `elicitation.url` only | the link as a question; a visitor gets the text | the link as a question | text with the link |
| neither, or the older form | text with the link | text with the link | text with the link |

Each is the same in a call and in a task (6.4).

### 6.1 Ordinary text (always works)
Not an error:
> This needs the person you are working for: NEED
> Give them this link and ask them to open it: LINK (works once, until TIME)
> Do not open it yourself. As soon as you have shown them the link, call check_request with request_id "ID" at once, without waiting for them to write: it waits while they answer. While it says that they have not finished, call it again, for about 3 minutes in all; after that, ask them to tell you when they are done. Do not repeat the original call.

So the result arrives without a word from the person, as long as the client goes on after it showed the link. The page behind the link knows whether somebody waits for the answer (`handover.md` 6.2) and says so at its end.
A visitor never gets the link as a question: that form forbids a link that already gives access, and the visitor's link does, by the user's decision. As plain text no MCP rule is broken.
`check_request` and `cancel_request` always answer with text, whatever the call declared.
`check_request` gives the same unused link again; when it was opened, only that it was; with `new_link: true` a new one, which ends the earlier ones.

### 6.2 A form or choice, answered inside the outside agent
`mcp/forms.rs`. A question of `ask_user_form` or `offer_choices` is sent as MCP's form elicitation. It holds no link, so a visitor may have it too:
```json
{"resultType":"input_required",
 "inputRequests":{"open-1":{"method":"elicitation/create","params":{"mode":"form","message":"<title>: <prompt>",
   "requestedSchema":{"type":"object","properties":{"choice":{"type":"string","title":"Your choice","enum":["Blue","Red"]}},"required":["choice"]}}}},
 "requestState":"<request id>"}
```
- **Fields.** A choice is one field `choice` with the labels. A form's fields are `q01`, `q02` and so on, because clients may sort them by name; "something else" is a second field `q01_other`. Text, long text, email, number, radio, select and multiple choice are translated. A form that takes files, or whose options are empty or stand there twice, is not: it is handed over with the link.
- **The answer** goes through the chat's own admission and is checked there again (`ChatPort::answer_form`). The card then says "Answered through NAME". It is stored as given through the outside agent (`answered_through` on the message, the form and the run): it is **not** the person's own request for the Tool guard, and it approves nothing.
- **Closed (`cancel`, `decline`), or not taken by the app** (a missing field, a choice that is not on the list): the request stays open and the same call answers with the text and link of 6.1. The form is not shown a second time.
- **Never by a form:** approvals, credentials, Git access, website access and "Let NAME continue". They are answered in the app alone.
- After the person's Stop a form is no longer taken from the outside agent; it stays open in the app.

### 6.3 The link as a question
```json
{"resultType":"input_required",
 "inputRequests":{"open-1":{"method":"elicitation/create","params":{"mode":"url","message":"<NEED>","url":"<LINK>"}}},
 "requestState":"<request id>"}
```
The client calls the tool again with `inputResponses` and `requestState`. `requestState` is only the request id: looked up, it must belong to this line, and the tool and arguments must be the same (ask: `body_digest`; direct call: `direct-tools.md`'s `call_key`), else `-32602`. It carries no authority, so it needs no signature.

| Answer | What happens |
| --- | --- |
| `accept` | means "the person said yes to opening the link", never an approval. A client with tasks gets a task, which brings the result by itself. Any other waits up to `WAIT`. Finished: the real result. Not finished: isError "The person has not finished yet. Call check_request with request_id ...". The same link is not sent again (Claude's documented rule) |
| `decline`, `cancel` | the request stays open: "Nobody answered yet", with the request id and "Call cancel_request to end it." `decline` is not taken as the person's no: Claude's documentation says it answers `cancel` or `decline` at once when it cannot show the request, and for a link it refuses the person can only decline. The person's no is given in the app |

A link is sent as a question once. The same call again, or an answer to another question than the one sent, gets the text of 6.1 with `isError`. `inputResponses` without `requestState`, and either of them in a wrong shape, is `-32602`: without its state the call would start the work a second time. Going on this way starts nothing, so it is not counted as a call.

If the client never calls again, nothing is lost: the server continues by itself once the person acts.

### 6.4 Tasks declared
After `WAIT_TASK` (`ask_agent` and the agent's own tools only). A call whose person is needed within that time is **not** made a task first: it asks directly, because a question in the answer to a call is shown at once, while one inside a task is something the client's model has to bring up:
```json
{"resultType":"task","taskId":"<request id>","status":"working","statusMessage":"...",
 "createdAt":"...Z","lastUpdatedAt":"...Z","ttlMs":null,"pollIntervalMs":5000}
```
The ask or call is stored before the reply is sent. `ttlMs` is null: the task lives as long as its chat.

- `tasks/get` → `resultType:"complete"`, the task fields, and `result` (the exact tools/call result) when `completed`, or `inputRequests` when `input_required`.
- Statuses: `working`; `input_required` (a form or a link that this client can show, by the table above; it is repeated on every look until it is answered); `completed` (also for tool errors and refusals, with `isError`); `cancelled`. `failed` means a protocol error, which does not occur after a task exists.
- When a person is needed but this client cannot show the question (as in `claude -p`, or a visitor's link), or the person closed the question, the task becomes **`completed` with the text of 6.1**, and `check_request` follows the same request; later reads of the task give the link again. Not `input_required`, because Claude Code cancels a task whose question it cannot show; not `working` with the link in `statusMessage`, because that text need not reach the model, and the person would never see the link. A task that ended this way stays ended. One look that declares less than the one that got the question does not end it: it reads `working`.
- `tasks/update`: `accept` of a link hides the question; the task shows `working`, and the page behind the link says that it goes on by itself. A filled-in form is answered as in 6.2. Only `tasks/cancel` ends the work. Unknown or already answered keys are ignored. A new question for the same work gets a new key (`open-2`), because keys may not be reused. Result `{"resultType":"complete"}`.
- `tasks/cancel` → as `cancel_request`; result `{"resultType":"complete"}`.
- Unknown id: `-32602`.

A direct call that is only looked at as a task keeps the messages its person wrote until its text is read.

What the client answered to the present question (`accept`, `cancel`, `decline`), and whether a task was already completed with the text, are kept in table `outside_task` (10.2), so every restart gives the same view. A form is named there by its request; no word of the answer is stored.

## 7. A2A 1.0

### 7.1 Card
The public card answers without a token. Visitors allowed for A2A (`access.md` section 7, the whole rule): full card. Otherwise a **sign-in card**: name "WebAgent agent", description "Sign in to see this agent's details.", one skill with the same text, the address and the sign-in scheme. An A2A client learns how to sign in only from a card, so a bare 401 would leave most of them stuck.
The sign-in card is the same for every well-formed agent id except for the address itself, also for an id that does not exist, so it tells nothing about any agent. App-wide switch off or a malformed id: 404.
```json
{"name":"<agent name>","description":"<agent description>","version":"<release version>",
 "supportedInterfaces":[{"url":"{origin}/a/{short name}/a2a","protocolBinding":"JSONRPC","protocolVersion":"1.0"}],
 "capabilities":{"streaming":true,"pushNotifications":true,"extendedAgentCard":true,
  "extensions":[{"uri":"{origin}/a/extensions/checked-callback/v1","required":false,"description":"Call-back addresses must return a code; see section 8"}]},
 "securitySchemes":{"webagent":{"oauth2SecurityScheme":{"flows":{"authorizationCode":{"authorizationUrl":"...","tokenUrl":"...","refreshUrl":"...","scopes":{"agent":"Use this agent"},"pkceRequired":true}},"oauth2MetadataUrl":"..."}}},
 "securityRequirements":[{"schemes":{"webagent":{"list":["agent"]}}}],
 "defaultInputModes":["text/plain"],"defaultOutputModes":["text/plain"],
 "skills":[{"id":"chat","name":"Ask <agent name>","description":"<agent description>","tags":["chat"]}]}
```
- Name and description come from table `agents` (`crates/modules/storage/host/src/agent_plane.rs:28`). An empty description becomes "An agent on WebAgent."; the card requires one.
- `GetExtendedAgentCard` (token required) returns the full card for this person. Same builder, one flag.
- The address of the extension is only its name; nothing is served there. Its description holds the whole rule, so that a client's author needs no other text.
- The app's outer layer sends the card with no-store. The specification only recommends a cache time, so that layer is not changed.

### 7.2 Methods
Every request: `Content-Type: application/json`; version from header `A2A-Version` or query `A2A-Version`. Missing (which means 0.3) or not `1.0` → `-32009`, saying that only 1.0 is served.

| Method | Behaviour |
| --- | --- |
| `SendMessage` | sections 7.3, 7.4 |
| `SendStreamingMessage`, `SubscribeToTask` | section 7.5 |
| `GetTask` `{id, historyLength?}` | the task |
| `ListTasks` | this line's tasks only, its live ones refreshed first. `pageSize` 1-100, default 50; order `state_at` newest first, then id; `pageToken` = Base64 of the last (`state_at`, id); filters `contextId`, `status`, `statusTimestampAfter`; artifacts only with `includeArtifacts`; result `{tasks,nextPageToken,pageSize,totalSize}`; `nextPageToken` is always there, `""` on the last page |
| `CancelTask` `{id}` | port `stop_run`; returns the cancelled task; already ended → `-32002` |
| `Create`, `Get`, `List`, `DeleteTaskPushNotificationConfig` | section 8.1. `Get` and `Delete` take `{taskId, id}`, `List` takes `{taskId}` and has one page. A task or configuration that is not this line's: `-32001`; a task that has ended takes no new one: `-32004` |
| `GetExtendedAgentCard` | section 7.1 |
| any other | `-32601` |

Task id = ask id. `contextId` = chat id. A task keeps its id when the person's answer starts a second run in the chat: `handover.md`'s `task_view` follows from the first run to the last (section 10.3).

### 7.3 `SendMessage` from start to finish
1. `message.role` must be `ROLE_USER`, `messageId` 1-128 characters, at least one part; else `-32602` with `google.rpc.BadRequest` naming the field.
2. `taskId` given. Unknown to this line → `-32001`. Ended → `-32004`. Different `contextId` → `-32602`. Still live → `-32004`, reason `TASK_BUSY`: "This task takes no further messages. Wait for it, cancel it, or start a new task." (Section 14, deviation 2.)
3. `contextId` given: it must be an A2A chat of this line, else `-32001`, reason `CONTEXT_NOT_FOUND`; a caller's own id is never accepted or replaced. If the chat has live work → `-32004`, reason `CONTEXT_BUSY`, with the live task's id in `taskId` if the live work is an ask, without it if it is the person's own.
4. Inline `configuration.taskPushNotificationConfig`: check the address first (section 8). A failure refuses the whole message; nothing was started.
5. Ask row with `dedupe_key` = `"m:"` + SHA-256(`messageId`), plus the digest of the parts. Same id and same parts → the same task. Same id, other parts → `-32602`. A sender that serves many people must therefore make its message ids unique over all of them, as A2A expects.
6. Person's stop (`-32004`, reason `STOPPED_BY_PERSON`, with the text and link), chat, files (7.6), admission, `run_id`: as section 4.2.
7. `returnImmediately: true` → `{"task":...}` at once. Otherwise wait until the task has ended or needs the person.

**Waiting behind Cloudflare.** The specification says a blocking call MUST wait. After all checks passed, the server sends status 200 and headers, then one space every 15 s, then the JSON object. Leading white space is valid JSON. After 3,600 s (the app's stream limit) it returns the task in its present state.

### 7.4 States

| App | `TASK_STATE_` | `status.message` |
| --- | --- | --- |
| admitted, no run yet (message review), or run `queued` | `SUBMITTED` | none |
| `running`, `ready`, `resuming`, `waiting_gate`, `waiting_external`; `recovery` | `WORKING`; for an uncertain write with the text "The app cannot tell whether an action took effect. The person must look at the chat." | as stated |
| an open waiting request that stops the work: approval, credential, form, site or Git access | `AUTH_REQUIRED` | the text of 6.1 with the link, naming GetTask instead of check_request |
| `completed` with no open waiting request | `COMPLETED` | none; the answer is the artifact |
| `cancelled`; `stopped` with `stopped_by:"user"` | `CANCELED` | "Stopped." |
| `failed`, other `stopped`, `paused` | `FAILED` | the run's public error |
| message review refused it | `REJECTED` | the app's text |

- `INPUT_REQUIRED` is never used: it would invite the outside agent to answer, but forms are for the person. A question the agent asks in plain text is simply its answer; the caller sends the next message with the same `contextId`.
- An ended state is final for the outside agent, even if the person later resumes the run in the app.
- Nothing the caller sends can approve anything. The state change is only information.
- A cancel that cannot stop the work now (a message in review, an unsettled write) returns the task as it stands.
- The link in `status.message` is made when the state is first read, and every read, list and stream shows the same one while it is unused. Once it was opened the text says when, without a link. `GetTask` has no field to ask for a new one, so a read makes a new link once the last one is over its hour, **or was opened at least 5 minutes ago and the request still waits**: the page may be lost, and waiting out the hour would lock the person out. The new link ends the older ones and the open page with them only when it is opened. At most 24 links per request; after that the text says that the person can answer in the chat in the app, and otherwise to cancel and ask again.
- A request that is answered between the look at the work and the making of the link reads as `WORKING`.

### 7.5 Streaming
`text/event-stream`, each `data:` line one JSON-RPC response with the request's id. First `{"task":...}`; then `statusUpdate` for each state change, and while the task waits for the person also for a new link or an opened one (looked at every 15 s); at the end one `artifactUpdate` with the whole answer (`append` false, `lastChunk` true), then `statusUpdate` with the end state, and the stream closes. It stays open during `AUTH_REQUIRED`: A2A section 7.6.1 recommends that when the person acts outside the protocol, although its section 11 speaks of closing at such states. Text is not sent piece by piece in this version.
- Built like `events` (`src/api/chat.rs:140`): one `stream_slot` (32 per person, counted apart from the person's own pages; a blocking call holds one too), a probe each second, a comment line every 15 s, 3,600 s at most, and `still_open` every 3 s. When that check fails the stream ends, without another event.
- `SubscribeToTask` on an ended task → `-32004`. After a lost stream the caller subscribes again and gets the present task first. A lost stream does not cancel anything: the caller has the task id from the first event. (If it was lost before the first event was written, the `messageId` finds the task again.)

### 7.6 Parts and files

| Part received | Handling |
| --- | --- |
| `text` | joined with empty lines to the message; 65,536 bytes in all, as in the app |
| `data` | added to the message as JSON text under "Data from the caller:" |
| `raw` | stored through the existing upload (`crates/modules/files/host/api/uploads.rs:179`) with an upload id of its own, so all type, size, storage and extraction rules apply, then attached to the message (`attachment_ids`). The 2 MB body limit allows about 1.4 MB per message; at most 10 files. A file needs its `mediaType`; one the app does not take is `-32005`. Files of a message that is not taken are removed again |
| `url` | `-32005`: "Send the file's bytes; addresses are not fetched." The app would otherwise fetch any address a stranger names |

Answer: one artifact `{"artifactId":"answer","parts":[...]}`: a text part, then one `raw` part per attached file, up to 1 MB of files together (in `ListTasks` for the whole page). A larger one becomes a text part with its name and size and "available in the app chat". Bytes are read with `attachment_bytes` (`crates/modules/files/host-storage/src/attachments.rs:48`). `acceptedOutputModes` without `text/plain` or `text/*` or `*/*` → `-32005`.
`history` is returned only when `historyLength` > 0, and then holds this task's own message only. The rest of the chat, including what the person typed, is not sent.

### 7.7 Errors
`{"jsonrpc":"2.0","id":...,"error":{"code","message","data":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason","domain":"a2a-protocol.org","metadata":{}}]}}` with HTTP 200, except section 2's refusals and 429. Reasons that are ours use domain `webagent`.

## 8. A2A call-backs

### 8.1 Registering
`CreateTaskPushNotificationConfig` (or inline in a message): `{taskId, id?, url, token, authentication?}`. In this order:
1. The task is this line's and has not ended.
2. `url`: https, port 443, a DNS name, no user name, password or fragment, at most 2,048 characters.
3. `token` is required: `whsec_` followed by Base64 of 24 to 64 bytes, else `-32602` explaining the form. It is the signing key. It is stored sealed and never sent anywhere.
4. At most 5 configurations per task, else `-32004`. At most 5 checks a minute per connection and 10 a minute per target host name over all connections (`login_attempts`). Over: 429.
5. **Code check**, unless this connection already has a checked configuration with the same `url` from the last 24 hours. The server posts, signed like every delivery:
   `{"type":"verification","challenge":"<32 random bytes, base64url>"}`. The address must answer 2xx within 10 s with `{"challenge":"<the same>"}`; compared in constant time; at most 4 KB read. The object must hold nothing else: an address that only repeats what it gets confirms nothing. The credentials of `authentication` are sent with the check, too. This is the verification form of MCP's Events extension (SEP-3415).
6. Ask `still_open` again and store the configuration, unless the task ended meanwhile. Without an `id` it gets one made from the task and the address, so the same request again adds nothing; the same `id` replaces. Result: the configuration with its id. `token` and `authentication.credentials` are left out, here and in Get and List.

With a message, steps 2 to 5 come before anything starts, and step 6 after the admission; a task that ended by then is answered with its end and gets no call-back.

Everything happens inside the request, so there is no "unconfirmed" state to store. Two requests at once for one address may check it twice; harmless.

**Refusal** when the check fails: `-32602`, reason `CALLBACK_NOT_CONFIRMED`, metadata `{"category": connection_refused | timeout | tls_error | address_refused | http_3xx | http_4xx | http_5xx | challenge_failed}`, message: "The call-back address did not return the code. Nothing was registered. Use SendStreamingMessage, SubscribeToTask or GetTask instead." The answer of the address is never repeated: otherwise the check could be used to look around networks.

**A receiver that cannot return the code** (any ready-made A2A receiver today: A2A recommends such a check but gives no format) gets this refusal and has streaming and polling. There is no way round it. Such a receiver may also look for A2A's `X-A2A-Notification-Token` header; that is not sent, because the token is the signing key.

### 8.2 Sending
- One sender loop in the API process (`callbacks_sender::run`, started by `service`). Every 2 s it takes the live asks that have a call-back (at most 200 a pass; a waiting ask every 10 s) and refreshes them (10.3). A change writes the new state and one delivery per configuration in one transaction, whoever saw it first. Waiting for the person is told once for each request to them, so a second request is told, too; a link that runs out later is not, `GetTask` gives the new one.
  Reading the state itself, instead of listening to `notification_outbox`, also catches the changes that are not run events (a credential or form request opened, the next run after an answer), needs no hook in other parts, and is right after a restart or rollback by itself. Without live call-backs it is one indexed query that finds nothing.
- Body: `{"task": <the whole task>}`, content type `application/a2a+json`, built **when sending** from the encrypted store. It holds the final answer and files; nothing of it is stored with the delivery. Before building it, `still_open` is asked: paused, the delivery waits a minute, which counts as no attempt; ended, the configuration and its deliveries are removed.
- **The code is asked for again** before a delivery when the last check is over a day old: a domain can change hands. Without it nothing is sent and the attempt counts as failed.
- Headers: `webhook-id` (`msg_` and random characters, the same on every retry; `msg_verification_` for the code check), and, made new for each attempt, `webhook-timestamp` and `webhook-signature: v1,<Base64 HMAC-SHA256(key, id.timestamp.body)>` with `webagent_accounts::hmac_sha256` (`crates/modules/accounts/src/lib.rs:43`); `Authorization: {scheme} {credentials}` if the configuration has them (A2A requires it).
- Network rules: resolve once (3 s), every address must be public (`webagent_platform::egress::public`), connect to exactly those addresses, no proxy, no redirect, 15 s in all, at most 1 KB of the answer read. `https::post` in `webagent-outside-agents-host` is the one such request; the session call-backs (`NOTIF/host/callbacks.rs`) use it as well, and client documents its sibling `https::read`.
- 8 at once, at most 2 to one host name. 2xx = delivered. Otherwise retry after 10, 60, 300, 900, 3,600 s, 6 attempts (`callbacks::retry_at` with `Settings::default()`, `NOTIF/src/callbacks.rs`), then failed. A 410 removes the configuration. One configuration gets its messages one after the other.
- One slow receiver cannot hold others up. If a newer state exists, the older undelivered one of the same configuration is dropped: the body always shows the present state.

## 9. Limits as clients see them

Counting is `access.md`'s (section 9 there): `requests_per_minute` (120) in the middleware for every request, `calls_per_minute` (60) through `admit_call` for a call that starts work: `ask_agent`, a direct tool call, `SendMessage`, `SendStreamingMessage`. `check_request`, `cancel_request` and task reads count only as requests. `load_skill` is a direct call; close calls are charged as one message (`direct-tools.md` section 9), so reading guides does not use up the daily messages.

| Limit reached | MCP `tools/call` | A2A |
| --- | --- | --- |
| `calls_per_minute` | 200, isError "Too many calls. Wait N seconds." | 429, `Retry-After`, `-32603`, reason `RATE_LIMITED`, metadata `retryAfterSeconds` |
| `requests_per_minute`, any method | 429, `Retry-After` | the same |
| daily or member allowance, plan, run queue, storage, stop switch, agent unavailable | 200, isError, the app's own text | task not created; `-32603`, reason `REFUSED`, the app's own text |

`tools/call` gets text because the calling model reads text and can wait; how Claude treats a 429 is not documented.
The person's allowance is charged by the ordinary admission for asks and by `direct-tools.md` for direct calls. Nothing is counted here.

## 10. Code: types, tables, calls

### 10.1 New crate and what changes in existing code
`crates/modules/outside_agents/protocols` (package `webagent-outside-protocols`), beside `access.md`'s `webagent-outside-agents` and `/host`, `direct-tools.md`'s `/run`, `crates/modules/chat/person_requests`. Depends on those, `webagent-app-state`, `-host-core`, `-storage-host`, `-accounts`, `-platform`, `-files`, `-boundary`. Built like `webagent-push`: it makes its own router.

| File | Holds |
| --- | --- |
| `lib.rs` | now: `ChatPort`, `pub async fn service(app, chats, net, origin)` (makes the tables, then sends call-backs), `pub fn router(chats, tools, origin) -> Router<App>` |
| `caller.rs` | now: the check of token, connection, person, level, switches and limits for every protocol (`access.md` section 5) |
| `person.rs` | now: the link for the person and the text after a Stop, for both protocols |
| `asks.rs` | now: `ask`, `ask_with_files`, `read`, `list`, `cancel` and the private `refresh` |
| `store.rs` | now: table `outside_ask` and its statements |
| `mcp/links.rs`, `mcp/tasks.rs` | now: table `outside_task` and its statements; the choice between text, question and task (6.2, 6.3) |
| `mcp/{mod,wire,common,ask,direct,person}.rs` | now: sections 3, 4 (`ask.rs`), 5 (`direct.rs`) and 6.1, with the sentences they send |
| `a2a.rs`, `a2a_{wire,card,task,stream}.rs` | now: section 7. `a2a_router(chats, net, origin)` holds both routes |
| `callbacks.rs`, `callbacks_{store,sender}.rs` | now: section 8. `Post` is how a message reaches an address: `Network` is `https::post`, tests bring their own |

**The chat code is not a crate.** `CHAT/**` has no `Cargo.toml`; it is compiled into the root package by `#[path]`. The new crate cannot call it. So it defines a small trait that the root implements in `CHAT/api/outside_port.rs` (`Chats`):
```rust
pub trait ChatPort: Sync {
    async fn open_chat(&self, app: &App, from: &Connection) -> Result<String, ApiError>;
    async fn close_unused_chat(&self, app: &App, chat: &str) -> Result<(), ApiError>;
    async fn send(&self, app: &App, from: &Connection, chat: &str, message: OutsideMessage<'_>) -> Result<Admitted, ApiError>;
    async fn store_file(&self, app: &App, chat: &str, file: &OutsideFile) -> Result<String, ApiError>;
    async fn admitted(&self, app: &App, chat: &str, ask_id: &str) -> Result<Option<String>, ApiError>;
    async fn stop_run(&self, app: &App, chat: &str, run: &str, request: &str) -> Result<(), ApiError>;
}
pub struct OutsideMessage<'a> { pub ask_id: &'a str, pub text: &'a str, pub files: &'a [String] }
pub struct OutsideFile { pub name: String, pub media_type: String, pub data: String }
pub enum Admitted { Run(String), Busy, Held(String) }
```
Direct calls reach the app through `ToolPort` of `/run` in the same way (`CHAT/api/outside_calls_port.rs`, `Tools`): `chat`, `open_chat`, `offered`, `stop_run`.

(The futures are declared `Send`; callers are generic over the port, nothing is boxed.) `app` is the request's own, already scoped to the account by the middleware. A message that is reviewed first is `Run` too: its run gets the review's id. A refusal is an `ApiError`; below 500, and 507, its text may go to the caller. `close_unused_chat` removes the chat of a first message that was refused, so that refusals do not fill the person's chat limit. `store_file` stores one file through the ordinary upload and returns its id.

Changes in existing functions:

| Function | Change |
| --- | --- |
| `send_message` (`CHAT/api/message_admission.rs`) | done: it calls `send_message_from(.., None)`; an ask passes its connection. Then the stop words are not read; where a message would enter the follow-up queue or a shared chat's queue the answer is `Busy` and nothing is stored, also while messages of the person are held there; an outside agent its person stopped gets `Held` with the id of the waiting `continue` request, read before the message replaces paused or stopped runs of the chat and again in the transaction that would store it; while a run of the person's own is paused there the answer is `Busy`; `run.outside` (kind `ask`) is set and the model is told that an outside agent wrote. The chat label's `connection_id` moves to the connection of the newest ask in the same transaction |
| `command` (`src/api/chat.rs`), `prepare_session_id` (`sessions.rs`, with `handover.md`'s label), `upload` (`uploads.rs`) | called, not changed here |
| `admit_shared_message` (`crates/store-host/src/participation.rs`) | done: `admit_shared_message_on` does the same in the caller's transaction |
| `src/api/mod.rs` | done: one `.merge(...)` line; rows in the route table (`access.md` section 6) |
| `src/app.rs` | done: one line starts `service` |
| root `Cargo.toml` | crate in `members`, `default-members` and dependencies (reserves `module:workspace`) |

Because an outside message is refused while anything runs in the chat, it never enters the follow-up queue, so `handover.md`'s problem 6 (an outside message slipping into the person's own run) cannot arise.

### 10.2 Tables (in `app.db`, created at start with `IF NOT EXISTS`)
All four tables exist.
```sql
CREATE TABLE outside_ask(
  id TEXT PRIMARY KEY,             -- UUID v4: request id, A2A task id, client_message_id
  line_id TEXT NOT NULL,           -- who may read it; the same after a reconnect
  user_id TEXT NOT NULL,           -- whose database holds the chat
  session_id TEXT,                 -- the chat; NULL until created
  run_id TEXT,                     -- the first run; NULL until admitted; never changes afterwards
  dedupe_key TEXT,                 -- sections 4.2 and 7.3; MCP: NULL without chat_id and after the end
  body_digest TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('submitted','working','waiting','completed','failed','cancelled','rejected')),
  reason TEXT,                     -- a fixed category for failed/rejected, never chat text
  created_at INTEGER NOT NULL,     -- milliseconds
  state_at INTEGER NOT NULL,       -- milliseconds
  UNIQUE(line_id, dedupe_key));     -- SQLite treats NULLs as different
CREATE INDEX outside_ask_list ON outside_ask(line_id, state_at DESC, id);
CREATE INDEX outside_ask_chat ON outside_ask(session_id);
CREATE INDEX outside_ask_live ON outside_ask(state_at) WHERE state IN ('submitted','working','waiting');

CREATE TABLE outside_task(         -- one row per MCP request that showed a link as a question or ended as text
  request_id TEXT PRIMARY KEY,     -- ask id or direct call run id
  line_id TEXT NOT NULL,
  links_shown INTEGER NOT NULL,    -- number in the key open-N
  asked TEXT,                      -- id of the request to the person that the present link is for
  link TEXT,                       -- digest of the present link; another one gets the next number
  answered TEXT CHECK(answered IN ('accept','cancel','decline')),  -- to the present link
  ended_as_text INTEGER NOT NULL DEFAULT 0,              -- section 6.3
  updated_at INTEGER NOT NULL);
CREATE INDEX outside_task_old ON outside_task(updated_at);

CREATE TABLE outside_callback(     -- times of both tables: seconds
  ask_id TEXT NOT NULL REFERENCES outside_ask(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  connection_id TEXT NOT NULL,     -- the connection that registered it; deleted with it
  url_digest TEXT NOT NULL,
  host_digest TEXT NOT NULL,       -- for the limit of two at once to one host name
  sealed BLOB NOT NULL,            -- url, token, authentication
  checked_at INTEGER NOT NULL, created_at INTEGER NOT NULL,
  PRIMARY KEY(ask_id, id));
CREATE INDEX outside_callback_checked ON outside_callback(connection_id, url_digest, checked_at);

CREATE TABLE outside_delivery(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  ask_id TEXT NOT NULL, callback_id TEXT NOT NULL,
  webhook_id TEXT NOT NULL UNIQUE,
  event_key TEXT NOT NULL,         -- state + ':' + state_at, or 'waiting:' + request id
  status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed','cancelled')),
  attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER NOT NULL,
  last_error TEXT,                 -- a category of section 8.1
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
  UNIQUE(ask_id, callback_id, event_key),
  FOREIGN KEY(ask_id, callback_id) REFERENCES outside_callback(ask_id, id) ON DELETE CASCADE);
CREATE INDEX outside_delivery_due ON outside_delivery(status, next_attempt_at);
```
The run of an ask carries the connection it was started through (`run.outside.connection_id`): rights are checked for that connection, ownership by the line.
No message, answer, address or key is readable in `app.db`. Rows of a chat go when its directory row does (a trigger on `shared_sessions`, as `NOTIF/src/callback_storage.rs` does). Deleting one chat keeps that row, so there the next read of the ask finds the chat deleted, removes the ask and answers as for an unknown id. An ask nobody reads goes with the last connection of its line (a trigger on `outside_connections`). Two more triggers on `outside_connections` remove the call-backs of a connection in the transaction that ends or deletes it, whatever ends it. Finished deliveries, and the configurations of tasks that ended, are deleted after 30 days, at most 500 an hour. A row of `outside_task` goes with its ask or the last connection of its line; those unchanged for 30 days are deleted when a new one is made, at most 500 a pass.

### 10.3 State of an ask
`asks::refresh` follows the work and saves a state only when it changed (`UPDATE ... WHERE id=? AND state=?`); besides it, only a refused admission (`rejected`) and a cancel write one. It calls `requests::followed(store, run_id)`, `task_view` with the last run's id, which goes from the first run over the person's answers to the last one; for an end it reads that run's status. `Finished` gives `completed`, `cancelled` or `failed`; a stopped or paused run that nobody continues by itself gives `cancelled` when the person stopped it, else `failed`. A message in review is `submitted`; one refused there is `rejected`. `reason` is one of `agent_off`, `review`, `review_error`, `not_started`, `stopped`, `failed`, `removed`. The deliveries of call-backs join the same transaction (`store::set_state`).
```
(new) -> submitted -> working <-> waiting -> completed | failed | cancelled
              \-> rejected                 (ended states never change)
```
One exception: an admission slower than 60 s takes back the `not_started` that a read wrote meanwhile.

A cancel stops the last run (`stop_run`, request `outside-cancel-{ask id}`) and ends what the person was still asked for it, so a late answer starts nothing. A message still in review, and a write with an unknown outcome, go on.

Callers: every read of an ask, so an answer never depends on a loop; `ListTasks`, first for the newest 100 live asks of this line, then the query; the sender loop for asks with a call-back. An ask nobody reads keeps an old state in its row, which harms nothing. `state_at` is when the change was seen.

## 11. Special situations

| Situation | What happens |
| --- | --- |
| **API restart** | open HTTP calls and streams break. Asks, tasks and waiting requests are stored. MCP callers holding an id use `check_request` or `tasks/get`; A2A callers `GetTask` or `SubscribeToTask`. Deliveries left in `sending` for 60 s become `pending` again; the receiver may get one twice, with the same `webhook-id` |
| **Restart between the ask row and the admission** | `run_id` is NULL. `refresh` calls the port's `admitted`, which reads the message receipt (`receipt:message:{chat}:{actor}:{ask id}`). Found: `run_id` is filled in. Not found after 60 s: `failed`, reason `not_started`; the caller may ask again |
| **Loop restart** | unchanged: runs recover by themselves |
| **Same request again** | MCP with `chat_id`: joins the live ask; after its end it is a new question. MCP without `chat_id`: a new ask in a new chat; critical and duplicate-protected tools are still guarded by the action ledger within one account. A2A: same `messageId` gives the same task for good. Direct call: `direct-tools.md` section 8 |
| **Two different asks at once in one chat** | the second is told the chat is busy. The admission's per-account lock (`app.gate.accounts`) makes the check safe. In different chats both run, within the person's ordinary limits |
| **A switch goes off** (app-wide or level) | **paused**: the next request gets 403, or 404 when the whole app is switched off; open streams and blocking calls end within 3 s without an answer; `still_open` stops the runs at their next step; call-backs wait. On again: works on without a new sign-in |
| **Connection cancelled, 30 days over, account changed** | **ended**: 401; its runs are stopped (`access.md` section 10); its call-back configurations are deleted by a trigger in the same transaction (section 10.2); the chats stay. After a reconnect on the same line the caller can use its chat ids, request ids and task ids again; call-backs must be registered again |
| **The outside agent calls from another address** | nothing changes: a connection is known by its token, never by the caller's address (C4) |
| **The person saves a credential after the outside agent has gone** | the waiting action ends and an ask runs on to its answer; the answer waits in the chat and for the next `check_request`, `GetTask` or call-back |
| **Caller cancels** | sections 4.3, 6.3, 7.2. While a writing tool is running, the run becomes `recovery` with an uncertain write (`src/api/chat.rs`, `"cancel"`): the state stays `working` with the text of 7.4 until the person settles it |
| **Person stops the run in the app** | `cancelled`: "Stopped.", and nothing new from this client for this person and agent, in any chat or way, until the person lets it continue |
| **Person types into the chat of an ask** | an ordinary message to the app's agent, in the running run or in its own. Its own run is not an ask and is not reported |
| **Chat deleted** | rows go with it; ids become unknown |
| **Rollback to the previous release** | the older program has no such routes: 404. Its queries never touch the new tables, and no existing table or stored document changes shape through this part. Runs started by asks are ordinary runs and finish. After rolling forward, the next read or pass of the sender corrects every live row. Deliveries due meanwhile are sent late |

## 12. Security rules and their tests

| Rule | Test (in the new crate unless stated) |
| --- | --- |
| Token audience, kinds, cookies | `access.md`; here one test that every POST route of this router sits behind `outside::bearer`, and that the card route takes no token |
| Two people never see each other's asks | two real accounts, two guests that use the same client product, and two clients of one account: get, list, check, cancel, subscribe, call-back methods all answer "unknown", in the same words as for a made-up id |
| Conversations of one connection stay apart | same message twice without `chat_id` gives two asks and two chats; the same call under two `_conversation` labels gives two runs in two chats; a link of one never shows the other's history; `_conversation` never reaches the tool or the card |
| One connection is one guest | calls from three addresses reach the same guest; two connections of the same product get two guests |
| Rights are read live | end the connection, lower the level, switch off, during a stream and during a blocking call: ends within 3 s, no answer sent |
| Nothing a caller sends is an approval | `accept`, `tasks/update`, a message saying "approved", a repeated call: the waiting request stays open and the tool did not run |
| A visitor's link never goes into a URL elicitation | table test over all capability combinations, visitor and account |
| Tools and guidance are what the level allows, live | per level: the list equals the in-app agent's list minus the named exceptions; `load_skill` returns the full text for a tool, for an ability skill and for a skill the app keeps in its prompt; refused for an Off ability, another level's skill and `../`. A sentinel in the agent's instructions appears in no instructions field, list, card or error; `read_own_prompt` shows it only at a level that has that tool |
| A person is asked exactly when the app's rule says so | a critical and an ordinary tool, guard on and off, Ask, Auto, Plan: the list's sentence and the behaviour of the call agree |
| A secret never reaches the outside agent | save a sentinel credential during an ask and a direct call: outcome text, task, stream and call-back do not hold it |
| Link text and answer text never reach a log or `app.db` | sentinel search over captured logs and the raw database file |
| Call-back cannot reach private networks | private, loopback, link-local, mapped and mixed public/private DNS answers, a redirect to a private address, a name that changes its address between check and delivery |
| Call-back cannot flood a stranger | no delivery without the code; caps; wrong, late, missing or reflected-in-an-error code refused; error text holds only the category |
| Signature is right and its key is never sent | recomputed by the test's own receiver; sentinel key absent from headers and bodies |
| An outside text is marked as not from a person | run stamp present; saved approvals treat it as passed on (`crates/modules/engine/src/runtime/policy.rs:294`) |
| Files from strangers pass the ordinary checks | disallowed type, false name, too large, storage full; a `url` part makes no network request |

Tests check that live settings files parse and stay in bounds, never their present values.

## 13. Library or hand-written: hand-written

- `rmcp` (Rust MCP SDK) and the A2A Rust crates are not in `Cargo.lock`. `rmcp`'s server is built around its own service and session types, supplies no OAuth server, and has had security advisories. What is needed is six methods with fixed JSON; about 1,500 lines with tests of their own. The app's rule against new dependencies decides it.
- Used, all already locked: axum 0.8.9, serde_json 1.0.151, tokio, futures-util 0.3.34, reqwest 0.12.28 (rustls), sqlx 0.8, uuid 1.26.1, sha2 0.10.9, subtle 2.6.1, base64 0.22.1 (written `=0.22.1`), ring 0.17.14, chrono 0.4.45, tracing.
- `Cargo.lock` effect: one new `[[package]]` entry for the workspace crate and one line in the root's list. No version changes. `cargo-deny` needs no change.
- The official SDKs are used only as outside test clients (section 15).

## 14. Where this differs from the specifications

**Who cannot connect over A2A.** Only version 1.0 over JSON-RPC is served, and clients have no secret. Google's Gemini Enterprise documents A2A 0.3 over HTTP+JSON with a client ID and secret; Microsoft Copilot Studio documents a client ID and secret and the 0.3 method name `message/send`. Neither works with this version. Whether to add them is question 9 of the overview; `docs/outside-agents.md` says it plainly.

1. MCP: a hang-up during a direct tool call does not cancel it (3.4). An ask is cancelled as the specification says.
2. A2A: a message to a live task is refused, also in `AUTH_REQUIRED`, where accepting is a SHOULD. "Reject" is `CancelTask`. Accepting would put it into the follow-up queue, where it could start a second run that no task shows.
3. A2A: a blocking call returns an unfinished task after 3,600 s (7.3).
4. MCP 2025-03-26: batches refused (3.3).
5. A2A: call-back addresses must return a code (8.1). A2A recommends a check but gives no form, and names no field for a signing key; `token` is used for it.
6. A2A card without a cache time (7.1).
7. A2A: a stream stays open in `AUTH_REQUIRED` (7.5); the specification says both.
   A2A: the caller's message in `history` carries the task id as its `messageId`, because only a digest of the caller's own id is stored.
8. Visitor link: no difference, because it is sent only as text (6.1).

## 15. Tests against real clients

**In the build** (broker checks, no network): the crate's tests send recorded requests through the router with a fixture app and a fake `ChatPort`: every row of sections 2-8, both MCP generations, restart (a new `App` on the same files), two at once, hang-up. Recorded bodies come from the specifications' own examples and from real clients once captured. JSON answers are compared with the published MCP schema and the A2A proto field names by a list kept in the test, so no schema crate is needed.

**On the development app** (after release, by script from an operator computer; no model needed unless stated; each uses its own connection to a test agent of the shared test account and changes nothing others use, so none needs an idle app and none is a release gate):

| Client | How | What must pass |
| --- | --- | --- |
| MCP conformance suite | `npx @modelcontextprotocol/conformance@0.2.0 server --url http://127.0.0.1:PORT --scenario S`, for 2026-07-28 and `--spec-version 2025-11-25`. It cannot send a token and tests a local address, so a 40-line local forwarder (`tools/`, not in the app) adds the header | `server-stateless`, `tools-list`, `dns-rebinding-protection`, `caching` (list part), tasks capability, dispatch and header scenarios. Scenarios that need the suite's own `test_*` tools, prompts or resources are listed as expected failures with that reason. The full requirement set cannot pass on a server without them |
| MCP Inspector | `npx @modelcontextprotocol/inspector --cli ... --method tools/list`, `tools/call` | both generations |
| Claude Code | `claude mcp add --transport http`, sign in, ask, check, a tool call, a critical tool with the link (as the test account at a level whose Tool guard is on, or in Ask mode); again with `claude -p` | one model question each |
| claude.ai | custom connector, added by the user in their account | link shown and finished; task |
| ChatGPT | developer-mode connector, by the user | list, ask, text-with-link form |
| `a2a-sdk` 1.4.1 (Python) | small script: card, sign-in with a stored token, send, stream, list, cancel, subscribe | one model question; the rest with a cancelled task |
| a2a-tck | `./run_tck.py --sut-host http://127.0.0.1:PORT --transport jsonrpc --level must` through the same forwarder, which also rewrites the card's address | all MUST rows except those that need its scripted agent; each exception listed with its reason |
| Call-back receiver | a small receiver behind a temporary public address on the sidekick, once returning the code and once not | delivery with the final answer; clear refusal |

Python's own `urllib` is blocked by Cloudflare before it reaches the app (error 1010). The test scripts therefore set their own User-Agent; whether `httpx`, which `a2a-sdk` uses, passes unchanged is seen on the first run.

## 16. Releases

The order and the "Needs" in section 6 replace the ones here (P1 needs R3, P4 to P6 need A6 and H4).

Each is safe to roll back and leaves the app-wide switch off (`access.md` `outside_agents.enabled`). "Live" tests need the switch on; it is a plain on/off, so for the test period only the test agent has a level switch on. Names of other releases: A = `access.md`, R = `direct-tools.md`, H = `handover.md`. F = the app fix of C2 (credential and other requests finish by themselves), the first release of the whole plan.

| # | Content | Needs | Tests | Finished when |
| --- | --- | --- | --- | --- |
| P1 | crate, `outside_ask`, `ChatPort` and its root implementation, `Origin` in `send_message`; no route | A3 (with `line_id`), R2 (`run.outside`), H5 label | state table; admission with outside origin: "stop" is asked, busy refused, a repeat with a chat id gives one run, two first messages give two chats; every existing chat test unchanged | an ask made by a test runs and its answer is read back; the app behaves as before |
| P2 | the MCP address: both generations, three tools, text form | A5, H2 (`task_view`) | sections 2, 3, 4, 9, 11 | Inspector and Claude Code get an answer on the dev app; the expected conformance rows pass |
| P3 | the same address for `mcp_tools`: list, call, check, cancel, `_conversation` | R5 | section 5; every listed tool is accepted by `start_call` and no other, per level | Claude Code loads a tool's guide and runs a reading tool as visitor, member and administrator |
| P4 | waiting for the person: text with link, URL elicitation, tasks, `outside_task`. This is `handover.md`'s H6, built once, here | F, H3, H4 | section 6: every capability combination, visitor and account, every answer | an approval from Claude Code and one from claude.ai, and one credential request, are finished by the person, and the caller gets the result without repeating the action |
| P5 | A2A: cards, send, get, list, cancel, stream, files | P1, A5 | section 7 | `a2a-sdk` script and the tck MUST rows pass |
| P6 | A2A `AUTH_REQUIRED` | P4, P5 | 7.4, link renewal; opened and lost: a new link after 5 minutes, none before | the same approval through `a2a-sdk` |
| P7 | call-backs: check, sender, card flag | P5 | sections 8, 12 | the receiver test passes in both forms |
| P8 | `docs/outside-agents.md` set to current, client table with results, recorded requests of real clients added to the tests | all | ChatGPT and claude.ai by the user | the user has the list of clients that work and turns the switch on for everyone |

P2 to P4 are useful without A2A, P5 to P7 without MCP; the two rows can be built side by side after P1.

## 17. Not verified

- No client was tested live. ChatGPT: use of 2026-07-28, its time limit, URL elicitation. Claude: reaction to 429 and to a plain 403.
- Cloudflare: that it passes on a client's hang-up (if not, an abandoned ask runs to its end), the 100 s limit, and that leading spaces keep a blocking call open.
- That every A2A client's JSON reader accepts leading white space; the standard allows it.
- The exact MUST rows of the a2a-tck that need its scripted agent, and which task scenarios of the conformance suite can run without its test tools; to be listed when first run.
- The message-review path (`manager_review`) for a visitor's ask was read, not run.
- Cost of `task_view` per read; `handover.md` has not measured it. The sender reads at most 200 asks a pass.
- That a client model reliably fills in `_conversation`. If it leaves it out, calls for several people land in one chat. This matters only to a business serving many people; the documentation tells it to have its own program set the label.
