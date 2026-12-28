---
status: current
summary: Limits, code, tables, special situations, tests and releases of the MCP and A2A endpoints
covers: crates/modules/outside_agents/protocols/src/lib.rs, crates/modules/outside_agents/protocols/src/store.rs, crates/modules/chat/host/api/outside_port.rs
---

# Outside-agent endpoints: limits, code and tests

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Sections 9 to 17 of the protocols part. The words and short paths used here are explained at the top of [protocols.md](protocols.md).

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
| `mcp/links.rs`, `mcp/tasks.rs`, `mcp/forms.rs` | now: table `outside_task` and its statements; the choice between text, question and task; a form or choice as a question and its answer ([waiting.md](waiting.md), 6.2 to 6.4) |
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
| `src/api/mod.rs` | done: one `.merge(...)` line; rows in the route table (`access-sign-in.md` section 6) |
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

CREATE TABLE outside_task(         -- one row per MCP request that showed a form or link as a question, or ended as text
  request_id TEXT PRIMARY KEY,     -- ask id or direct call run id
  line_id TEXT NOT NULL,
  links_shown INTEGER NOT NULL,    -- number in the key open-N
  asked TEXT,                      -- id of the request to the person that the present form or link is for
  link TEXT,                       -- digest of the present link, or the name of the form, which ends in ":again" when shown the second time; another one gets the next number
  answered TEXT CHECK(answered IN ('accept','cancel','decline')),  -- to the present form or link
  ended_as_text INTEGER NOT NULL DEFAULT 0,              -- section 6.4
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
| Token audience, kinds, cookies | `access-sign-in.md`, `access-data.md`; here one test that every POST route of this router sits behind `outside::bearer`, and that the card route takes no token |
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

The order and the "Needs" in [releases.md](releases.md), section 6, replace the ones here (P1 needs R3, P4 to P6 need A6 and H4).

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

- The clients tried live are in [releases.md](releases.md), section 7.1. Open: ChatGPT with URL elicitation, and how Claude reacts to 429 and to a plain 403.
- Cloudflare: that it passes on a client's hang-up (if not, an abandoned ask runs to its end), the 100 s limit, and that leading spaces keep a blocking call open.
- That every A2A client's JSON reader accepts leading white space; the standard allows it.
- The exact MUST rows of the a2a-tck that need its scripted agent, and which task scenarios of the conformance suite can run without its test tools; to be listed when first run.
- The message-review path (`manager_review`) for a visitor's ask was read, not run.
- Cost of `task_view` per read; `handover.md` has not measured it. The sender reads at most 200 asks a pass.
- That a client model reliably fills in `_conversation`. If it leaves it out, calls for several people land in one chat. This matters only to a business serving many people; the documentation tells it to have its own program set the label.
