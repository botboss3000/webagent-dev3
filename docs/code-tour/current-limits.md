---
title: "Current limits"
status: living
summary: "Current limits, a part of A plain-language tour of v3"
index: false
---

# Current limits

Part of [A plain-language tour of v3](../code-tour.md).

The final-reply size guard is the only optional gate module; every gate runs in
Rust ([gates.rs](../../crates/modules/engine/src/gates.rs); `plugins/gates/` holds only
`publication_size_guard_v1/gate.json`).
The context planner can now summarize a completed tool exchange during one
long task when earlier-turn compaction cannot make room. Rust persists the
validated summary before calling the model again; the public chat and tool history remain durable. A background user-store job
removes reasoning from the aged private interaction and completed-run recovery
records after the checkpoint commits. Small inline text attachments are accepted and stored in the
user plane with the message; their text enters context as untrusted source data.
A completed run can supply the source for an explicit session memory note.
The authenticated API saves the bounded note in the user plane. At the next
message admission, Rust freezes the eight newest notes; loop hydration puts
them beside the newest user turn as labeled source data, never instructions.
List and delete are session-scoped. Automatic memory extraction is not
implemented. An ability catalog entry does not imply its tools are registered and
callable.

Authenticated run diagnostics also expose a bounded numeric context summary from
the durable assembly report. These values measure serialized JSON bytes, not
provider tokens; transcript text, instructions and tool contents remain private.

Each call's input ceiling is the smaller of `context.max_context_bytes`
(`config/engine/loop-runtime.json`) and the model's window minus an output reserve
(8,192 tokens by default, `Context::ceiling` in the Engine crate's
[runtime/config.rs](../../crates/modules/engine/src/runtime/config.rs)); optional
`model_profiles` can only lower it.

Bundled skill reads resolve current caller, agent, tier, capability level and
visibility before returning exact catalog assets. Loading never grants execution.
Live bundle validity invalidates the run cache when a manifest or skill changes;
revoked native skill text is masked from future model inputs while its encrypted
journal remains intact. Compacted history remains past evidence, not permission.

Self Editing's read_own_prompt resolves the current caller-owned session before the agent
and rechecks live access and bundle validity around bounded prompt-slot reads.
Incoming user messages can first pass the independent V3 manager in
[crates/modules/manager/](../../crates/modules/manager/src/lib.rs).
With the Identity gate enabled, chat admission stores visible text and a durable
review without creating an agent run. The manager asks the Message review job's decision
model (else the Decision default) and, when that leaves the message open, makes a tool-free call to its text
model (else the System default, else the Modes default); only acceptance commits the model-facing interaction and queued run.
See docs/manager.md for states, ownership and interruption behavior.

Internal slots are omitted; locked slots and nonmanagers are reported read-only.
The separate edit_own_prompt, save_own_skill and remove_own_skill tools target
the agent of the current chat. They require the caller to own the chat, the run to
belong to it, and the caller to administer the agent (its owner or an appointed
agent administrator); live access enforces the last rule (`tool_decision_for_abilities`
in `crates/modules/access/src/authority.rs`). They compare-and-swap revisions, refuse
locked prompt slots and save idempotency receipts. Self-authored skills remain selectable only;
loading one never grants execution.

Agent Management's search_sessions
(`abilities/Core/agent_management/tools/search_sessions`) searches the sessions in
scope by keyword stems. Manual compaction runs only at the next safe
model boundary; the reasoning-filtered source segment and checkpoint save atomically in encrypted
user storage. A hash-only cleanup marker lets the loop retire older reasoning
in a separate atomic transaction. Recall pages that source after masking revocable guidance. Task
checkpoints and declarative components use run-generation fences and revisions.
The session snapshot projects components as display-only data; the chat panel
renders them as text on reload. A model-generated choice, form or approval
display does not submit an answer or authorize an action.
