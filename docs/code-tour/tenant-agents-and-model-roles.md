---
title: "Tenant agents and model roles"
status: living
summary: "Tenant agents and model roles, a part of A plain-language tour of v3"
index: false
---

# Tenant agents and model roles

Part of [A plain-language tour of v3](../code-tour.md).

<!-- TENANT-MODEL-ROUTE: resolve authority, then pin the role before dispatch. -->
The agent directory fixes each owner. A separate membership capability appoints
an agent administrator for model and member administration, without changing
tool or ability authority. Owners appoint administrators; delegated administrators
assign existing accounts as members or visitors. Installation administrators
retain oversight without becoming owners. See `agent_authority` and
`assign_agent_membership` in the Access crate's storage adapter,
[access/host-storage/src/repository.rs](../../crates/modules/access/host-storage/src/repository.rs).
Initial owner creation advances access revisions while preserving the creator's
sign-in, allowing immediate configuration and retry. Later membership edits
rotate sign-in generation and stop affected work.

The Models API mounted at `/models`
([models/host/api/selection.rs](../../crates/modules/models/host/api/selection.rs)) resolves the selected agent before
returning a filtered catalog or accepting changes. Only a connection owner can
edit its credentials or sharing grants. Both the connection and model entry
must grant an agent access. Rust mints credential references; browser input
cannot select another owner's stored secret.

[models/src/selection.rs](../../crates/modules/models/src/selection.rs) separates roster membership,
capabilities and role appointments (Modes default, System default, Image generation, Voice,
Critical guard, Decision default, Scout, Helper, Dictation, Compaction, Session naming, Run
status, Message review's text and decision models) plus per-mode models; see
[model-assignment.md](../model-assignment.md). Backups belong to each roster entry (its ordered
aliases); role-level backups are retired. A permitted
custom choice selects one roster entry without changing Standard. The chat footer
reads permitted choices through `crates/modules/chat/host/api/chat_controls.rs`. Its revisioned preference
and retry receipt live in the owning user session; admission rechecks the choice
and pins it for dispatch. The loop consumes a newer composer revision at the next model-call boundary without another user message, preserving the current call and separate Compaction and Run status plans. The public run view exposes only the dispatched model ID.
Usage accounting in `crates/modules/usage/src/lib.rs` accepts only bounded provider-reported numeric fields. `index_run` (Engine crate `repository.rs`) updates session totals by the difference from the previous encrypted run view in the same transaction; repeated saves do not double-count. GET /sessions/{id}/usage returns a safe numeric summary and latest context projection. Context bytes and provider tokens remain separate, and unreported cost/cache values stay unknown.
Execution-mode changes from the footer supply the current revision; moving from
read-only to write-capable requires explicit browser confirmation. Model-tool
mode changes still require their separate Rust approval gate. Continue creates
a fresh ordinary user turn and never retries a stopped run implicitly.

`crates/modules/chat/host/api/message_admission.rs` pins the run's chat, System, Compaction and
Run status plans and the catalog revision at admission; [api/chat.rs](../../src/api/chat.rs)
re-pins them on a human resume.
[app.rs](../../src/app.rs) and the Engine crate's [runtime/run.rs](../../crates/modules/engine/src/runtime/run.rs) recheck
membership, account tier, roster, grants and credential references at dispatch
and recovery. Models-page role changes reach a running run at its next model call;
revocation can stop a pinned run. Failover never crosses roles. Recovery cannot
invent a plan for an old run that never pinned one; start a new message after
choosing a Text model.
