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
 "status":"queued", "phase":"tools", "parked":true, "generation":"",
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
The two settings `ask_for_administrator_writes` and `ask_for_tools` are dropped (C1): a tool that should ask gets `record` `ledger_guarded` in its `tool.json`.

## 5. Starting a call: `start_call`

Moved to its own page: [5. Starting a call: `start_call`](direct-tools/starting-a-call-start-call.md).

## 6. Running the call

Moved to its own page: [6. Running the call](direct-tools/running-the-call.md).

## 7. Answers

Moved to its own page: [7. Answers](direct-tools/answers.md).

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

Ending a connection also cancels its open runs at once: `stop_ended` in `crates/modules/outside_agents/host/src/connections.rs`, which uses `stop_connection_runs`, so asks and child runs stop too. The checks of 6.2 remain the guarantee; this only makes it immediate.

State transitions of an outside run: `queued -> running -> completed`; `running -> waiting_approval -> queued -> running -> completed`; `running -> waiting_external -> queued -> running -> completed`; any unfinished -> `cancelled`; `running -> queued` after a lost lease.
No new status.

## 11. The tools this caller may use

Moved to its own page: [11. The tools this caller may use](direct-tools/the-tools-this-caller-may-use.md).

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
| A critical tool asks exactly when the app's rule says so | for every definition with `record` `ledger_guarded`: guard enforcing -> `waiting_approval` in modes Ask, Auto, custom Auto; level guard off or agent mode record or off -> follows the mode, recorded, 0 model calls; the same through the batch path; the scheduler pass in Auto leaves the card |
| No critical tool can be a script step | `step_kind_allowed` is false for every definition with `record` `ledger_guarded` |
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

Moved to its own page: [14. Every administrator and other writing tool, in Auto mode](direct-tools/every-administrator-and-other-writing-tool.md).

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
