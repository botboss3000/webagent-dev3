---
title: "11. The tools this caller may use"
status: planned
summary: "11. The tools this caller may use, a part of Design: direct tool use ('act as the agent'), the run part"
index: false
covers: crates/modules/outside_agents/run/src/*, crates/modules/engine/src/runtime/outside.rs, crates/modules/outside_agents/protocols/src/mcp/direct.rs, abilities/Core/agent_management/tools/read_session/*
---

# 11. The tools this caller may use

Part of [Design: direct tool use ("act as the agent"), the run part](../direct-tools.md).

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
- **Build tools.** `build_status`, `build_edit` and `build_release` are faces of `build_work`. As for the app's own model, a call with an action that tool offers runs as `build_work` (`runs_as` in `run/src/admit.rs`, by
  `canonical_build_calls`), so the permission and approval of `build_work` decide. The name the caller used must be on its list first, and it is also the name by which a repeat is known.
- `check_request` and `cancel_request` are reserved names; a test refuses a tool definition with either name.

## Following another chat

`read_session` returns a `position`; sent back as `after`, it brings only what is new. This address adds an argument `wait` (1 to 40 seconds) to that tool, which the app's own agents do not get. It is taken out like `_conversation`. While the chat still stands at `after`, the request waits in the endpoint (`wait_for_news` in `mcp/direct.rs`): no run, no run place, and it looks every 2 seconds whether the connection is open and the chat still in reach. News starts the ordinary call; when none comes the answer is `nothing_new` with the same position, and no call is stored. What the person writes in the outside agent's own chat ends the wait at once and comes with that answer. An app that stops ends it too, so that a waiting agent does not hold up a restart. After the wait, the call has only the rest of `answer_wait_seconds` for a place among the runs, and answers "busy" then. A message that joins a working agent's run is a turn of its own from the moment the run takes it in. A tool that asks the person first never waits. Each wait counts as one call and one waiting answer.
