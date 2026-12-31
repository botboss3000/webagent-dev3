---
title: "6. Running the call"
status: planned
summary: "6. Running the call, a part of Design: direct tool use ('act as the agent'), the run part"
index: false
covers: crates/modules/outside_agents/run/src/*, crates/modules/engine/src/runtime/outside.rs, crates/modules/engine/src/tools/retry_guard.rs, crates/modules/chat/access/src/lib.rs
---

# 6. Running the call

Part of [Design: direct tool use ("act as the agent"), the run part](../direct-tools.md).

## 6.1 Changes in the loop. New file `ENG/runtime/outside.rs`, pure functions plus two short methods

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

## 6.2 `outside_allowed(run, access) -> Result<bool>`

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

## 6.3 When a person is asked (C1)

The app's existing rule and nothing beside it. `guard_mode(tool, agent settings, level guard off)` (`ENG/runtime/critical_guard.rs:102`) already answers:

| `guard_mode` | In-app agent | Outside run |
|---|---|---|
| none (not critical, or the agent's guard mode is off) | execution mode decides | the same |
| `Record` (level's Tool guard off, or the agent's mode is record) | a model judges, the result is recorded, nothing is held | recorded without a model call: `{"mode":"record","passed":false,"line":"Asked for by the outside agent \"NAME\" (name not verified)."}`; execution mode decides |
| `Enforce` | a model judges; a call no message asked for waits for the person | no model call, never passed: `apply_guard` sets `guard_hold`, so the call always waits for the person |

- Change: in the step (RUN ~2897) and in the batch path, `if run["outside"].is_object()` use that fixed record instead of `guard_unlocked`. Everything after it is unchanged: `needs_specific_approval`
  (retry_guard.rs:340) forces the card in every mode, the scheduler never turns it into an automatic yes, the dispatcher refuses without `human_approved` (dispatch.rs:387, 417).
- The exemption for broker coordination messages (`coordination_message`, RUN ~2925, batch.rs ~608) does not apply to an outside run.
- No exemption for `request_site`: it is on the `ledger_guarded` rung in its `tool.json`, so with the guard on the person approves the request and then answers it on the same page. `request_credential` is on the `ledger` rung (task widget-r1): no approval, the person answers the credential box.
- **Scripts need no extra check.** `step_kind_allowed` (`crates/modules/abilities/src/scripts.rs:94`) allows only reading tools and `browser_input` as script steps, when saving and again when running
  (`scripts_adapter.rs` `refusal`, `run_script`); no critical tool can be a step. The earlier second computation in the dispatcher is dropped; a test keeps this true for all definitions.
- **Work the outside agent causes elsewhere** is a normal run of the person's agent and carries `run.outside` with `kind: "child"` and the same connection, whether a direct call, an ask or another child caused it. So its critical calls wait for the person, and it ends with the connection:
  - `start_session`, `start_spawn`, `message_session`: `stamp` (`crates/modules/chat/host/session_messaging.rs:383`) sets it on the run; the opened chat keeps `session.outside_origin`, so later runs a notice starts there have it too, and so do runs its reports start in the person's own chat (6.2). A message the person types in that chat is the person's own and starts an ordinary run.
  - **Automations and `watch_sessions`.** `watch_sessions` (`crates/modules/extensions/host/plugins.rs:625`) is not critical and stores a text that is later admitted as a run for up to 30 days. For such runs the guard's model is given the stored text as the task to judge by (`crates/modules/actions/host-storage/src/storage.rs:343-362`),
    so an outside agent could write its own permission. Hence: when the calling run has `run.outside`, `modules::tool_call` (`crates/modules/extensions/host/modules.rs:651`) passes it on, the automation service keeps it in one optional field `origin_outside` of the definition, and `modules::admit` (:1112) stamps every run it starts, manager reviews included.
    A change made by the person's own run or on the Automation page clears the field, because then the person has decided on it. Before it starts a run, `admit` asks `carried_on` (`access.md` 5): none after a cancel -> the automation is paused with "The outside agent NAME that made this is no longer connected." None because the 30 days are over and nobody reconnected yet -> only this occurrence is skipped; the next one asks again.
  - Runs that a notice starts in an ask chat: section 15.

## 6.4 Two at once

Each outside call is its own run, so parallel calls need nothing new. They share: the person's runs at once, the server ceiling (10), 4 tool calls at once per app (`max_parallel_calls`), per-tool permits.
Per-run command limits (2 at once, 3,600 s) mean nothing with one call per run; the per-person ones still apply (4 at once, 14,400 s a day, `usage_ledger.rs:646,674`).

## 6.5 Ledger origin

- `intent::automated_run` (`crates/modules/actions/src/intent.rs:178`) gains `|| run["outside"].is_object()`: an outside call is never proof that a person wanted a second identical action.
- `prepare_with` (`crates/store-host/src/actions_ledger.rs:66`): for an outside run add `candidate["outside"] = {connection_id, client_name, way}` and `request_link = "outside"` (today it would be `"automated"`).
- `panel_row` (:426) carries `outside.client_name`, which the actions list (`web/components/actions/actions-list.js`) shows as the badge "Agent connection: NAME". `requester` stays the person: the ledger and its duplicate protection are theirs.
