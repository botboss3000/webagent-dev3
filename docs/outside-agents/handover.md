---
status: planned
summary: Approvals, credentials and messages of the person - the requests, the link and the page (outside agents, part of the plan)
covers: crates/modules/chat/person_requests/src/*, crates/modules/outside_agents/src/link.rs, crates/modules/outside_agents/host/src/handover.rs, crates/modules/outside_agents/host/src/handover_page.rs, crates/modules/outside_agents/host/src/links.rs, crates/modules/outside_agents/host/src/hold.rs, crates/modules/outside_agents/host-storage/src/handover.rs, crates/modules/chat/host/api/session_stop.rs, crates/modules/outside_agents/host/src/following.rs, web/handover/*, web/connect/parts.js, web/chat/session/outside-chat.js, web/admin/gallery/needs-you-demo.js
---

# Design, part "handover": everything that needs the person

> **Planned.** Nothing here is live until its release is marked done in the [overview](../outside-agents.md), which wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

C1 to C4 are the user's corrections, listed in section 2.1 of the overview.

Written 2026-12-24 against server commit `9deb54c68` (read-only). Nothing was built, tested or changed.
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
| Git access: grant, then panel cleared, two transactions, wakes nobody | `src/api/git_hosts.rs` `create`, `clear_panel` |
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
| git_access | `git_hosts.rs` about `:718`, `open_panel` | `src/api/git_hosts.rs` `clear_panel` becomes `close_panel` |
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

**A waiting ask gives its run slot back.** Otherwise two visitors with open cards would fill a Free owner's total of 2 runs for up to 24 hours. `requester_run_slots` gets a column `outside` (added like `page_event`, `requester_quota.rs:208`); a row with it is set aside (`released` = 2) while the run is `waiting_approval`, and taken again when the run is queued after the decision (`retake_requester_slot`, `scheduler.rs`).
The saved run and `run_index` keep `waiting_approval`, so no second run can start in that chat. Ordinary chats are unchanged.

## 6. The link, the page, the page credential

### 6.1 Routes (new crate's own router; the root only merges it)

| Route | Who | Body | Success |
|---|---|---|---|
| `GET /handover` | anyone | | the page. `cache-control: no-store`, `referrer-policy: no-referrer`; the app's content policy already forbids framing |
| `POST /api/v3/handover/inspect` | anyone | `{token}` | visitor link: `{who:"visitor", state, agent:{name, avatar_color, avatar_image}, outside_name, outside_host, outside_checked, kind, need, expires_at}`; account link: `{who:"account", state}` and nothing else |
| `POST /api/v3/handover/visit` | anyone holding a visitor link | `{token}` | `{credential, expires_at, user_id, session_id, agent_id, request_id, agent, web_chat}`; spends the link. `agent` is its name and picture; `web_chat` holds the chat's look for phone and desktop with only the controls whose addresses this page may use |
| `GET /api/v3/handover/waiting` | an opened page, with its credential | | `{waiting: null}` or `{waiting: {kind, need}}`: the newest request that still waits in this chat. 401 once the page has ended |
| `POST /api/v3/handover/open` | anyone holding an account link | `{token}` | `{session_id}`; spends the link. No credential, no cookie, no chat content |

Refusals, always `{error, code}`:

| Code | Status | Sentence on the page |
|---|---|---|
| `link_unknown` | 404 | "This link is not valid. Ask your assistant for a new one." (also malformed or tampered) |
| `link_expired` | 410 | "This link has expired. Ask your assistant for a new one." |
| `link_used` | 410 | visitor: "This link was already used. Ask your assistant for a new one."; account: "… The chat is in your chat list." |
| `request_settled` | 409 | "This was already answered. Go back to your assistant." or "This request is no longer needed." |
| `connection_ended` | 410 | "This assistant is no longer connected." |
| `rate_limited` | 429 | with `retry-after` |

- Order of checks: shape, digest, end, expiry, use, connection live, request waiting. `inspect` never spends, so mail scanners and link previews do no harm.
- Spending is one statement: `UPDATE handover_links SET used_at=? WHERE token_hash=? AND used_at IS NULL AND ended_at IS NULL AND expires_at>? RETURNING …`.
- A person signed in with another account is told that the chat was deleted or belongs to another account; the link is spent.
- `visit` and `open` require a JSON body and the app's own `Origin`. `visit` also refuses unless the account is still a guest, and issues the page credential in the same `app.db`
  transaction, ending earlier page credentials of that chat. Limits: the address limit for `/api/` paths plus 10 tries a minute per link digest
  (`request_limits.rs:68 count`).
- Tokens travel only after `#` and in POST bodies and are never logged; `need` and `outside_name` are plain text, set with `textContent`.

### 6.2 The page

Files: `web/handover/handover.html`, `.js`, `.css`. First script line: read `location.hash`, then `history.replaceState` without it (pattern
`web/shell/sign-in/email-link.js:1-9`). The page depends on no hover and no width-specific logic: one card, at most 420 px wide, buttons at least 44 px high.

**The look** is that of the page where a person connects an outside agent: both draw the asking app, the arrow and the agent with `web/connect/parts.js` and `web/connect/connect.css`. The title is "claude.ai needs you" where the app's address is proven, else "An app needs you" with the warning "We could not verify this app. It says its name is “NAME”. Continue only if you started this yourself."; below it "For your chat with AGENT". The app's own picture comes from `GET /outside-agents/chats/{sid}/icon`, asked apart because the app's site may be slow, and only for a proven app. The Components page draws every state with samples (`web/admin/gallery/needs-you-demo.js`).

**No step before the question.** A visitor's link shows what waits at once: the page asks what the link is for (`inspect`, which uses nothing up), waits until somebody looks at it, since a browser may load a page unseen, and then opens it (`visit`). Until 2026-12-27 a card with the button "Open" stood before it.
**Above every credential and Git access field on this page:** "What you type here goes to the visitor connection of ADDRESS (or: this app), not to an account of yours. Only continue if you started this yourself." The page adds this line; the panel itself is the app's own.
Reason: the holder of a visitor connection can send its link to a stranger, and the page stands on the app's own address (risk 10 of the overview, question 8).

**The page shows only what waits, not the chat** (user, 2026-12-25: fast and light). A visitor's credential goes to `sessionStorage`, and `web/handover/panel-page.js` draws the waiting approval, credential, Git access or website panel, question, or "Let NAME continue" with the chat's own panels
(`web/chat/panels/panels.js`, `web/chat/session/outside-chat.js` `continueCard`). It loads none of the chat's files and reads `GET /sessions/{id}?view=panels`, which reads no message; its `outside` holds `held`, `followed`, the app's `name`, `host` and `checked`, and the `agent`. It reads again after every answer and every 4 seconds while the page is looked at, so what is asked next appears by itself.
Files cannot be added to an answer here; that needs the full chat.

**After the last answer** the page says "All done" and one of two lines: "ADDRESS goes on by itself." when the outside agent waits for the answer at that moment (`followed`: a `check_request`, a task being read, or up to 20 seconds after one; kept in memory, `host/src/following.rs`), else "Go back to ADDRESS and say that you are done." It counts "Closing in 3" down and closes its tab. "Keep this page open" stops that, and so does anything new that is asked. A browser closes only tabs that a link or a page opened; where it refuses, the page says "You can close this tab."

"Open the full chat": for a visitor `web/handover/full-chat.js` then loads the ordinary chat into the same page: `mountChat(host, 'mobile' | 'desktop', agent, transport)`
(`web/chat/chat.js`) with the transport shape of the website widget (`web/embed/embed-app.js`: `request`, `createStream` over `createFetchStream`, `resolveAsset`,
`connect:false`), then `host.attachChat(row)`. The transport sets `keepCopy: false`, so neither the chat nor text typed but not sent is kept in this browser's own storage.
Above the chat a bar shows "Waiting for you: NEED", then "Nothing is waiting for you now. You can go back to ADDRESS."
When a file cannot be loaded, the page says so and offers "Try again", which reloads it: the link is not needed again. A reload in the same tab continues; closing the tab ends access.

Person with an account: signed in, the panel shows at once, without a press; the link is spent then, and a reload in the same tab goes on. "Open the full chat" goes to `/app?session_id=…`. Somebody who is signed out, or a guest, first sees "An assistant you connected needs you. Sign in to see what it needs." (no name: nobody has signed in yet). The link waits in this tab's
storage until then, unspent. Signed in with another account, the page says that the chat is not available. The page also avoids a trap: the sign-in cookie is SameSite=Strict and is not sent when another site opens `/app` directly; to requests from `/handover` it is.

The three cards that say "Tell the agent …" (`chat-action-panel.js:197, 233, 311`) are corrected in F1 for every chat. The composer of a direct chat says "Message NAME" with the line "NAME reads this with its next step."
A direct call writes no message, so its question and its line of tool calls belong to no message of the chat. The page shows a question after what the person had typed when it was asked, else first of all (`web/chat/transcript/placement.js`), and the calls after what the person had typed when they began (`web/chat/elements/index.js`, for administrators as everywhere; the newest 2,000 journal steps when the page opens). `web/chat/session/outside-chat.js` marks the list (`data-direct`).

### 6.3 The page credential on the existing chat routes

New `CredentialKind::HandoverPage`, name `handover_page` (`crates/modules/access/src/identity.rs`), listed in `restricted()` and `restricted_document()`:
no administrator power, no settings.
`src/api/auth.rs:95` gets one branch before `embed::bearer`: a token starting `wahp_` goes to the new crate's `page_bearer`, which on **every** request
checks digest, end, account active, still guest, same generation, chat active, connection live, agent open to visitors, and then builds the
identity as `embed.rs:1500` does (`auth_epoch: None`).

`src/api/credential_routes.rs` gets a third column, empty by default. A test asserts this list exactly:

| Allowed | Methods |
|---|---|
| `sessions/{id}`, `/events`, `/controls`, `/background`, `/usage` | GET |
| `sessions/{id}/messages`, `/stop`, `/visit`, `/attachments` | POST |
| `sessions/{id}/attachments/{aid}`, `/content` | GET |
| `sessions/{id}/components/{cid}/answer`, `/dismiss` | POST |
| `runs/{id}/{action}`, `approvals/{id}/decision` | POST |
| `core/vault/{sid}/{name}` | POST DELETE |
| `git-hosts/grants`, `git-hosts/grants/dismiss` | POST |
| `git-hosts/grants/{id}`, only the grant that this chat's open "Remove access" request names | DELETE |
| `outside-agents/chats/{sid}/continue` (new, with H5b) | POST |
| `outside-agents/chats/{sid}/icon`: the app's picture | GET |

Everything else is refused: chat list, search, new chat, archive, undo, fork, mode, model, any other Git revoke, `browser/site-request`, saved approvals, account.
`page_bearer` compares the path's chat with the credential's chat; for `runs/…` and `approvals/…` it reads the run and compares its chat; the Git
routes carry the chat in the body, so their handlers compare `session` with the credential's chat. An answer for another
chat is 404. `remember` is refused in `tool_approval.rs` for this kind.
The open event stream re-reads its credential every 3 s (`src/api/chat.rs:140`): one branch calls the same live check.

Life of a page credential: 1 hour from opening, fixed (P; alternative: until the request is settled). It also ends on a newer opened link, connection end, guest
deletion, or a changed generation (a guest who registers).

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

**The request tools have no exemption** (C1). `request_credential` and `request_site` are marked critical in their `tool.json`. With the Tool guard on, the person approves the request and then answers it, on the same open page. With it off they are asked once.
Whoever finds that too much removes the flag in `tool.json`, for the app's own agent as well (the overview, question 2).

## 9. Typed messages and stop

### Typed messages

| Chat | What happens |
|---|---|
| ask chat, no run active | normal message, the app's agent answers in the chat. It is the person's own run (no `outside`). The caller is not told; the agent knows it when the caller writes again |
| ask chat, a run active | goes into that run at its next step, as today. While an approval waits it is read after the decision (section 5) |
| direct chat | stored as the person's own row; **no run, no model**. Delivered with the next tool result, `check_request` or status read |

Direct chat, exactly (H5b): in `send_message` (`message_admission.rs`) a chat with `outside_agent.way == "mcp_tools"` has no message queue and takes the path that stores a message
without a run (kind `human_message`), the only use of that path, with the result `{"run_id":null,"delivered_to":"outside_agent"}`. `admit_shared_message_in` (`crates/store-host/src/participation.rs`) inserts the
`outside_messages` row in the same transaction. A form answered in a direct chat takes the same path and ends its request there. Only the words of the chat's own person are delivered; what somebody who joined the chat writes stays in the chat.
`/compact` is refused: no model has a history there.

Delivery: `messages::take(store, sid, answer)`, with `answer` the digest of the call or status read, marks the oldest unread messages and returns them with their file names. A repeat of the same call gets the same ones, and two answers at once never carry the same one.
At most 20 messages and 8,000 characters per answer (a longer single message goes alone); the rest go with the next. A message taken back with Undo is not delivered. They stand in their own
field, "Messages from the person since your last step", never mixed into a tool's output. The page shows "Not read yet" until delivered; it reads that with its ordinary status read, so the words go at most 15 s later.

The chat's snapshot carries `outside: {unread: [message id], held: request id or null}`, for the chat's own person and only in an outside chat.

### Stop

Stop is the existing `session_stop.rs` stop, `POST /sessions/{id}/stop`, and a typed "stop", which works although nothing runs in the chat. The Stop button of an outside chat calls it (in other chats the button cancels the run only). The button shows while something runs in the chat, as everywhere; between two calls the person types "stop". In an outside chat Stop also:
1. cancels running and waiting work; waiting rows become `cancelled` through `index_run_after`;
2. **stops this client's other open work too**, in all its chats and ways, for this person and agent: `webagent_app_runs::stop_connection_runs(caller, connections, cause)` cancels every unfinished run whose `run.outside` names one of them, and ends their background tasks. A write in progress goes to recovery. The person's own runs go on;
3. writes, before it stops anything, one `continue` request with `hold_key` = digest(agent, the client's `client_key`, `access.md` 4.2). While it waits, every start of work by that client for this person and agent is refused right after `admit_call`, whatever chat, label, way or connection it uses: a message, an A2A message, a direct call, with or without a chat id.
   Answer: "The person stopped this. Ask them. If they want you to go on, give them this link." The link opens the chat in which Stop was pressed. `check_request` and `cancel_request` still work.

Holding only that one chat would mean nothing: a caller could leave out `chat_id` or change `_conversation` and go on a second later. The other side of the rule: any customer of a business who presses Stop holds the business's whole connection (the overview section 4).
Every start asks `webagent_outside_agents_host::held(store, tx, connection)` inside the transaction that stores the work (P1, R5), so none slips in beside a Stop. It costs two indexed look-ups: the connection's client, then the hold.
Archiving the chat keeps the hold. Deleting the chat in which Stop was pressed ends it, because its requests go with it.

The person lets it go on with "Let NAME continue" in the chat: `POST /api/v3/outside-agents/chats/{sid}/continue`, `{request_id}` → `{state:"completed"}`; only `Person` or
`HandoverPage`. It works in every chat of that client; another chat, a hidden one and an unknown request answer "Session not found". Pressed again it says the same. It has no expiry. Ending the connection for good is the connection list (identity part).

## 10. Restart, repeat, two at once, switched off, cancel, rollback

| Event | Result |
|---|---|
| Restart while waiting | row and run are stored; links keep working; approval found as today |
| Crash after the answer, before the work goes on | approval: the queued run is claimed; panel: the outcome notice is still staged and is delivered |
| Crash after opening a panel, before the tool result | the retried call has the same `pending_id`, so the same request id; `open_in` changes nothing |
| The person presses twice, or on two devices | one `UPDATE … WHERE state='waiting'` wins. The same receipt gives the same answer; a different answer gets 409 "already answered" |
| Two tabs open one visitor link | one gets the credential, the other `link_used` |
| Two calls want a panel at once | the second replaces the first in one transaction; the first ends as `replaced` |
| Approve and stop at the same moment | both take the app gate as today; the first commit wins and the row follows the run |
| A way in, the app-wide switch or visitor access is switched off | connection not live: links `connection_ended`, page credentials refused at the next request and in the stream within 3 s. Waiting rows and their runs are cancelled by the connection part's end step. Members keep the chat in their list |
| Global shutoff | nothing runs; an approval is stored as today and runs when shutoff ends |
| Connection cancelled | as switched off, only that connection |
| Chat archived or deleted | page 404; waiting rows `cancelled` |
| Guest becomes a member | new generation: old page credentials and visitor links stop; new links are account links |
| Rollback to a release before this feature | tables stay unused. An approval decided there does not settle its row; `check_request` reconciles after the next release. `wahp_` tokens get 401. Staged outcome notices are ordinary background notices and are delivered. What an older loop does with a direct run is the run part's question (section 14) |

## 11. The outside agent can never answer its own request

| Path | Closed by | Test |
|---|---|---|
| The connection's token on the app's routes | accepted on no existing `/api/v3` route | route table test, every row |
| Same, if a row were ever added by mistake | `refuse_outside(identity)` at the start of approval, vault save and dismiss, site, Git create and dismiss, form answer and dismiss, continue, saved approvals, and mode | one test per handler with that identity |
| `check_request`, the `accept` of a link, task updates | read only; no code path from them to `settle_in` | after each, the row is still `waiting` |
| A filled-in form or choice (`protocols.md` 6.2) | taken for a waiting form of this line only, never for an approval, credential, Git or website access; marked `answered_through`, so the Tool guard does not read it as the person's own request | an account and a visitor, in a call and in a task; closed, and a value that is not on the list |
| The app's own signed-in browser (Browser Control) | already read-only (`identity.rs` `refuses_method`) | existing test. `handover/visit` is public, so its address is refused to that browser as in the row on fetching tools |
| `test_login` | signs in only as test accounts, whose chats are their own; a link of another account opens nothing for them | refusal test |
| Browser extension tools | refuse this app's whole own address (`check_action` in `crates/modules/browser/src/lib.rs`) | `/handover` is in its test |
| The server's browser and other fetching tools opening the visitor link | the link is created after the tool call returned and is never put in a tool result, the chat or the model's context; **the outside agent has it, though, and could pass it to such a tool** → the app's browser (`browser_read` and links it follows) and `web_read` refuse this app's `/handover` path with one shared check, `opens_handover` in `crates/modules/browser/src/lib.rs` | test per tool |
| Mode or permission changes that remove the question | entering Auto needs the person's approval by its own rule (`set_execution_mode`'s tool skill); the permission and settings tools marked critical wait for the person while the Tool guard is on. With the guard off they follow the mode, as for the app's own agent (C1): the owner's choice, stated on the consent page | `set_execution_mode` to Auto from an outside call waits for the person; one test per permission tool, guard on and off |
| Sending a "yes" by `message_session` | a message never decides an approval | test |
| Work begun by the run (sub-agent, opened chat, sent message, automation, `watch_sessions`, a notice in an ask chat) | carries `run.outside` with `kind: "child"` (`direct-tools.md` 6.3, 15): its critical calls wait for the person, and it ends with the connection | one test per source, also with the connection cancelled first |

What this cannot close, to be written into `docs/security-spec.md` with name and date:
- an outside agent with a browser can press the button on a visitor link (accepted by the user);
- an outside agent that controls the **person's own signed-in browser** can press Approve in the app. The app cannot tell it from the person (question 7 of the overview);
- an administrator who approves a `shell` or terminal call hands over what that shell can reach. The approval of that call is the barrier.

## 12. The label and the chat list

- `prepare_session_id` (`sessions.rs:433`) copies `outside_agent` from the server's own creation call only; a client's body never carries it (add to the refused fields).
  Title at creation: "NAME" plus date, so the reuse of untitled drafts (`:307`) never picks such a chat.
- `prepare_session_document` (`crates/modules/chat/src/session.rs:208`): the stored `outside_agent` always wins, like `main_chat`.
- `public_session` (`:133`) adds `outside_agent: {name, way}` without the connection id.
- `ordered_visible_sessions_status` (`crates/store-host/src/session.rs`, the `with_content` filter) also keeps chats with `outside_agent`: a direct chat may have no message.
- `fillBlock` (`web/chat/controls/session-dropdown/row.js`) shows a chip "NAME" with the hover and screen-reader text "Outside agent. The name is not verified." and the chat header shows it.
  Name: at most 60 characters, control and direction characters removed, plain text.
- "No user messages in it": text from the outside agent is shown as the outside agent's entry, never as the person's. What the person types on the handover page is theirs and is shown so.
- `rowFlag` shows "awaiting approval" for approvals. For other kinds the list route adds `needs_person: true` from an indexed count, and the row uses the same chip.

## 13. Problems found

1. **The visitor link breaks two rules of MCP URL elicitation** (no address that already carries access; the opener must be identified). The decision stands, so visitors get the link as
   plain text and people with an account get URL elicitation. A narrower use than the four forms for everybody.
2. **"Answered in the same transaction" cannot fully hold for website and Git grants**: section 4 gives the order and why a crash is harmless.
3. **`request_credential` and `request_site` are marked critical**, so with the Tool guard on they ask twice. Kept: one rule (C1).
4. **Parking breaks "task = run"**: switched off for outside runs, otherwise the caller waits for a run that already ended.
5. **An ask run waiting for approval keeps its person's slot** (`requester_quota.rs`, set-aside statuses; a Free owner has 2 for everybody). Settled: it gives the slot back while it waits and its `run_index` status stays `waiting_approval`, so no second run starts in the same chat (section 5). Direct calls are parked and give the slot back already.
6. **An outside message must not slip into the person's own active run**: settled, it is never queued; a busy chat answers "busy" (`protocols.md` 10.1).
7. **The approval route checks only the account**, so a wrongly admitted outside credential of the same person would be able to approve. Hence the check in every handler.
8. **The person panel is one slot that three unrelated features overwrite**: since F1 the overwritten request ends as `replaced` and the agent is told, in every chat.

## 15. Files

| Crate or folder | Change |
|---|---|
| `crates/modules/chat/person_requests` (made by F1) | tables 3.1 and 3.4, `open_in`, `settle_in`, `sync_run_in`, `approval_outcome` |
| `crates/modules/outside_agents` `src/` | delivery choice, texts, link token, states (pure) |
| `crates/modules/outside_agents` `host/` | tables 3.3, routes, `page_bearer`, `check_request`, `task_view`, `refuse_outside` |
| `crates/modules/engine` | one port method and its call; one condition in `scheduler.rs`; one in `policy.rs` |
| `crates/store-host` | port implementation; `followup_queue.rs`: request ids and `outside` on the entry, `resume_run_id`; form row in `atomic_admission_body` and `followup_submit`; `delegate_to_agent` slot check; list filter |
| `crates/modules/chat` | direct-chat branch in `send_message`; notice text and `outside`; stop; session fields; help request row |
| `crates/modules/storage/host` | form rows in `base_task.rs`; column `outside` in `requester_quota.rs` |
| `crates/modules/abilities/host`, `browser/host`, `git_hosts/host`, `src/api/git_hosts.rs`, the credential and `set_app_view` tools | `open_panel`, `close_panel` |
| `crates/modules/access` | `HandoverPage` |
| root `src/` | wiring only: router merge, one branch in `auth.rs`, one in `chat.rs` `events`, one column in `credential_routes.rs` |
| `web/handover/` (new), `web/chat/` | page; card texts, composer line, chip, "Let NAME continue" |
| docs | `docs/outside-agents.md` (one document for the feature), `security-spec.md`, `ui-journeys.md`, `workflow-foundation.md` (table owners), the skills of the changed tools |

## 16. Releases

The order across all parts is in section 6. H5 is split there into H5a and H5b; H6 is built once, as P4.

All are off or unreachable until the way in is switched on, and each can be rolled back alone. Tests build their own data and need no idle app.

| # | Content | Tests | Finished when |
|---|---|---|---|
| H1 | `person_requests` and `outside_messages`, the port, slot given back, approvals, no parking, saved-approval condition | `approval_outcome` table (approve, deny, expiry, Auto, stop, re-ask, batch of 3 with 2 waiting); two approvals at once; ordinary runs write no row and add no statement; reconcile after a simulated old-release decision | a test run with `outside` gets exactly one row per question, settled in the same commit, and the statement count of ordinary run saves is unchanged |
| H2 | rows for panels, forms, help request; `resume_run_id`; `task_view` | per kind: open, repeat open, answer, dismiss, expiry, second panel replaces the first, crash between commit and delivery; two accounts; no credential value in row, notice, event or log | answering each kind in a test ask chat starts one next run and `task_view` follows it |
| H3 | links, page credential, routes, credential column, stream check | one use under 20 parallel tries; expired, used, replaced, settled, ended; `open` returns nothing but the chat id; exact allowed-route list; another chat's run and approval are 404; generation change ends the page; restore ends all rows | the route test shows only the listed routes open, and a revoked page's stream closes within 3 s |
| H4 | the page, visitor and account flow, card texts | page tests at 390 px and desktop width, light and dark: every state of 6.1; token gone from the address bar; reload continues; new tab does not; account link signed out, signed in, other account, and opened from another site | page tests pass at both widths; both flows by hand, all kinds, are part of P4, when a connection can make a link |
| H5 | label, chat list, typed messages, stop and continue | list keeps an empty direct chat; client cannot set the label; name with markup stays text; message delivered once, the same again on repeat; stop refuses the next call in every chat, label and way until "continue" | a typed message shows "Not read yet", then read, after the next call |
| H6 | `check_request`, delivery choice, `refuse_outside`, tools refuse `/handover` | delivery table, every row; foreign id equals unknown id; section 11, one test per row | with a recorded MCP client of each kind and an A2A client: refuse, approve, continue, result, for a visitor and a member |

H1 to H3 do not depend on the protocol endpoints. H6 needs them. Real-client check at the end: one connection from Claude, one from another MCP client, one A2A client.

## 17. Not verified

- How an A2A 1.0 client shows `AUTH_REQUIRED` text, and whether Claude shows a plain link as clickable: from the protocol notes, not tried.
- That `mountChat` with a restricted transport makes no other calls than the listed ones. The page test must record every refused call.
- Whether the web-fetch and MCP client tools refuse this app's own public address today. Section 11 assumes they do not.
- The one place where a chat's own records are deleted, for removing request rows with it; and the exact restore step that ends link rows.
- The statement cost of the extra port call; to be measured in H1 with the existing statement-count tests.
- That signing in from `/app?session_id=…` really opens that chat afterwards: read in the code's comments and handlers, not tried in a browser.
