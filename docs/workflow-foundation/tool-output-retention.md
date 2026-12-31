---
title: "Tool-output retention"
status: living
summary: "Tool-output retention, a part of V3 workflow and storage decision (Phase 0)"
index: false
covers: config/context/tool-output-retention.json
---

# Tool-output retention

Part of [V3 workflow and storage decision (Phase 0)](../workflow-foundation.md).

Lifetime/budget eviction is preserved and shown read-only as **Lifetime/budget retention** on the Abilities page's Tool settings and runtime card. The host validates saved config/context/tool-output-retention.json and revision-fenced agent overrides, then forces the effective policy off without deleting settings. Its former ledger/promotion/recall implementation is separate from active exact-duplicate suppression.

Exact-duplicate suppression is a model-facing projection with an agent-wide toggle (Abilities → Tool settings and runtime → Duplicate tool results) and per-tool inclusion. Config: config/configuration/prompts/tool_result_deduplication/placeholder.md is required and validated each model boundary without code/default-text fallback. Calls always execute and save original encrypted output. Only later exact successful repeats of tool/canonical inputs/resolved scope may become smaller direct full-result references; unrelated calls never evict originals. Compaction promotes the latest survivor, expands original summary evidence and retains reset barriers. See [context assembly](../context-assembly.md).

RPC routing evidence is encrypted separately in interactions.execution_metadata, using existing session/run/call identities and the original result transaction. Staging stays outside model-facing run.input. Recall reads the original interaction item; payload IDs/timestamps remain part of exact equality. Configuration, permission/scope resolution and persistence remain host authority.

Session creation commits owner-plane session/mode/receipt/event before app-directory finalization. New creation and identical receipt replay both finalize it. Busy retry is bounded; an unresolved saved-session failure is actionable HTTP 503, and conflicting ownership is never rewritten. See [session creation recovery](../session-creation.md) for exact statuses and evidence.

## Retained build task reminders

The protected V3 broker owns reminder metadata in its existing
build-jobs/coordination/items.json task registry. Session storage is not a
second authority. Each task keeps last_activity_at and an optional
leftover_notice; its revision includes task identity, outcome, activity and
operator timing policy. Reviewed revisions persist across restarts.
Completed, cancelled, abandoned or operator-reconciled work withdraws its
reminder. A later unresolved revision can create a new reminder.

A bounded post-process reconciles every minute. Open work becomes eligible
after 24 hours without broker-recorded edits, state changes or Cargo checks;
failed, interrupted, uncertain and stale terminal jobs qualify immediately.
Polling does not reset activity. Disk accounting is advisory, capped at four
two-second inspections per cycle, and cannot authorize cleanup.

The authenticated session notice route projects only tasks with the same user
and session and current Codebase Admin access. Rust checks access again after
broker I/O; the browser discards switched-session responses. Administrator Builds
provides the fallback for operator tasks without a chat session identity.
Review acknowledges an exact revision and preserves source, receipts and
uncertain effects. There is no model wake, automatic retry, chat-history
publication or deletion.
