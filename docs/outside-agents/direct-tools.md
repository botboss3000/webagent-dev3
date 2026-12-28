---
status: planned
summary: Running the agent's tools for an outside caller (outside agents, part of the plan)
covers: crates/modules/outside_agents/run/src/*, crates/modules/engine/src/runtime/outside.rs, crates/modules/engine/src/tools/retry_guard.rs, crates/modules/chat/host/api/outside_calls_port.rs, crates/modules/chat/access/src/lib.rs
---

# Design: direct tool use ("act as the agent"), the run part

> **Planned.** Nothing here is live until its release is marked done in the [overview](../outside-agents.md), which wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

C1 to C4 are the user's corrections, listed in section 2.1 of the overview.

Design only; nothing was built, run or changed. Server source read at HEAD `9deb54c68` (`/home/ar/webagent-dev3/code`), 2026-12-24.
Short names: ENG = `crates/modules/engine/src`, RUN = `ENG/runtime/run.rs`, REPO = `ENG/repository.rs`, QUOTA = `crates/modules/storage/host/src/requester_quota.rs`,
STORE = `crates/store-host/src/store.rs`, CHATAPI = `crates/modules/chat/host/api`. Line numbers move; names are given with them.
"Outside call" = one tool call sent by an outside agent. "Outside run" = the run record that carries it. "The person" = the account (or guest) the connection belongs to.

## 1. Answer in short

1. **One short run per outside call.** Between calls there is no run, no slot, no lease and no idle state. The chat and a small table are all that stay.
2. The run is written already set aside (`parked: true`), in phase `tools`, with exactly one call and no model plan and no instructions.
   Everything the app does for a set-aside run (gives the slot back while a card waits, ignores typed messages, 24 h expiry, resume on approval) then works unchanged.
3. Three independent barriers keep it from a model: no phase change to `model`; the loop refuses an outside run in any phase but `tools`;
   and there is no pinned model plan, without which no provider credential can be read.
4. A critical tool asks the person while the Tool guard is on for the level and enforcing for the agent (C1), through the flag the scheduler, the single path, the parallel path and the dispatcher already respect (`guard_hold`). Guard off: it follows the execution mode and is only recorded.
5. A repeated identical call finds the first one by a row in a table; it never starts a second execution while the first is open or its result was not handed over.
6. The app's existing run step executes the call. No second executor.

## 2. Why no long-lived run (F1 settled)

| Question | One run per connection that idles (`waiting_caller`) | One run per call (chosen) |
|---|---|---|
| Runs-at-once slot | An unknown status counts as open in the slot table (QUOTA:435-475: everything not in the listed ended or set-aside statuses), so after a rollback the slot is held for up to 30 days | Held only while the call runs. While a card waits the index says `parked` and the slot is given back (QUOTA:409-411) |
| Server place and lease | Must be given up and taken again for every call | Taken once per call by the normal claim (`claim_run_within` REPO:1741) |
| History growth | `run.input` grows with no compaction (compaction is in the model part) and each claim reads all of it (REPO:1793) | The input holds one call; a finished run's input is emptied (`finished_record` REPO:2238) |
| Person's own message in that chat | An unfinished run blocks it ("Session already has an active run", STORE:1150) | `parked` is excluded from that check |
| Repeat guard memory | On the run | On a table row, copied into the new run (section 8) |
| Two calls at once | Must queue on one run or be merged into a batch | Two runs |
| Restart | New idle state in recovery, status lists, page | Existing rules (section 10) |
| Rollback | Old release does not know the state | Old release ends it without running it (section 12) |

Cost of the choice: each call is a full admission and claim (several short database transactions). Not measured; release R5 measures it.

## 3. Behaviour from start to finish

```
outside agent -> MCP endpoint (protocol part)
  A  checks the connection, speed cap                                   protocol + section 9
  B  start_call(connection, tool, arguments)                            section 5
       same call already open or unread?  -> attach to that one         section 8
       else: allowance, limits, write run + row, wake the loop
  C  wait up to answer_wait_seconds (default 45)                        section 7
  D  answer: finished | waiting_for_person | running | not_started | not_run | outcome_unknown
loop: claims the run -> writes the call into the chat -> tool step (all existing checks)
  -> runs it, or shows an approval card and lets go of everything
  -> card answered -> the same run continues and executes the call itself -> run completed
later: check_request(request_id) returns the result, also if the outside agent never asks again the action is still done
```

## 4. Records

### 4.1 The run record (`run:{id}`), only what differs from a normal run

```json
{"id":"<uuid>", "session_id":"<outside chat>", "agent_id":"...", "requester_user_id":"<the person>",
 "status":"queued", "phase":"tools", "parked":true, "generation":"", "participation_generation":<from participation_state>,
 "calls":[{"type":"function_call","call_id":"oa_<run id without dashes>","name":"file_read","arguments":"{...}"}],
 "call_index":0, "input":[<the same function_call item>], "pending":null, "batch":null, "model_turn":1, "turns":0, "attempt":0,
 "loaded_abilities":[], "ability_catalog_version":"...", "uncertain":false, "error":null, "retry_guard":{...} ,
 "outside":{"kind":"call","way":"mcp_tools","connection_id":"...","line_id":"...","client_name":"Claude","client_host":"claude.ai","journaled":false}}
```
- Never present: `selection_plan`, `compaction_selection_plan`, `run_status_selection_plan`, `instructions`, `memory_context`, `parked_tasks`.
- `outside` is added to `SERVER_FIELDS` (`CHATAPI/message_admission.rs:23`), so no request body can set it.
- `public_run` (`crates/modules/engine/run-presentation/src/lib.rs:59`) is an allow-list. Add `outside: {client_name, client_host}` only (for the page); never the connection id.
- `outside.client_name` is unverified text: at most 80 characters, control characters removed, always shown as plain text.

### 4.2 Table `outside_calls`, in the person's own account database

| Column | Type | Meaning |
|---|---|---|
| `run_id` | TEXT PRIMARY KEY | the run; also the public request id |
| `connection_id` | TEXT NOT NULL | |
| `session_id` | TEXT NOT NULL | the chat |
| `call_key` | TEXT NOT NULL | digest of (connection id, chat id, `retry_guard::key(tool, arguments)`), so no argument text is stored |
| `burst_id` | TEXT NOT NULL | run id of the first call of the burst |
| `created_at` | INTEGER NOT NULL | seconds |
| `handed_over_at` | INTEGER | when a final result was first returned to the outside agent; null until then |

Indexes: `outside_calls_key(connection_id, call_key, created_at DESC)`, `outside_calls_time(connection_id, created_at DESC)`.
A third index is on `session_id`. No state column: the state is always read from the run, so the two can't disagree. Clean-up: each insert deletes the account's rows older than 48 h
(longer than the 24 h life of a card), except the newest row of each chat and those of unfinished runs; the rows of a chat go with the chat, and all of them with the account's database. The guest clean-up reads that row: a chat's last use is the later of its newest `chat` row and its newest `outside_calls` row
(`chats()` in `src/api/accounts/guest_retention.rs` reads only `chat`, where a direct call writes nothing). Add the table to the ownership table in `docs/workflow-foundation.md`. Creation is `CREATE TABLE IF NOT EXISTS`, ignored by older releases.

### 4.3 Settings

Section `outside_agents` of `config/access/policy.json`, one section for all parts; keys and defaults are in section 3.2. A new top-level section is kept by today's
release (`crates/modules/access/src/configuration.rs`, test `saved_policy_extensions_survive_validation`), so the separate file proposed earlier is not needed.
The two settings `ask_for_administrator_writes` and `ask_for_tools` are dropped (C1): a tool that should ask gets `critical` in its `tool.json`.

## 5. Starting a call: `start_call`

**Built (R5)** in `crates/modules/outside_agents/run` (`webagent-outside-run`); called by the MCP address for a connection of the way `mcp_tools` (P3, `protocols.md` 5). Where it differs from the text of sections 5, 7 and 8:

- `start_call(app, tools, from, chat, tool, args)` takes the live `Connection` instead of a `Caller`. `tools` is a `ToolPort`: the list of tools and the stop of one run come from the app
  (`crates/modules/chat/host/api/outside_calls_port.rs`), because neither the engine's host side nor the run commands are a crate this one may depend on.
- The run, its row, the count of a new burst and the loop's command are one transaction (`Store::queue_run_in`), which asks `held` first; so no row is ever without its run by a crash. A stopped client gets `stopped_by_person`.
- A call that ended as `not_run` runs again at once when it is sent again: it had no effect to protect.
- "Same burst" in rule 5 means the time rules only. A burst that ended because it had its number of calls still counts there, which holds a repeat back rather than letting it through.
- `cancel` asks for the ordinary cancel of the run. A call that is over but whose request to the person (a form, a credential) still waits stays `waiting_for_person`.
- A hidden or deleted chat takes its calls with it: starting one there is `access_ended`, reading one is "no such request".
- The chat's label names the connection of its newest call.
- With message review on, the words of a call that is not a read are reviewed after step 6, before anything is stored, once
  for each call and outside the locks (`ToolPort::review`; [manager.md](../manager.md) "Texts that are not messages"). Refused, or without a
  verdict, no run starts and the client reads the reply to a refused message. Staff skip it as with their messages.
- The time from start to first answer is logged for each call (`direct call of an outside agent`: tool, state, `elapsed_ms`).

New crate `crates/modules/outside_agents/run` (package `webagent-outside-run`), file `src/admit.rs`. It never goes through `prepare_message_inner_body`: that function assembles the
instructions and the model plan (`CHATAPI/message_admission.rs:1000-1105`).

```rust
pub struct Caller { pub connection_id: String, pub line_id: String, pub person: String, pub agent_id: String, pub session_id: String,
                    pub client_name: String, pub client_host: String }          // from the connection part, already checked live
pub enum Started { Call { run_id: String }, NotStarted { reason: NotStarted, text: String, retry_after: Option<u64> } }
pub async fn start_call(app: &App, caller: &Caller, tool: &str, arguments: &Value) -> Result<Started>;
```

Steps, in order:

| # | Step | Uses | Refusal (`NotStarted`) |
|---|---|---|---|
| 1 | Arguments are an object, at most 65,536 bytes; `_execution_mode` present -> refused | | `invalid_arguments` |
| 2 | `gate.shared()` and `gate.accounts(person, person)`, as a message does (`send_message` :146). All steps below are therefore one at a time per account | `crates/gate/src/lib.rs:341,354` | |
| 3 | Repeat lookup (section 8). A match ends here with the earlier run id | table | |
| 4 | Stop switch, storage full | `app.shutoff()`, `store.storage_full()` | `app_stopped`, `storage_full` |
| 5 | Session active; `live_access(person, chat, agent)` admitted; `outside_allowed` (section 6.2) | as :690-760 | `access_ended` |
| 6 | The tool is in `outside_tools(...)` (section 11) | | `unknown_tool` (same text for hidden, off and non-existent) |
| 7 | Unfinished rows of this connection < `max_open_calls`, not counting runs whose saved status is `recovery` (they wait for no one and may never finish); account below `max_unresolved_runs` (200) | table + `run_index`; `admission_counts` REPO:670 | `too_many_open` |
| 8 | Burst: new one -> `enforce_turn_limits` and `usage_ledger::refusal`; same one -> only `usage_ledger::refusal` | section 9 | `allowance_used` |
| 9 | `reserve_requester_run(run)` | QUOTA:679 | see below |
| 10 | Insert the table row, then `atomic_docs_event([run, turn record if new burst], session, "run_status", public_run)` | STORE:1006 | |
| 11 | `wake::notify_account(Kind::Run)` | `ENG/wake.rs:150` | |

- Kind `run_status` writes and indexes the run, the event and the loop command, but no user message, no message metadata, no task request and no chat naming: those are all limited to the kinds
  `message` and `manager_submission` (STORE:1071, 1145, 1222-1265). Approvals use the same call (`CHATAPI/tool_approval.rs:290-306`).
- Because the slot reservation inside that function is also limited to those kinds (STORE:1071), step 9 must call it itself.
- Step 9 refuses, it does not queue ("Account run limit reached" and the owner and agent equivalents). `start_call` releases the locks, waits 1 s and tries again for at most 20 s,
  then answers `not_started` / `busy`: "The person's plan runs N things at once and all are in use. Send the call again in a minute." Nothing is stored, so nothing runs later by surprise.
- If step 10 fails after the row was inserted, the row is deleted; after a crash in between, a row whose run does not exist counts as "no earlier call" and is replaced.
- `workflow::record(Admission)` is called as in :1165 so later step receipts have their start.

`max_open_calls` is needed, not decoration: a waiting outside call holds no slot, so without it one connection could open 200 cards, and then the person's own next message is refused with "Run queue is full".

## 6. Running the call

### 6.1 Changes in the loop. New file `ENG/runtime/outside.rs`, pure functions plus two short methods

| Place | Today | Change |
|---|---|---|
| `execute_run_inner`, RUN:3582 (`parked && no pending && no batch` -> `finish_parked`) | would end a queued outside run before it ran | before it: `match outside::next(&run)` -> `Ordinary` (go on by the ordinary rules, `finish_parked` included), `Execute` (go on, skipping the `finish_parked` line), `Finish` -> `finish_outside`, `Refuse` -> cancelled, error "An outside agent's call has no model step" |
| same place | | `outside.journaled == false` -> `save_run_observed(run,"model_output",{"output":[call item]})` and set it. This puts the call in the chat (step key `model:1:0`; `interactions` is unique on run and step, `storage/src/pool.rs:407`, so a repeat after a crash is ignored) |
| RUN:2509 (`idx >= calls.len()` -> `phase = "model"`) | the one line that leads to a model | outside run: `finish_outside`, no phase change |
| RUN:3797 (`phase == "model"`) | model part | first line: outside run -> return an error (cannot be reached; second barrier) |
| `run_model_grant`, `run_model_grant_with` (`ENG/runtime/mod.rs:430,465`); `run_model_authorized` in `crates/modules/models/app/src/lib.rs:267` | need a pinned plan; without one: "Access changed; run stopped" | outside run -> `outside_allowed` (6.2) instead. `run_candidate` itself (`models/src/runtime.rs:178`) is **not** changed: it keeps refusing a run without a plan, and `tokens_for` goes through it, so no model credential can be read for an outside run (third barrier) |
| RUN:2859 `task_gate` | files user requests on the task list | outside run: return at once |
| RUN:2890-2935 critical guard, and the same lines in batch.rs (~452, ~608) | asks a model whether the user wanted this | outside run: section 6.3 instead; no model call |
| `saved_approval` (`policy.rs:285`) | may offer and use "Remember" | `onward` (policy.rs ~:294) also true for `run.outside`; `rememberable_call` then answers no, as it already does for a run started by another agent's message |
| `call_inner` (`ENG/tools/dispatch.rs:178`) | a tool set to run in the background returns only a start notice | outside run: always foreground |
| RUN ~3385 `build_work` finish | becomes a background task whose end wakes the agent | outside run: skip `background_detach_record` and take the branch that exists for "no task capacity": status `waiting_external`. Recovery follows the job (`follow_build`, recovery.rs:140) and puts the real result into this run (`return_build_result` :579) |
| `auto_plus::at_step` (`auto_plus.rs:115`) | counts steps | outside run: not counted |
| `save_run_inner` (REPO:938) | a stopped or paused run waits for a person's "resume" | outside run: `stopped` or `paused` is saved as `cancelled` with its reason. Otherwise a set-aside stopped run is indexed `parked` (`index_status` REPO:18) and shown as "waiting for approval" for ever |
| `command` "resume" (`src/api/chat.rs:654`) | | outside run: 409 "Ask the outside agent to send this call again." |
| `staging::run_notice` (`crates/modules/notifications/src/staging.rs:82`) and "run.started" (REPO ~1905) | one event each per run | outside run: only `run.waiting_approval`. Otherwise every call puts two rows in the bounded app-wide outbox and pushes other events out |

`finish_outside(run)`: status `completed`, save kind `run_status`. No final reply, no closing-status model call, no naming, no notice (the same shape as the end of `finish_parked`, `parked.rs:137`).

Unchanged and relied on: typed messages and notices never skip, detach or park the call, because `pending_steer` returns nothing for a run with `parked == true` (`followup.rs`);
approval, expiry (86,400 s) and taking the slot back (`scheduler.rs:107-150`); every check of `foreground_check` (`dispatch.rs:560-680`); command budget; action ledger.

### 6.2 `outside_allowed(run, access) -> Result<bool>`

**By kind.** The no-model rules of 6.1 (no phase `model`, no model grant, always foreground, no task gate, stopped means cancelled, fewer events) hold for `kind: "call"` only. `ask` and `child` are ordinary model runs with a pinned plan: their ordinary model grant is asked **and** `outside_allowed`.
Critical calls (6.3), saved approvals and the ledger origin (6.5) are the same for all three kinds. The engine part is release R2; the answer for all kinds is release R3 of the overview.

**Built (R3).** `outside_allowed` (`crates/modules/chat/access`) says yes only while the run's person, way and chat fit its connection and that connection stands; a read
fault is an error, never a yes. What such a run causes carries a mark of kind `child`:

- **Chats, sub-agents and messages:** an opened chat keeps `outside_origin`. A message waits for a run of its own (`own_run` in the queue) and never joins a run the person started.
- **Notices** in a chat of the outside agent, or in one its work opened: the run goes on for the connection. A switch off: the notice waits. Connection over: the text is
  stored in the chat and no run starts. An answer to a request goes on for the run that asked. A run that also holds something the person typed is the person's.
- **Notices in the person's own chat (R4)** follow the same rules when an outside agent caused them: the run the notice names has the mark, or the chat it reports on belongs to a connection
  (`caused_by`, `CHAT/session_messaging.rs`). A host request filed by such a run keeps that run in `host_request_origin:{request id}`, and the notice of its outcome names it (R5). Notices of different connections and the person's own are separate messages, so the person's own take no mark and wait for no paused
  connection. The run of a marked one is its own (`own_run`). Not recognized: a broker board note, because a broker task records the chat that owns it and no run;
  it starts the person's own run. While a marked run works in the person's chat, the person's messages and own notices still join it, as they join any run there.
- **Automations and watches:** `origin_outside` is set when an outside agent's run makes, changes or resumes one, and cleared when the person does. A switch off: that one run is
  skipped (a one-time automation is paused). Connection cancelled: the automation is paused and says why.

New method on the engine port `ChatAuthority` (`ENG/runtime/ports.rs:137` region), **default `Ok(false)`**. The host side (`crates/modules/chat/access/src/lib.rs:372` region) returns true only if all hold:
app-wide switch on; `access.admitted()`; the switch of the run's own `way` in `access.capability_level.outside_access`; the connection passes `still_open` (`access.md` 5). For `ask` and `call` person, agent and way must equal the connection's, and the chat's line must be the connection's.
A `child` may run on another agent of the person or in another chat: there the connection's own agent and level are checked for the switch, and the ordinary access check covers the agent the child runs on.
A database that can't be read is an error, not a refusal (existing rule `access_unreadable`: nothing runs and it is read again).
It is asked at: every loop step; just before dispatch (RUN ~3090); inside the dispatcher twice (`foreground_check`); recovery (recovery.rs ~1195); the pass over waiting cards (`scheduler.rs` `requeue_waiting`);
and when the person presses Approve (`tool_approval.rs:178`). All six are existing calls of the grant functions, so there is no new call site to forget.

### 6.3 When a person is asked (C1)

The app's existing rule and nothing beside it. `guard_mode(tool, agent settings, level guard off)` (`ENG/runtime/critical_guard.rs:102`) already answers:

| `guard_mode` | In-app agent | Outside run |
|---|---|---|
| none (not critical, or the agent's guard mode is off) | execution mode decides | the same |
| `Record` (level's Tool guard off, or the agent's mode is record) | a model judges, the result is recorded, nothing is held | recorded without a model call: `{"mode":"record","passed":false,"line":"Asked for by the outside agent \"NAME\" (name not verified)."}`; execution mode decides |
| `Enforce` | a model judges; a call no message asked for waits for the person | no model call, never passed: `apply_guard` sets `guard_hold`, so the call always waits for the person |

- Change: in the step (RUN ~2897) and in the batch path, `if run["outside"].is_object()` use that fixed record instead of `guard_unlocked`. Everything after it is unchanged: `needs_specific_approval`
  (retry_guard.rs:340) forces the card in every mode, the scheduler never turns it into an automatic yes, the dispatcher refuses without `human_approved` (dispatch.rs:387, 417).
- The exemption for broker coordination messages (`coordination_message`, RUN ~2925, batch.rs ~608) does not apply to an outside run.
- No exemption for `request_credential` and `request_site`: they are critical in their `tool.json`, so with the guard on the person approves the request and then answers it on the same page.
- **Scripts need no extra check.** `step_kind_allowed` (`crates/modules/abilities/src/scripts.rs:94`) allows only reading tools and `browser_input` as script steps, when saving and again when running
  (`scripts_adapter.rs` `refusal`, `run_script`); no critical tool can be a step. The earlier second computation in the dispatcher is dropped; a test keeps this true for all definitions.
- **Work the outside agent causes elsewhere** is a normal run of the person's agent and carries `run.outside` with `kind: "child"` and the same connection, whether a direct call, an ask or another child caused it. So its critical calls wait for the person, and it ends with the connection:
  - `start_session`, `start_spawn`, `message_session`: `stamp` (`crates/modules/chat/host/session_messaging.rs:383`) sets it on the run; the opened chat keeps `session.outside_origin`, so later runs a notice starts there have it too, and so do runs its reports start in the person's own chat (6.2). A message the person types in that chat is the person's own and starts an ordinary run.
  - **Automations and `watch_sessions`.** `watch_sessions` (`crates/modules/extensions/host/plugins.rs:625`) is not critical and stores a text that is later admitted as a run for up to 30 days. For such runs the guard's model is given the stored text as the task to judge by (`crates/modules/actions/host-storage/src/storage.rs:343-362`),
    so an outside agent could write its own permission. Hence: when the calling run has `run.outside`, `modules::tool_call` (`crates/modules/extensions/host/modules.rs:651`) passes it on, the automation service keeps it in one optional field `origin_outside` of the definition, and `modules::admit` (:1112) stamps every run it starts, manager reviews included.
    A change made by the person's own run or on the Automation page clears the field, because then the person has decided on it. Before it starts a run, `admit` asks `carried_on` (`access.md` 5): none after a cancel -> the automation is paused with "The outside agent NAME that made this is no longer connected." None because the 30 days are over and nobody reconnected yet -> only this occurrence is skipped; the next one asks again.
  - Runs that a notice starts in an ask chat: section 15.

### 6.4 Two at once

Each outside call is its own run, so parallel calls need nothing new. They share: the person's runs at once, the server ceiling (10), 4 tool calls at once per app (`max_parallel_calls`), per-tool permits.
Per-run command limits (2 at once, 3,600 s) mean nothing with one call per run; the per-person ones still apply (4 at once, 14,400 s a day, `usage_ledger.rs:646,674`).

### 6.5 Ledger origin

- `intent::automated_run` (`crates/modules/actions/src/intent.rs:178`) gains `|| run["outside"].is_object()`: an outside call is never proof that a person wanted a second identical action.
- `prepare_with` (`crates/store-host/src/actions_ledger.rs:66`): for an outside run add `candidate["outside"] = {connection_id, client_name, way}` and `request_link = "outside"` (today it would be `"automated"`).
- `panel_row` (:415) shows "Outside agent: NAME". `requester` stays the person: the ledger and its duplicate protection are theirs.

## 7. Answers

`wait_call(app, from, run_id, seconds, offset, answer)` reads the plain `run_index` status every 200 ms, then every 500 ms after 5 s (no decryption, one indexed row). It stops early on an end state or on a waiting card.

| Run state | `state` in the answer | Text / fields |
|---|---|---|
| index `queued`, `running`; `waiting_external` | `running` | "Still running. Call check_request with this id." |
| view `waiting_approval` | `waiting_for_person` | what is asked (tool name), the handover link from the chat part, "The app runs it itself once approved" |
| `completed` with row `tool:{call_id}` in `interactions` | `finished` | the tool's own result; `is_error` true when its status is denied, rejected, error, failed or held |
| `completed` without that row | `not_run` | "The app was changed before this ran. Send it again." (only after a rollback) |
| `cancelled` (or `stopped` / `failed` left by an older release), nothing dispatched | `not_run` | the saved reason (connection ended, switched off, stopped by the person) |
| `completed`, and `cancel_request` took back what it had asked the person | `not_run` | "It was cancelled before the person answered." |
| the run's saved status is `recovery` with `uncertain: true` (a write was going when it was cancelled or cut off; `command` in `src/api/chat.rs` ~:626 saves that, and the index shows it as `parked`) | `outcome_unknown` | "It may have taken effect. Check before sending it again." |

For index `parked` the saved run is read once to tell a waiting card from `recovery`. **A question that was taken back counts first**: the tool's own result only says that it asked, so the answer is `not_run`. Otherwise the row `tool:{call_id}` decides in every end state: a cancel that lands after the result was saved still gives `finished` with that result, and the text "It had already finished when the cancel arrived."

Common shape: `{state, request_id, tool, result?, result_part?, messages_from_person?, repeated?}`. A declined card is `finished` with the app's normal declined result.

- **`check_request {request_id, offset?}`**: looks up the run in the person's own store and requires `run.outside.line_id == caller.line_id`, so it still works after a reconnect. Anything else, including another client of the same person, is
  "No such request". It waits like a call. It costs no message and no slot, and counts only as a request.
- **Large results**: no overall size limit exists in the engine; the worker keeps at most 1 MiB. The stored result is always complete. The answer carries at most `result_max_chars` (45,000, because Claude Code puts a result over 50,000 characters into a file), its first line says "Part N of M. Call check_request with request_id "…" and offset X for the next part.", cut at a character boundary, with
  `result_part: {offset, next_offset, total}`; `check_request` with `offset` gives the next part.
- **Handed over** is recorded (`handed_over_at`) when a `finished`, `not_run` or `outcome_unknown` answer is built.
- **Built (R5):** `answer` names the request that is answered, so asking again under the same name within 2 minutes brings the same messages, and new ones after them (`handover.md` 3.4). `messages` holds only what the person wrote; the app's own notices are in `notices`. A waiting call asks every 3 seconds whether its connection is still open, and once more at the end; when it is not, nothing is handed out. `follow_call` goes on waiting while only a request the caller knows of stands in the way.
- **Messages from the person** and answers to forms, credentials and site requests are taken from the chat part's list for this connection and added to the next answer of any kind.
- The outside agent cancels with the protocol's cancel: the existing `command(run, "cancel")` (`src/api/chat.rs:626`) after the same ownership check. A write that was already going ends as `outcome_unknown`.

## 8. The same call sent again: exact rules

"Same" = same connection, same chat, same tool, same arguments after `retry_guard::strip` (order of keys and `_repeat_*` ignored). Read inside the account lock, so two identical calls at the same moment give one run.
"Repeatable" = the tool's repeat risk is none or exempt, or it is a read action (`retry_guard.rs:62-90`).

| # | Newest earlier call | What happens |
|---|---|---|
| 1 | not finished (queued, running, waiting for the person or for a build), or finished while its request to the person still waits (credential, Git access, website, form) | attached to it: same request id, same card, same link. Never a second execution, also when `_repeat_of` is sent |
| 2 | finished, result never handed over | that result is returned, once, `repeated: true` |
| 3 | finished and handed over, repeatable | new call |
| 4 | finished and handed over less than `resend_seconds` ago, not repeatable, no `_repeat_of` | the stored result again, `repeated: true`, with "Not run again. To run it again on purpose, add _repeat_of: ID" |
| 5 | finished longer ago in the same burst, or `_repeat_of` was sent | new run, with `retry_guard.actions[key] = {call_id, state}` copied from the earlier run; the existing `admit` (retry_guard.rs:215) decides: named, reason, approval, or a warning only, as the level's repeat guard is set |
| 6 | earlier burst | new call. The action ledger still protects critical and duplicate-protected tools across bursts |

Row 4 is the difference between "the answer got lost and the client sent it again" and "do it twice". Without it, a level whose repeat guard only warns (operators on the live default agent) would run a lost-answer resend twice.
A call that ended as `outcome_unknown` is copied into row 5 with state `uncertain` whatever its age in the burst; row 4 does not apply to it.
Outside tool schemas of tools that are not repeatable get the two optional fields `_repeat_of` and `_repeat_reason`; the argument check already accepts them (`arguments.rs:16`).

## 9. Allowance and speed

- **Speed**: counted once, by the access part's `admit_call`, before `start_call`. Nothing is counted here. `check_request` counts only as a request.
- **Allowance**: a burst is one message. Burst id = the connection's newest row younger than `burst_gap_minutes` whose burst began less than `burst_max_minutes` ago -> its `burst_id`; else a new one = this run id.
  A new burst is checked with `enforce_turn_limits` and writes `turn_record(agent, burst_id)` in the same transaction as the run (as `send_message` does), so the person's page "messages left" counts it.
- Those functions sit in root `src/api/agent_members.rs:416-556`. Move `turns_since` (:444), `turn_record` (:456), `record_turn` (:465), `limit_windows` (:493), `enforce_turn_limits` (:515) to `webagent-app-access` (it already holds the request limits);
  root keeps a re-export. About 130 lines, no behaviour change.
- Plan refusals (`usage_ledger::refusal`) are checked for every call, not once per burst: an account that ran out stops at the next call.
- A burst also ends `burst_max_minutes` after its first call, **and after as many calls as one message may take model steps**: the lower of the level's and the owner's plan's step limit (100 on Free, 500 on Plus), or `burst_max_calls` where neither sets one. Without that, one message would buy 3,600 calls
  (60 a minute for an hour), which the plan's limits would never see because they count model calls. A burst's calls are its rows in `outside_calls`. A burst is at most an hour long and rows live 48 h, so none is missing. (Question 6 of the overview.)

## 10. Restart, repeat, two at once, switch off, cancel

| Event | Queued | Card open | Running a read | Running a write | Finished |
|---|---|---|---|---|---|
| Loop or app restart | claimed later as usual | card stays (nothing in memory) | runs again (recovery.rs ~1245) | 14 resumable writes ask the worker for their outcome, others end as outcome unknown, never run again (recovery.rs:1200-1240) | result readable |
| Outside agent sends it again | attached | attached | attached | attached | section 8 |
| Its request connection drops | nothing changes: the run does not depend on the request | | | | |
| Level switch, app switch or connection ends | cancelled at the next step | card withdrawn by the pass over waiting cards, or refused when Approve is pressed | finishes; result stays in the chat but `check_request` refuses, as the connection is gone | same | readable by the person in the chat |
| Person presses Stop | cancelled | cancelled | cancelled | outcome unknown | |
| Card not answered in 24 h | | counts as declined; `finished` with that text | | | |
| Global stop switch | cancelled | cancelled when answered | cancelled before dispatch | as today | |

Ending a connection also cancels its open runs at once: `cancel_open_calls(connection_id)`, which uses `stop_connection_runs` (release H5b), so asks and child runs stop too. The checks of 6.2 remain the guarantee; this only makes it immediate.

State transitions of an outside run: `queued -> running -> completed`; `running -> waiting_approval -> queued -> running -> completed`; `running -> waiting_external -> queued -> running -> completed`; any unfinished -> `cancelled`; `running -> queued` after a lost lease.
No new status.

## 11. The tools this caller may use

- **Loading is not needed.** The research notes say on-request abilities are offered only after the model loads them. The code says otherwise: `tool_gates_in` (`crates/modules/abilities/src/catalog.rs:2140`) uses the loaded list only to select,
  and "every enabled tool's schema is sent; only Off hides it" (:2099). So `loaded_abilities: []` gives every tool the level has, in the list and at dispatch, and the reset at RUN:3790 is harmless.
- Extract RUN:4075-4150 (schemas, gates, core tools, the `start_session` and `web_search` changes, the decision filter) into `ENG/runtime/offered.rs`:
  `offered_tools(app, access, agent_id, visibility, ability_state, loaded, presence) -> Vec<Value>`. The model part calls it with the same inputs, so its list stays byte-identical (test).
- **Built (R5)** as `Runtime::outside_tools(chat, person, agent)`, for an existing chat or a new one (`ListFor`), in `ENG/runtime/outside.rs`, with `LEFT_OUT` and `RESERVED`; `has_guide` is added by the port.
- `outside_tools(app, caller)` = `offered_tools` (after `hide_without_model_role`) minus the hidden list, minus `_execution_mode`, plus per tool: `effect`, `critical`, `asks_person` (policy after the execution mode, or `must_ask`), `has_guide`.
  Used by the list **and** by step 6 of `start_call`, so a tool that is not listed can't be called.
- **Left out** (C3): only tools that cannot work for an outside caller. One constant `LEFT_OUT` in `ENG/runtime/outside.rs`; a test checks that each id exists:

| Id | Why it cannot work |
|---|---|
| `background_calls_read`, `background_calls_cancel` | outside calls always run in the foreground of their own run, so there is never a background call to read or cancel; `check_request` and `cancel_request` do this |
| `recall_compacted` | pages the folded parts of the app model's own history; a direct chat has no model history and is never folded |
| `context_assets` | lists and unloads what the app's own model has loaded; an outside run loads nothing |
| `set_app_view` | needs the person's page open on this chat within 120 seconds (its tool skill: "No browser means the request remains unapplied") |
| `remember_automation_state` | "Only works in a run an automation started" (its tool skill) |
| `prebuild_audit_task_view`, `prebuild_audit_verdict`, `prebuild_audit_dispute_result` | work only in the audit run the app itself started |

  Everything else follows the level's ordinary permission, also `load_skill`, `list_skills`, `read_own_prompt`, `prompt_slot_read`, `task_list_read`, `task_list_write` and `set_execution_mode`
  (entering Auto needs the person's approval by its own rule). `read_session`, `search_sessions`, `list_sessions`, `main_notes_read` and `action_ledger_read` let the outside agent read the person's **other** chats and notes; the consent page says so.
- **Guidance**: `load_skill` and `list_skills` are ordinary listed tools; the separate `get_tool_guide` is dropped. For a direct call `load_skill` always returns the full text (`supply_text`, R5). For the app's own model `skill_acknowledgment`
  (`crates/modules/abilities/host/base/skills_adapter.rs`) answers only "already supplied to the current model context", or a receipt whose text reaches the model through the prompt; an outside agent has no such prompt.
- `check_request` and `cancel_request` are reserved names; a test refuses a tool definition with either name.

## 12. Rollback to an older release

| Situation when the older release starts | What it does | Why it is safe |
|---|---|---|
| Queued outside run | `parked` and nothing pending -> `finish_parked` (RUN:3582) -> `completed`, no tool run, no model step, no notice (there are no `parked_tasks`) | the call shows as `not_run` once the newer release is back |
| Open card | the pass over waiting cards finds no pinned plan -> "Specific action authorization changed", stopped; pressing Approve is refused (`tool_approval.rs:178`) | nothing runs |
| Run cut off in a tool | recovery: grant false -> `stopped`; a write is recorded as outcome unknown | nothing runs again |
| Table and settings file | not read | |

Checked by reading, not by running an old release. Every release below is safe on its own because nothing can create an outside run before R5, and nothing can call R5 before the protocol part's route exists and the switches are on.

## 13. Security rules, and the test for each

| Rule | Test (crate) |
|---|---|
| An outside run never reaches a model | an outside run in phase `model` ends cancelled; the test provider counts 0 calls over success, refusal, card, restart, cancel; `tokens_for` on an outside run is an error (engine, models) |
| A critical tool asks exactly when the app's rule says so | for every definition with `critical: true`: guard enforcing -> `waiting_approval` in modes Ask, Auto, custom Auto; level guard off or agent mode record or off -> follows the mode, recorded, 0 model calls; the same through the batch path; the scheduler pass in Auto leaves the card |
| No critical tool can be a script step | `step_kind_allowed` is false for every definition with `critical: true` |
| The outside agent can't approve | belongs to the credential part; here: no function in this crate sets `decision` (test on the public functions) |
| A watch cannot carry its own permission | `watch_sessions` from an ask chat and from a chat it opened, text "delete everything", guard enforcing: the critical call waits for the person, and no guard model is asked; connection cancelled: nothing starts; changed by the person: an ordinary automation again |
| Access is live | turn off each of: app switch, level switch, connection, account, membership, ability, tool: before claim, while the card waits, between approval and dispatch -> not run (7 x 3 cases for each kind, two real accounts) |
| One line can't read another's requests | same person with two clients, and two persons: "No such request" in both cases, same text as for a made-up id |
| Left-out and off tools can't be called by name | same refusal text for left out, off, unknown |
| Instructions are never sent unasked (C3) | a marker in the agent's instructions appears in no list, description or error; `read_own_prompt` returns it only at a level that has the tool |
| Guidance follows the level | `load_skill` returns the full text for a tool and for an ability skill of the level; refused for an Off ability and `../` |
| No double execution | 20 identical calls at once -> 1 run; rows 1-6 of section 8 one by one; crash between row and run |
| Allowance can't be passed | visitor level with 1 message a day: calls within a burst pass, the first call after the gap is refused, and so is call number (step limit + 1) without a gap |
| Client name is only text | control characters, 1 MB name, HTML, quotes on the card |
| Client can't set server fields | `outside`, `parked`, `calls` in a message body are refused |

Items for `docs/security-spec.md`: a new ID "a direct call never uses the app's model; an enforced Tool guard always asks the person for a critical call"; section 6 accepted risks: every tool of a level, including reading the person's other chats.

## 14. Every administrator and other writing tool, in Auto mode

Counted again today from the 307 definitions: 50 administrator tools (27 write, not critical; 4 critical; 19 read), 56 other writing tools not marked critical, 76 other critical tools. Since that count (12-24), `prebuild_audit_dispute_result` was added (R3b) and `postbuild_audit_verdict` was removed with its ability (R7), and `mcp_call_tool` became critical (task shop-mcp-critical, counted in); the other numbers above are not recounted, but table 14.1 lists the tools as they are now.
The column shows Auto mode with the level's Tool guard **on** (C1). With the guard **off**, as for the Operator level of the default agent today, the critical tools marked "asks" run unasked as well.
Administrator tools exist only for an administrator on an administrator-owned agent. "On now" = the shared default agent. In Ask mode a tool also asks where its column "Operator / Member / Visitor" says so.

Writing tools that run without asking in Auto: guard on 83 (27 administrator + 56 other; 79 of them are offered to an outside agent), guard off every writing tool.

### 14.1 Administrator tools (all 50)

| Tool | Ability | Effect | Operator / Member / Visitor | Auto, Tool guard on | On now |
|---|---|---|---|---|---|
| agent_review | diagnostics | write | runs (live: asks) / off / off | **RUNS UNASKED** | no (tool off) |
| build_edit | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| build_release | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| build_work | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| checkout_edit | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| file_edit | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | yes |
| file_write | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | yes |
| git_tool | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| host_admin | host_admin | write | runs / off / off | **RUNS UNASKED** | yes |
| performance_work | native_tools | write | asks / off / off | **RUNS UNASKED** | ? |
| prebuild_audit_dispute_result | prebuild_audit | write | runs / runs / runs | **RUNS UNASKED** | no (ability off) |
| prebuild_audit_verdict | prebuild_audit | write | runs / runs / runs | **RUNS UNASKED** | no (ability off) |
| prompt_slot_write | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| python | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| resolve_conflict | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| shell | codebase_admin | write | off (live: asks) / off / off | **RUNS UNASKED** | yes |
| source_patch | native_tools | write | runs / runs / runs | **RUNS UNASKED** | ? |
| source_preview_start | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_preview_stop | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_rollback | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_site_create | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| steward_action | broker_steward | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_close | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_open | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_send | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| test_login | diagnostics | write | runs (live: asks) / off / off | **RUNS UNASKED** | no (ability off) |
| workspace_seed | native_tools | write | runs / runs / runs | **RUNS UNASKED** | ? |
| broker_events | broker_steward | read | runs / off / off | runs (read) | no (ability off) |
| broker_incidents | broker_steward | read | runs / off / off | runs (read) | no (ability off) |
| build_status | host_admin | read | runs / off / off | runs (read) | yes |
| file_list | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| file_read | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| file_search | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| get_tunnel_url | remote_tunnel | read | runs / asks / asks | runs (read) | no (ability off) |
| prebuild_audit_task_view | prebuild_audit | read | runs / runs / runs | runs (read) | no (ability off) |
| prompt_slot_read | codebase_admin | read | runs (live: asks) / runs / runs | runs (read) | no (tool off) |
| read_diagnostics | diagnostics | read | runs (live: asks) / asks / asks | runs (read) | no (tool off) |
| repository_access | git_control | read | runs / asks / asks | runs (read) | no (ability off) |
| source_remote_read | git_control | read | asks / asks / asks | runs (read) | no (ability off) |
| source_review | native_tools | read | runs / runs / runs | runs (read) | ? |
| source_site_status | git_control | read | asks / asks / asks | runs (read) | no (ability off) |
| state_inspect | codebase_admin | read | runs (live: asks) / off / off | runs (read) | no (tool off) |
| terminal_list | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| terminal_read | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| terminal_wait | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| commit_and_push | git_control | write | asks / off / off | asks | no (ability off) |
| source_publish | git_control | write | asks / off / off | asks | no (ability off) |
| source_remote_commit | git_control | write | asks / off / off | asks | no (ability off) |
| start_tunnel | remote_tunnel | write | asks / off / off | asks | no (ability off) |

### 14.2 Every other tool that writes or is critical (133)

| Tool | Ability | Operator / Member / Visitor | Auto, Tool guard on | On now |
|---|---|---|---|---|
| attach_file | user_files | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| generate_image | image_generation | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| issue_manage | issue_reporting | runs / runs / asks | **RUNS UNASKED** | yes |
| issue_write | issue_reporting | runs / runs / runs | **RUNS UNASKED** | yes |
| main_notes_write | main_notes | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| manage_session | agent_management | asks / asks / asks | **RUNS UNASKED** | yes |
| offer_choices | reply_buttons | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| remember_automation_state | automation | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| sandbox_delete | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_file | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_present | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_python | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_save | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_share | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_shell | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| save_file | user_files | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| script_run | scripts | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| script_save | scripts | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| set_app_view | app_control | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| start_session | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| start_spawn | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| stop_session | agent_management | asks / asks / asks | **RUNS UNASKED** | yes |
| sync_now | p2p | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| task_list_write | task_progress | runs / runs / runs | **RUNS UNASKED** | yes (core) |
| watch_sessions | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| cf_cache_purge | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_d1_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_embed_snippet | cloudflare | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| cf_kv_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_pages_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_queue_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_r2_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_workers_pull | cloudflare | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| cf_workers_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_issues_write | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_pr_write | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_pull | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_issues_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_mr_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_pipeline_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_pull | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| run_on_device | run_on_device | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| knowledge_file_delete | managed_knowledge_files | asks / off / off | **RUNS UNASKED** | no (ability off) |
| knowledge_file_save | managed_knowledge_files | asks / off / off | **RUNS UNASKED** | no (ability off) |
| memory | memory | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| sql_query | sql_databases | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_create | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_delete | wiki_context | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_restore | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_set_status | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_update | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| browser_extension_action | browser_extension | asks / asks / asks | **RUNS UNASKED** | yes |
| browser_input | browser_control | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| browser_sign_in | browser_control | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| ssh_cancel_job | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| ssh_run_command | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| ssh_start_job | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| amazon_update_listing_price | amazon | asks / asks / asks | asks | no (ability off) |
| bigcommerce_create_checkout | bigcommerce | asks / asks / asks | asks | no (ability off) |
| btcpay_create_invoice | btcpay | asks / asks / asks | asks | no (ability off) |
| ebay_create_inventory_item | ebay | asks / asks / asks | asks | no (ability off) |
| ebay_create_offer | ebay | asks / asks / asks | asks | no (ability off) |
| ebay_end_offer | ebay | asks / asks / asks | asks | no (ability off) |
| etsy_create_draft_listing | etsy | asks / asks / asks | asks | no (ability off) |
| paypal_capture_order | paypal | asks / asks / asks | asks | no (ability off) |
| paypal_create_order | paypal | asks / asks / asks | asks | no (ability off) |
| square_create_payment_link | square | asks / asks / asks | asks | no (ability off) |
| stripe_create_checkout | stripe | asks / asks / asks | asks | no (ability off) |
| add_peer | p2p | asks / asks / asks | asks | no (ability off) |
| cancel_automation | automation | asks / asks / asks | asks | no (ability off) |
| change_agent_setting | config_controller | runs / runs / off | asks | no (ability off) |
| change_app_setting | config_controller | off (live: asks) / off / off | asks | no (ability off) |
| change_user_setting | config_controller | runs / runs / off | asks | no (ability off) |
| create_agent | agent_management | asks / asks / asks | asks | yes |
| delegate_to_agent | agent_management | asks / asks / asks | asks | yes |
| delete_webhook | webhooks | asks / asks / asks | asks | no (tool off) |
| edit_agent_prompt | agent_management | asks / asks / asks | asks | yes |
| edit_own_prompt | self_editing | asks / asks / asks | asks | no (tool off) |
| event_subscribe | automation | asks / asks / asks | asks | no (ability off) |
| event_unsubscribe | automation | asks / asks / asks | asks | no (ability off) |
| manage_agent_chat_config | agent_management | runs / runs / asks | asks | yes |
| manage_agent_skills | agent_management | asks / asks / asks | asks | yes |
| manage_widget_triggers | agent_management | asks / asks / asks | asks | yes |
| mcp_add_connection | mcp | asks / off / off | asks | no (ability off) |
| mcp_call_tool | mcp | asks / off / off | asks | no (ability off) |
| message_session | agent_management | runs / runs / asks | asks | yes |
| pause_automation | automation | asks / asks / asks | asks | no (ability off) |
| promote_spawn | agent_management | asks / asks / asks | asks | yes |
| register_user | base | asks / asks / asks | asks | no (tool off) |
| register_webhook | webhooks | asks / asks / asks | asks | no (tool off) |
| remind_me | automation | asks / asks / asks | asks | no (ability off) |
| remove_own_skill | self_editing | asks / asks / asks | asks | no (tool off) |
| remove_peer | p2p | asks / asks / asks | asks | no (ability off) |
| request_credential | credentials | asks / asks / asks | asks | no (ability off) |
| request_human | human_escalation | runs / runs / asks | asks | no (ability off) |
| resume_automation | automation | asks / asks / asks | asks | no (ability off) |
| run_automation_now | automation | asks / asks / asks | asks | no (ability off) |
| save_own_skill | self_editing | asks / asks / asks | asks | no (tool off) |
| schedule_task | automation | asks / asks / asks | asks | no (ability off) |
| set_agent_ability | agent_management | asks / asks / asks | asks | yes |
| set_agent_tool | agent_management | asks / asks / asks | asks | yes |
| staff_message_send | human_escalation | runs / runs / asks | asks | no (ability off) |
| staff_message_update | human_escalation | runs / off / off | asks | no (ability off) |
| update_agent | agent_management | asks / asks / asks | asks | yes |
| update_automation | automation | asks / asks / asks | asks | no (ability off) |
| cf_cache_purge_all | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_dns_write | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_pages_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_pages_deploy | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_storage_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_workers_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_workers_release | cloudflare | asks / asks / off | asks | no (ability off) |
| gh_access_write | github | asks / asks / off | asks | no (ability off) |
| gh_branch_delete | github | asks / asks / off | asks | no (ability off) |
| gh_commit | github | asks / asks / off | asks | no (ability off) |
| gh_pr_create | github | asks / asks / off | asks | no (ability off) |
| gh_pr_merge | github | asks / asks / off | asks | no (ability off) |
| gh_releases_write | github | asks / asks / off | asks | no (ability off) |
| gh_repo_create | github | asks / asks / off | asks | no (ability off) |
| gl_access_write | gitlab | asks / asks / off | asks | no (ability off) |
| gl_branch_delete | gitlab | asks / asks / off | asks | no (ability off) |
| gl_commit | gitlab | asks / asks / off | asks | no (ability off) |
| gl_mr_create | gitlab | asks / asks / off | asks | no (ability off) |
| gl_mr_merge | gitlab | asks / asks / off | asks | no (ability off) |
| gl_releases_write | gitlab | asks / asks / off | asks | no (ability off) |
| gl_repo_create | gitlab | asks / asks / off | asks | no (ability off) |
| request_site | browser_control | runs / runs / off | asks | no (ability off) |
| save_site | browser_control | asks / off / off | asks | no (ability off) |
| ssh_delete_connection | ssh_control | asks / asks / asks | asks | no (ability off) |
| ssh_request_connection | ssh_control | asks / asks / asks | asks | no (ability off) |

What the table does not show: a tool can lead to another. `shell` and `python` can do almost anything the worker account can, so "source_publish asks" is weaker than it sounds. Outside agents have no second list of their own (C1);
a tool that should ask gets `critical` in its `tool.json`, for the app's own agent too (question 2 of the overview). `ssh_run_command` and `ssh_start_job` are not implemented yet, and `host_admin` changes wait for an administrator **unless an allow-all window is open** for the chat or for everyone (`build-service/host_helper.py:326, 1849`); then they run at once (risk 11 and question 2 of the overview). Those with the widest reach outside the app: `run_on_device`, `browser_input`,
`browser_extension_action`, `mcp_call_tool`, `sql_query`, `cf_workers_write`, `cf_pages_write`, `cf_d1_write`, `cf_r2_write`, `cf_kv_write`, `gh_pr_write`, `gl_pipeline_write`.

## 15. Things that happen in the chat by themselves

| Event in a direct tool use chat | Today | Rule |
|---|---|---|
| A notice (a sub-agent finished, an uncertain action was settled, a host request was answered, a watched chat ended) | `deliver_conversation` (`crates/modules/chat/host/session_messaging.rs:992`) admits it as a message and starts a model run | before `prepare_followup`: if the chat is a direct tool use chat, store the notice text as a "for the outside agent" message (chat part's list) and delete the notice keys in the same transaction |
| Typed message | starts a run | chat part, one fence in message admission |
| Second line of defence | | `prepare_message_inner_body` refuses to prepare any model run for a direct tool use chat, whatever the caller. Every way in (page, API, queue, notices, automation) goes through it |
| Automation or watch the outside agent made earlier | runs in its own chat as a normal agent run | carries `origin_outside`: its runs are `child` runs and it starts nothing once the connection was cancelled (6.3). The cancel dialog says so. A widget runs for its own visitors and is unchanged |
| A notice in an **ask** chat, of any source (a watched chat, a sub-agent, a build, a finished request) | `deliver_conversation` starts a run that nothing marks | the run gets `run.outside` of the chat's connection through `carried_on`. None: the notice text is stored in the chat without a run. Paused by a switch: the notice stays waiting. A run started by a message the person typed is the person's own and gets no mark |

The fence and the refusal are written here because without them "direct tool use never uses the app's model" is false; the message list is the chat part's.

**Built (R4).** A direct chat is one whose `outside_agent.way` is `mcp_tools` (`messages::direct`, `crates/modules/chat/person_requests`).

- **Notices** of every source are stored as one message with a row in `outside_messages`, in the same transaction; no run or queued run is made. This holds whatever the connection may do now.
  The notice records go right after that; the stored receipt keeps a repeat of the same notices after a crash from adding the message again. `wait_call` hands the rows over with the next answer (R5). A row is a notice, not the
  person's words, when `messages::take` returns it with `notice` set (`message_meta:{id}` has `platform_notice`); the answer keeps the two apart.
- **Refusal:** `prepare_message_inner_body` makes no run in a direct chat, whoever asks (a notice, the queue, another chat's message, a module).
- **Builds:** `build_work` in a direct call (`finish`, `check`, `wait`, `decide`) makes no background task. The run waits as `waiting_external`, over restarts too, and the job's end is the result
  of the call. A stalled job, or a broker that can't be read, ends the call early with that as its result; a new call with `action=wait` waits on.

## 16. Files and crates

| Crate / file | Change |
|---|---|
| new `crates/modules/outside_agents/run` (`webagent-outside-run`) | `admit.rs` start_call; `repeat.rs` section 8 (pure function); `burst.rs`; `wait.rs` answers, paging, cancel. The list of tools is in the engine (`runtime/outside.rs`), reached through `CHATAPI/outside_calls_port.rs`. Depends on engine, app-state, app-access, store-host, abilities. About 1,200 lines. No routes: the protocol crate calls it |
| `crates/modules/engine` | new `runtime/outside.rs`, `runtime/offered.rs`; small edits in `runtime/{run,batch,mod,policy,auto_plus,ports}.rs`, `tools/dispatch.rs`, `repository.rs` |
| `crates/modules/chat/access` | `outside_allowed` implementation, through the access part's `still_open` |
| `crates/modules/extensions/host/modules.rs`, `abilities/Core/automation/service/engine.rs` | `origin_outside` (6.3) |
| `src/api/accounts/guest_retention.rs` | a direct call counts as use |
| `crates/modules/models/app` | outside branch in `run_model_authorized` |
| `crates/modules/actions`, `crates/store-host` | ledger origin; table creation |
| `crates/modules/notifications` | fewer events |
| `crates/modules/engine/run-presentation` | `outside` names in the public view |
| `crates/modules/abilities/host/base/skills_adapter.rs` | full skill text for an outside run |
| `crates/modules/access/app` + `src/api/agent_members.rs` | move of the message count functions; `count` public |
| `crates/modules/chat/host` | server field, notice fence, refusal in admission |
| `src/api/chat.rs` | resume refusal (3 lines, in place: the command function is large and not part of this work) |
| docs `docs/outside-agents.md` (planned until R6), `docs/security-spec.md`, `docs/workflow-foundation.md`, `docs/tool-policy.md`, `docs/message-policy.md` | |

This part adds **no HTTP route**. No new dependency.

## 17. Releases

The order and numbers in section 6 replace these. There, R2 holds R2 and R3 below, R3 is the live check and the marks on later work (6.2, 6.3, 15), and R6 is part of P8.

Each is one broker task, off for everyone, safe to roll back.

| # | Content | Tests | Finished when |
|---|---|---|---|
| R1 | `offered.rs` extraction; move of the message count functions. No behaviour change | model tool list byte-identical over fixture levels and modes; existing limit tests in the new crate | live, and a normal chat message shows the same tool list as before |
| R2 | Hard stops: `outside.rs` next/finish, the barriers at RUN:2509/3582/3797, grant branch with default false, stopped -> cancelled, resume refusal, no task gate, guard, saved approvals, background, auto-plus; server field | rows 1 of section 13; a fixture run with `outside` finishes, is refused in phase `model`, survives restart at each point; without the host implementation every outside run is cancelled | tests pass; no code can create such a run |
| R3 | Guard record for outside runs in step and batch; ledger origin; public view; fewer events | section 13 rows 2-3 over all 307 definitions; ledger row carries the names | tests pass |
| R4 | Fence for notices and the admission refusal for direct tool use chats; `build_work` finish through `waiting_external` | each notice source gives a stored message and 0 model calls; a build result lands in the call | tests pass (needs the chat part's chat kind and message list) |
| R5 | New crate: table, `start_call`, repeat rules, burst, limits, waiting, paging, cancel, tool list, guides; `outside_allowed` implementation | section 13 remaining rows; 20 at once; the 6 x 3 switch cases; rollback states of section 12 as fixtures run through `finish_parked` and recovery; time from start to answer for `get_time`, p50 and p95, recorded | tests pass; still no route calls it |
| R6 | After the protocol part's route: live acceptance on dev with the ordinary test account and an administrator account, one real client | read tool, critical tool with approval, decline, resend, large result, switch off in the middle, restart while a card waits | each journey seen once on the live app; docs changed from planned to current |

R1 and R2 can go in parallel with every other part. R3 needs nothing else. R4 needs the chat kind. R5 needs the connection record and the level field.

## 18. Not verified

- Nothing was compiled or run; all statements are from reading.
- Time per call (admission + claim + result) is logged for each call (R5) and printed by the test `the_time_of_a_direct_read_is_measured`; no figure from the live app exists before P3. The client waits up to 300 ms for the loop's poll if the wake is missed.
- The behaviour of older releases with an outside run (section 12) was read, not tried. R5 tests the functions, not an old release.
- `resolve_external` and stalled builds: `follow_build` returns an early result when a build raises an alert. For an outside run that early result ends the call; the outside agent then asks `build_work` status. Read, not tried.
- Whether the page draws a chat that has tool calls but no user or assistant messages well, and how a waiting call shows when a later one has finished (`latest_run_statuses`, `crates/modules/chat/src/session.rs:357`, shows the newest run only). Chat part.
- `ask_user_form` and `offer_choices`: the call ends with the person's answer (the overview section 3.5).
- Which of the tools in section 14 the live levels of other agents have. "On now" is the shared default agent only.
- Retention of old `interactions` rows: only Undo was found to delete them; `outside_calls` rows go after 48 h, but `check_request` finds a run by its record, so results stay readable as long as the chat exists.
