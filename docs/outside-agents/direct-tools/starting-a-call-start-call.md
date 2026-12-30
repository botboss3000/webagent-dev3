---
title: "5. Starting a call: start_call"
status: planned
summary: "5. Starting a call: start_call, a part of Design: direct tool use ('act as the agent'), the run part"
index: false
covers: crates/modules/outside_agents/run/src/*, crates/modules/chat/host/api/outside_calls_port.rs, crates/modules/chat/access/src/lib.rs
---

# 5. Starting a call: `start_call`

Part of [Design: direct tool use ("act as the agent"), the run part](../direct-tools.md).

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
  for each call and outside the locks (`ToolPort::review`; [manager.md](../../manager.md) "Texts that are not messages"). Refused, or without a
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
