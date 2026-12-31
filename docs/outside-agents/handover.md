---
status: current
summary: Requests to the person of an outside agent - records, states, how the work goes on
covers: crates/modules/chat/person_requests/src/*, crates/modules/outside_agents/src/link.rs, crates/modules/outside_agents/host/src/handover.rs, crates/modules/outside_agents/host/src/links.rs, crates/modules/outside_agents/host-storage/src/handover.rs, crates/modules/outside_agents/host/src/following.rs
---

# Design, part "handover": everything that needs the person

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

C1 to C4 are the user's corrections, listed in section 2.1 of the overview.

Written 2026-12-24 against server commit `9deb54c68`, before anything was built.
"P" marks a provisional choice, with the alternative in one line.

## 0. Words used here

| Word | Exactly this |
|---|---|
| caller | the outside agent, through its connection |
| person | the human whose account (or guest account) the connection uses |
| request | one row in `person_requests`: one thing only a human can do |
| request id | that row's `id`, 64 hex characters, used inside the app and by the page. The caller only ever gets the id of its ask or of its direct call |
| link | `https://<app host>/handover#<token>`, handed by the caller to the person |
| handover page | the page behind the link, `web/handover/` |
| page credential | the visitor's one-chat bearer credential, made when a visitor link is opened |
| outside chat | a chat whose session record has `outside_agent` |
| direct chat / ask chat | an outside chat of the way `mcp_tools` / of the ways `mcp_agent` and `a2a` |
| person panel | the private panel stored in `module_state:core_ui:{session}` (credential, Git access, website) |
| outcome notice | the background-task notice the server stages when a person's request is answered, dismissed or replaced; release F1 adds it for every chat of the app |

## 1. From start to finish

1. A tool call in an outside chat needs the person. The run stops at the approval as today, or a tool opens a person panel or a form.
   In the same transaction one request row is written.
2. The caller gets, in the form it can handle (section 7): what is needed, the id of its ask or direct call, the link.
3. The person opens the link.
   - Visitor: the page shows what waits at once. Looking at it spends the link and gives this tab the page
     credential.
   - Member, operator, administrator: signed in, the same page shows what waits at once; signed out, it asks for the sign-in first. The link itself grants nothing.
4. The person answers. The answer and the settled request row commit together.
5. The server goes on without the caller:
   - approval: the loop runs the approved call from the stored run (already so today);
   - panel in an ask chat: the outcome notice starts the agent's next run, exactly as in the app's own chats since F1;
   - panel in a direct chat: the waiting call itself ends with the outcome ("The person entered the credential NAME"). No model runs. The caller calls the tool it needs.
6. The caller learns the outcome from `check_request`, from repeating the same call, from the MCP task, or from the A2A task.
7. The person can also read the history, type, and stop.

## 2. What the code does today that this must respect

| Fact | Where |
|---|---|
| An approval is found by `pending.id`, decided, and written with its receipt in one transaction; the loop then runs the call from the stored run | `crates/modules/chat/host/api/tool_approval.rs:12`, `:35-39`; `crates/modules/engine/src/runtime/run.rs:2419`, about `:3049` |
| `pending.id` changes when mode, settings or a credential change; `pending.call_id` does not | `run.rs` about `:3049`; `runtime/scheduler.rs` `requeue_waiting` |
| Every writer of a run calls `index_run_after` inside its transaction | `crates/modules/engine/src/repository.rs:306` (engine saves `:1552`, claim `:1896`; store-host `store.rs:1214`, `:1527`, `participation.rs:274`, `:514`, `followup_queue.rs:592`, `session.rs:793`) |
| Parallel calls: one waiting item is shown in `run.pending`, the rest wait in `run.batch[*]` | `runtime/batch.rs` about `:1015-1070` |
| There is **one** person panel per chat; a new one replaces it, and so do a page-open request (`set_app_view`, 120 s) and `delegate_to_agent` | `request_credential.rs` `request`; `browser.rs:1661`; `git_hosts/host/git_hosts.rs` about `:718`; `set_app_view.rs` `enqueue`; `crates/store-host/src/session_messaging.rs:245` |
| Saving a credential is one transaction (receipt, vault value, panel cleared) and **wakes nobody**: the card says "Tell the agent to continue" (fixed by F1) | `abilities/host/storage/src/vault.rs` `save_credential`; `web/chat/core/chat-action-panel.js:197` |
| Git access: the grant is saved, then the panel ends, in two transactions; since F1 that lets the agent go on | `src/api/git_hosts.rs` `create`, `settle_panel` |
| Website: grant (possibly another database), then a message in the person's name, then panel cleared, three steps | `browser.rs:1798` `decide_site` |
| Form answers: message and answered form commit together | `message_admission.rs:858-884`, `crates/modules/storage/host/src/base_task.rs:260` |
| A visitor or plain member who triggers `request_site` never gets a panel: the tool answers `owner_needed` | `browser.rs:1711` |
| A document `NOTICE_PREFIX…` is delivered by the dispatcher as one server-written chat entry, once (receipt `receipt:background_notice:{event}`), through normal admission; if refused or crashed it stays and is tried again | `crates/modules/chat/host/session_messaging.rs` `deliver_notices`, `deliver_conversation` |
| When the person types while an approval waits, the call is parked: the run ends and the result later starts a **different** run | `scheduler.rs:109-110`, `runtime/parked.rs:39` |
| The approval route checks only the account id, not the kind of credential | `src/api/user.rs:1067-1110`, `tool_approval.rs:12` |

## 3. Records

### 3.1 `person_requests` (chat owner's own database)

It must be there: the answers are written there and a transaction cannot cross databases.

```sql
CREATE TABLE IF NOT EXISTS person_requests(
  id TEXT PRIMARY KEY,             -- 64 hex, below
  session_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  call_id TEXT NOT NULL,           -- '' for kind 'continue'
  connection_id TEXT NOT NULL,
  way TEXT NOT NULL,               -- 'a2a' | 'mcp_agent' | 'mcp_tools'
  kind TEXT NOT NULL,              -- 'approval' | 'credential' | 'form' | 'site' | 'git_access' | 'human' | 'continue'
  state TEXT NOT NULL,             -- 3.2
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  settled_at INTEGER,
  resume_run_id TEXT,              -- ask chats: the run that received the outcome notice
  hold_key TEXT,                   -- kind 'continue' only: digest(agent, client_key), section 9
  value BLOB NOT NULL              -- sealed: {tool, need, panel, outcome}
);
CREATE INDEX person_requests_chat ON person_requests(session_id, state, created_at);
CREATE INDEX person_requests_hold ON person_requests(hold_key) WHERE state='waiting' AND hold_key IS NOT NULL;
CREATE INDEX person_requests_run  ON person_requests(run_id, state);
CREATE INDEX person_requests_end  ON person_requests(settled_at) WHERE settled_at IS NOT NULL;
CREATE UNIQUE INDEX person_requests_one ON person_requests(run_id, call_id, kind)
  WHERE state='waiting' AND call_id<>'';
```

- Plain columns hold ids, kinds, states and times only (build protocol B4, B5). `need` is a server-written sentence, at most 300 characters.
- `outcome` never holds a credential value, only its name.
- `id`: approval `digest([run_id, pending.id])` taken when the row is first written; credential, Git, site: the panel's own `request_id`
  (`digest([sid, run_id, pending_id])`, already stable on retry); form `digest(["form", sid, form id, form revision])`;
  human `digest(["human", help id])`; continue `digest(["continue", sid, stop time])`.
- While a waiting approval row exists for (run, call), a changed `pending.id` keeps that row, so the caller's id stays valid. If an approved
  call has to be asked again (access changed before it ran), the old row stays `approved` and a new row is written.
- Life: approval as today, `tools.approval_expiry_seconds` (24 h, `scheduler.rs:89`); every other kind the same number. No timer:
  approvals are expired by the scheduler as today, other kinds when they are read or when the next panel wants the slot (B1).
- Clean-up: each insert deletes at most 200 rows settled more than 30 days ago. Deleting a chat deletes its rows; a deleted guest's whole
  database goes as today.

### 3.2 States

```
waiting -> approved | denied        approval decided by the person
        -> not_needed               approval no longer needed (the person switched the chat to Auto)
        -> completed                credential saved, form answered, website or Git access allowed, staff finished, "continue" pressed
        -> dismissed                the person closed a form or panel
        -> replaced                 another panel took the chat's one slot
        -> expired | cancelled      time over | run stopped or ended, connection ended, chat closed
```

A settled row never changes state again. Every change is `UPDATE … WHERE id=? AND state='waiting'`; no row changed means someone else was
first. The execution of an approved call is not a request state: it is the run's own.

For approvals one pure function decides, from the stored run:

```rust
/// Outcome of the waiting call `call_id` in `run`, or None while it still waits.
pub fn approval_outcome(run: &Value, call_id: &str) -> Option<State>
// item = run.pending or the run.batch item with that call_id
// decision approve / human_approved  -> Approved
// decision deny + expired            -> Expired;  decision deny -> Denied
// item executing, never human_approved -> NotNeeded
// run cancelled/failed/stopped/completed -> Cancelled
// everything else, also "requested" after a mode change -> None
```

### 3.3 `handover_links` and `handover_pages` (`app.db`, because the person is not known yet)

```sql
CREATE TABLE IF NOT EXISTS handover_links(
  token_hash BLOB PRIMARY KEY, link_id TEXT NOT NULL UNIQUE,
  who TEXT NOT NULL,               -- 'visitor' | 'account'
  user_id TEXT NOT NULL, session_id TEXT NOT NULL, agent_id TEXT NOT NULL,
  request_id TEXT NOT NULL, connection_id TEXT NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
  used_at INTEGER, ended_at INTEGER);
CREATE INDEX handover_links_request ON handover_links(request_id, created_at);
CREATE INDEX handover_links_end ON handover_links(expires_at);
CREATE TABLE IF NOT EXISTS handover_pages(
  token_hash BLOB PRIMARY KEY,
  user_id TEXT NOT NULL, generation TEXT NOT NULL, session_id TEXT NOT NULL, agent_id TEXT NOT NULL,
  connection_id TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, ended_at INTEGER);
CREATE INDEX handover_pages_chat ON handover_pages(session_id);
CREATE INDEX handover_pages_end ON handover_pages(expires_at);
```

- Link token: 32 bytes = HMAC-SHA256(server key, [purpose, link_id, user, chat, request, expires_at]), 64 hex characters. The same link can be shown
  again without storing it, as chat links do (`crates/modules/chat/src/shared.rs` `link_token`). Only the SHA-256 is stored.
  Reason: a caller that polls every few seconds must see one steady link, not a new one each time. Own sealed key document `handover_link_key`.
- Page credential: 32 random bytes, written `wahp_` + 64 hex (69 characters, so the widget's 72-character check never accepts it), SHA-256 stored.
- One unused, unexpired link per request (checked in the insert's transaction). Rows are deleted 7 days after their end, at most 500 per insert.
- A database restore ends every row of both tables: the statements in `docs/restore-development.md`.

### 3.4 `outside_messages` (chat owner's own database; direct chats only)

```sql
CREATE TABLE IF NOT EXISTS outside_messages(
  message_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, created_at INTEGER NOT NULL,
  delivered_to TEXT,               -- digest of the call or status read that carried it
  delivered_at INTEGER);           -- when, in seconds
CREATE INDEX outside_messages_open ON outside_messages(session_id, created_at) WHERE delivered_to IS NULL;
```

The text stays in the `chat` row. This only says which answer carried it, so an answer that is asked for again within 2 minutes carries the same messages again. New ones come with it, after the old ones: a client may use one request id for every question, and then nothing new is held back. After 2 minutes only new ones come.
Code (H5b): `messages.rs` in `crates/modules/chat/person_requests`: `typed_in`, `unread` and `take`. `wait_call` in `crates/modules/outside_agents/run` calls `take` for direct calls (R5); no route calls it yet.

### 3.5 Session and run fields

- `session.outside_agent = {connection_id, line_id, way, name}`. Set only by the server and never removed. `connection_id` moves to the connection of the newest ask or call, in the transaction that admits it; no other field changes. Stop also uses the connections of the chat's unfinished runs.
- `run.outside = {kind, connection_id, line_id, way, client_name, client_host, answers?}`. Set only by the server. `answers`: the request ids whose outcome notices this run received. A sub-agent run started by such a run inherits it with `kind:"child"`.

## 4. Where each row is written and settled

The small crate that F1 made, `crates/modules/chat/person_requests` (package `webagent-person-requests`), gets this schema and these functions: schema and functions that take an open
transaction and the record codec. It depends only on `webagent-host-core` and `webagent-chat`, not on the engine or HTTP, so engine storage, chat, browser, Git and credentials can all use it.

```rust
pub async fn open_in(tx, codec, row: &NewRequest) -> Result<Opened>;       // idempotent by id
pub async fn settle_in(tx, codec, id: &str, to: State, outcome: &Value) -> Result<bool>;
pub async fn sync_run_in(tx, codec, run: &Value) -> Result<()>;            // approvals
```

| Kind | Row written | Row settled, in the same transaction as |
|---|---|---|
| approval | `sync_run_in`, from a new `NotificationEffects::sync_person_requests(tx, run)` (`crates/modules/engine/src/ports.rs:213`, default does nothing; implemented in `crates/store-host/src/engine.rs:287`), called in `index_run_after` after `stage_run_usage_in` | the same call: approve, deny, expiry, stop, cancel, recovery and mode change all pass through it |
| credential | `request_credential.rs` `request`, new `open_panel` | save: inside `save_credential`'s transaction; dismiss: `vault.rs:93` through `close_panel` |
| git_access | `git_hosts.rs` about `:718`, `open_panel` | `src/api/git_hosts.rs`, through `close_panel` |
| site | `browser.rs:1711` onward, `open_panel` | `decide_site`: `close_panel` (since F1 in place of the message in the person's name) |
| form | `base_write_artifact` (kind `component`, a form that needs an answer, `run.outside` set) | answer: in the two transactions that store the answered form, `atomic_admission_body` (`store.rs:1062`) and `followup_submit`; dismissal: `base_component_settle` (`base_task.rs:309`) |
| human | the help request transaction, `ask` in `crates/modules/chat/host/storage/staff.rs` | `tell_agent` in the same file, when staff join or the request ends |
| continue | `session_stop.rs` `stop` in an outside chat | section 9 |

- `sync_run_in` returns at once when `run["outside"]` is null, so ordinary runs pay one JSON lookup and no statement.
- `open_panel` and `close_panel` come from F1 (the overview section 3.5) and serve every chat of the app. This part adds the row to both transactions when the chat is an outside chat, and leaves out the notice in a direct chat, because no model
  reads it there: the outcome stands on the row and becomes the end of the waiting call.

**One slot per chat, as in the rest of the app.** A new panel replaces a waiting one. The replaced request ends as `replaced` in the same transaction, so nobody waits for a panel that is gone; its text says to ask again after the other one is answered.
`set_app_view` and `delegate_to_agent` use the same slot but ask the person nothing: they leave a waiting request in place and never stage a notice (the overview section 3.5). A queue of panels is not built. Forms are separate records and may wait side by side; approvals do not use the slot.

**Limit, stated plainly.** For "allow this website" and for Git access the grant itself is written first, in its own record (for a website list, in the
agent's database), then the request is settled. A crash in between leaves the grant in place and the panel open; pressing again gives the
same result, because both grants replace an equal entry. The request row never says "completed" before the grant exists.

## 5. How the work goes on without the caller

**Approvals.** The loop picks up the queued run (`run.rs:2419`). In a direct chat the finished call's result is kept by the run part under `call_id`,
and `check_request` returns it. In an ask chat the run goes on to its reply.

**Panels in an ask chat.** F1's outcome notice, unchanged: `background_notice:{sid}:request:{request_id}`, staged in the transaction that closes the panel, delivered once by `deliver_notices`, kept through a crash or a refused admission.
Two additions there:
- **Which run received it.** `deliver_conversation` (`CHAT/session_messaging.rs:992`) only puts the notice into the message queue; the run is chosen later, in `followup_consume` (`crates/store-host/src/followup_queue.rs:439`), which may start a new run or join a running one. So the queue entry carries the request ids and `outside`,
  and `followup_consume` writes the consuming run into `resume_run_id` in its own transaction and adds the ids to the run's `answers`. `outside` is set only on a **new** run made of outside entries alone: when the person's own typed message waits too, the outside entry starts its run first and the typed message joins at its next step, as with any running chat.
- **The message count** (F1's rule, the overview 3.5): no message is counted, and the new run starts with the step count of the run that asked.
The texts are F1's (the overview section 3.5).

**Panels in a direct chat.** The tool's own run ended when the panel opened. The caller still sees its call as `waiting_for_person`, because the row waits; when the row is settled the call is `finished` with the outcome text. It holds no run slot meanwhile.

**Forms in an ask chat.** The answer is the person's own message (existing behaviour) and starts the run; admission copies `outside` from the form's request row. In a direct chat the answer becomes the result of the waiting `ask_user_form` or `offer_choices` call.

**Task view for A2A and MCP tasks**, one function for both:

```rust
pub async fn task_view(store, run_id) -> TaskView
// 1. a waiting request of this run, not 'human' and not 'continue' -> NeedsPerson(request)
// 2. run not finished                                              -> Working
// 3. newest settled request of this run has a resume_run_id
//    of a DIFFERENT run                                           -> task_view(resume run)   (at most 32 steps)
//    (the same run: the person answered while it was still going; its own reply is the answer -> 5)
// 4. outcome notice not delivered yet                              -> Working
// 5. otherwise the run's own end and reply
```

So an A2A task stays the task of its first run while the work goes over several runs.

**No parking for outside runs.** In `requeue_waiting` the condition becomes `run["parked"] != true && run["outside"].is_null() && app.steer_waiting(…)`.
Otherwise a message typed by the person would end the caller's run and give the result to another run. The typed message waits in the
existing queue until the approval is decided; the page says "Your message will be read after you answer the request above."

**A waiting ask gives its run slot back.** Otherwise two visitors with open cards would fill a Free owner's total of 2 runs for up to 24 hours. `requester_run_slots` gets a column `outside` (added like `queue_level` in `requester_quota.rs`); a row with it is set aside (`released` = 2) while the run is `waiting_approval`, and taken again when the run is queued after the decision (`retake_requester_slot`, `scheduler.rs`).
The saved run and `run_index` keep `waiting_approval`, so no second run can start in that chat. Ordinary chats are unchanged.

## 7. How the caller is told, and `check_request`

### 7.1 One content, several forms

Built in `crates/modules/outside_agents/protocols/src/mcp/{tasks,forms,links,person}.rs`; the whole table and the exact texts are in `protocols.md` section 6.

| The client declared | Person has an account | Visitor |
|---|---|---|
| A2A | task `AUTH_REQUIRED`, status text with the link | the same |
| MCP form elicitation, and the request is a form or choice | the form itself, inside the outside agent | the same: it carries no link |
| MCP URL elicitation (2026-07-28), any other request | the link as a question, once | ordinary text |
| MCP before 2026-07-28, whatever it declared | ordinary text | ordinary text |
| neither, or anything unknown | ordinary text | ordinary text |

- With MCP tasks declared the same question stands in the task once there is one; a client that cannot show it gets the task completed with the ordinary text.
- A repeated call after a question while the request still waits gets ordinary text with `isError: true`, naming what is missing and the request id.
  Clients stop after about 9 rounds and 90 s to 4 minutes, and the same link must not be sent as a new question each time.
- An `accept` to a link, or a caller moving a task out of the state, changes nothing. Only the stored row counts.
- Visitors do not get URL elicitation: that form forbids sending an address that already carries access, and the visitor link carries access by decision (section 13, problem 1).
- The answer to a form is the person's, but came through the outside agent: it is marked so, never counts as the person's own request for the Tool guard, and approves nothing (`protocols.md` 6.2). A plain question in the agent's reply is just the reply.

### 7.2 `check_request`

The tool itself belongs to `protocols.md` section 4.3: one tool, its argument is the ask id or the direct call's run id. What follows is what this part's functions return for it.

It runs outside the runs' queue, holds no slot, and counts only as a request.

Lookup: by the line that owns the chat; otherwise "No such request." for unknown and foreign ids alike.

```json
{"request_id":"…","kind":"approval","state":"waiting","need":"…","expires_at":0,
 "link":{"url":"…","expires_at":0},"opened_at":null}
{"request_id":"…","kind":"approval","state":"approved","call":{"status":"running"}}
{"request_id":"…","kind":"approval","state":"approved","call":{"status":"finished","result":{}},"messages_from_person":["…"]}
{"request_id":"…","kind":"credential","state":"completed","credential_name":"…","next":"Call the tool that needs it."}
{"request_id":"…","kind":"approval","state":"denied","next":"The person said no. Do not try the same thing again."}
```

- Waiting: the current unused link again. None left (expired): a new one. Opened already and still waiting: no link, only `opened_at`; with `new_link:true`
  a new link, which ends the older ones. A2A has no such argument: there a read makes a new link when the last was opened 5 minutes ago or more (`link_for(request, new)`). At most 24 links per request, enough for an A2A client that polls for a day.
- Reading reconciles: an approval row still `waiting` is compared with the run through `approval_outcome` and settled if the run says otherwise (needed after a
  rollback, section 10). If the run no longer holds the call: `cancelled`, "The outcome is not known here; look at the chat before trying again."
- Ask chats: the finished answer is the reply of the last run in `task_view`.
- The identical call made again while its request waits returns the same request (the run part looks the call up; this part answers from the row). It never makes
  a second request or execution. After the request was settled, the stored result is returned.

## 8. Who can answer what

| Kind | Visitor, by link | Member | Operator | Administrator |
|---|---|---|---|---|
| approval | yes, this call only | yes | yes | yes |
| credential | yes, into the guest's own store | yes, own | yes, own | yes, own |
| form | yes | yes | yes | yes |
| git_access | yes, own grant | yes, own | yes, own | yes, own |
| site | **never**: no request is made, the tool answers `owner_needed` | no, unless the person may edit the agent (`may_edit_sites`) | yes | yes |
| human | staff answer; the caller gets no link | staff | staff | staff |
| continue | yes | yes | yes | yes |

**Saved approvals.** The app's present rule for a run that another agent's message started: saved approvals do not count and "remember" is not offered (`policy.rs` ~:294 `onward`). `run.outside` joins that condition. Auto mode is followed as decided.

**The request tools have no exemption** (C1). `request_site` is on the `ledger_guarded` record rung in its `tool.json`: with the Tool guard on, the person approves the request and then answers it, on the same open page; with it off they are asked once. `request_credential` is on the `ledger` rung since task widget-r1 (recorded, no guard and no approval): the person only answers the credential box.
Whoever finds that too much removes the flag in `tool.json`, for the app's own agent as well (the overview, question 2).

## Where the other sections are

The section numbers did not change when this page was split.

| Sections | Page |
| --- | --- |
| 6 (link, page, page credential), 9 (typed messages, Stop), 11 (never its own request) | [handover-page.md](handover-page.md) |
| 10, 12, 13, 15 to 17 (restart and repeat, label, problems, files, releases) | [handover-cases.md](handover-cases.md) |
