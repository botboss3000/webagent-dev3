---
title: "Follow one message"
status: living
summary: "Follow one message, a part of A plain-language tour of v3"
index: false
---

# Follow one message

Part of [A plain-language tour of v3](../code-tour.md).

1. **Sign in and check access.** Account status, role, tier, agent membership,
   and current permissions decide whether the person may proceed. The rules
   are in the Access crate ([lib.rs](../../crates/modules/access/src/lib.rs),
   [authority.rs](../../crates/modules/access/src/authority.rs)) and its administrator routes under
   `/admin/access` ([phase3_api.rs](../../crates/modules/access/app/src/phase3_api.rs)).
2. **Accept and save.** The API writes the user's message, a `queued` run,
   and a receipt in one transaction. Retrying the same message ID returns the
   same run. HTTP 202 means accepted, not answered.
3. **Notice the work.** The loop validates and acknowledges versioned command
   records, then scans queued runs. Queued storage is the execution authority;
   commands are a durable trigger ledger.
4. **Claim a run.** The loop takes a time-limited lease and assigns a new
   generation and revision. An old worker cannot overwrite a newer attempt.
   See `claim_run` and `save_run` in the Engine crate's
   [repository.rs](../../crates/modules/engine/src/repository.rs).
5. **Prepare and call the model.** The loop assembles history, instructions,
   and available tools. Configured model-dispatch gates add trusted, call-scoped
   guidance and private control schemas; this guidance is not durable chat text.
   Before each call, Rust filters the installed ability catalog and tool schemas
   through live agent, account-tier, membership, installation, and session rules.
   The call carries the schema of every tool enabled for it ("Tool schemas and Jev
   decisions" above); `load_skill` returns a skill's text. Showing a tool to the model
   grants nothing by itself.
   Gate configuration is live JSON under `config/engine/gates/`; optional modules live
   under `plugins/gates/`. [workflow.rs](../../crates/modules/engine/src/workflow.rs) names the fixed
   checkpoints; the context-contracts crate's [input.rs](../../crates/context-contracts/src/input.rs)
   defines borrowed inputs and selects temporary contributions,
   [accounting.rs](../../crates/context-contracts/src/accounting.rs) measures append-only history,
   [assembly.rs](../../crates/context-contracts/src/assembly.rs) combines and validates the request and
   [compaction.rs](../../crates/context-contracts/src/compaction.rs) plans and validates history
   compaction (the Context crate's same-named files adapt them to storage and configuration),
   and the Models crate's [transport/mod.rs](../../crates/modules/models/src/transport/mod.rs) sends it.
   Each model-call boundary layers this agent's Identity trigger and verbatim-tail
   metadata over the data-root compaction defaults. The Identity API revision-fences
   those agent overrides; the summary safety limits remain app-wide.
   Prompt texts are live files under `config/configuration/prompts/`, for example
   `execution_modes.json` (read by `crates/modules/agents/src/modes.rs`) and
   `main_chat.json` (read by `crates/modules/chat/src/main_chat.rs`). Each is reread
   when used and falls back to the copy built into the release when it is missing or
   invalid, so an edit needs no rebuild.
   Ask, Plan, and Auto mode prompts provide call-scoped message formatting.
   Agent identity selects no working-message promotion, manual promotion through
   the private control, or automatic promotion of every nonfinal assistant message.
   The Identity API revision-fences edits. Manual promotion guidance accompanies
   the server-owned protocol only in manual mode; closing-notification guidance
   accompanies the separate closing protocol.
6. **Handle tool requests, if any.** Rust checks today's access and tool policy
   again. Auto mode proceeds without per-tool approval after all Deny checks;
   Ask decisions in other modes still pause for a person. A mode switch revokes
   pending approvals and rechecks each undispatched call. Eligible independent
   calls can run together under each tool's concurrency setting; rejected calls get their own
   result. Only a permitted low-level action reaches the Rust tool worker.
   The private `publish_main_message` control stays in Rust. Manual promotion makes a valid working update a nonterminal assistant
   chat row in the same transaction as its tool result. Automatic promotion
   writes each nonfinal assistant message beside its model interaction in one
   transaction. Showing a tool to the model does not permit its use.
7. **Check a final reply.** Rust applies its own output rules. If enabled,
   `publication_size_guard_v1` sees only the reply's byte count, never its text;
   it can pass or reject, but cannot publish. After publication, a separate Run
   status model call outside the run (`start_closing_call` in the Engine crate's
   `runtime/run.rs`) records a flag and short note; a missing, failed or timed-out
   answer records the code-decided flag or the configured `fallback_flag`
   (`unflagged` in `config/engine/gates/closing_status.json`).
8. **Publish once.** Rust commits the completed run, one final assistant
   message, and a publication record with the notification intent together.
   That record has no separate delivery consumer today. See the Engine crate's
   [publication.rs](../../crates/modules/engine/src/publication.rs).

Clients read messages and run status through the API; they do not open database
files directly.

The session-scoped progress endpoint projects saved run state and bounded
checkpoint decisions. Receipts are shown in fixed name order, not execution
order. See [api/progress.rs](../../src/api/progress.rs). This
content-free view has no completion percentage or proof of goal fulfillment.
Its compaction count is the run's saved count of completed summaries; missing
counts mean zero, while invalid or excessive stored counts appear as unknown.
