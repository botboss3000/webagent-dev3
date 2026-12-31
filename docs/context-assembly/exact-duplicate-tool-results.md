---
title: "Exact duplicate tool results"
status: living
summary: "Exact duplicate tool results, a part of Live model-call context"
index: false
covers: crates/context-assembly/**, web/pages/agent/abilities/tool-results.js
---

# Exact duplicate tool results

Part of [Live model-call context](../context-assembly.md).

Every call executes and saves its complete original output. Suppression changes
only model-facing context. Match the same tool, canonical JSON inputs and
host-resolved session/agent/requester/workspace scope, then compare complete
original result text exactly. Object keys are canonicalized for input identity;
result timestamps, array ordering, domain IDs and embedded result metadata are
not normalized. Interaction-row metadata and transport correlation are separate.
The component receives each result's fingerprint and size, never its text, so its request
does not grow with the size of the results (#782); the host holds the texts and checks that a
replaced result and its reference are exactly equal.

Unrelated calls never evict earlier results. Changed results and errors reset
only their matching sequence; errors stay full. The first full result remains
the primary until compaction. Later successful exact repeats become references
only when their serialized replacement is smaller. Recorded call order controls
selection even in parallel batches. Assignments persist across turns, restart and
provider changes. Toggle/allowlist/template edits affect future observations;
previously emitted placeholders stay stable until compaction.

Successful compaction ([compaction.md](../compaction.md)) promotes the latest surviving occurrence in each unchanged
sequence to full. Earlier survivors may reference it forward, but every reference
points directly to a full result in that assembled context. Folded changes/errors
remain reset barriers. The host reconstructs and verifies authorized originals,
expands summary evidence, and pauses if provenance cannot be verified. Recall
returns stored original output; it never moves primaries or rewrites placeholders.
Ordinary preview/envelope limits remain separate; no provider cache-hit, billed
cost or latency improvement is claimed by these correctness tests.

The list of outputs and assignments behind this is kept between runs in a record of its own,
`session_projection:{sid}`, that the chat's session record names by revision and digest, so the
session record does not grow with it. A run save writes both together, only when the list
changed and never an older revision over a newer one. A chat last saved by an earlier release has
the list in its session record until the next change. Undo removes the list, a fork starts
without one, and permanent deletion removes the record. The release that first read this record
(issue #503) is the oldest one to go back to: an undo by older code would leave it.

## Controls and required live prompt

The agent-wide switch **Duplicate tool results** (Abilities page, Tool settings and runtime card;
`web/pages/agent/abilities/tool-results.js`, saved with the page's Save) defaults enabled. Each tool's
Abilities panel independently includes/excludes it through **Suppress identical
results**. Default inclusion is file_read, file_list and file_search; all other
tools default excluded. Inclusion grants no
permission and never skips execution. Lifetime/budget eviction remains separately
preserved (the card's **Lifetime/budget retention** row, off and read-only, shows the
saved values); effective forces that policy off while retaining saved settings.

The switch saves through /api/v3/models/agents/{id}/identity with revision. Tool inclusion
uses /api/v3/agents/{id}/abilities/{ability}/tools/{tool}/result-deduplication with
expected_revision and included. Manager authority, tenant scope, catalog identity
and stale-write rejection remain host checks. Agent tool_result_deduplication
policy and tool_result_deduplication_tools overrides have separate persisted
namespaces. The ability API projects the tool map as tool_result_deduplication.

Config: config/configuration/prompts/tool_result_deduplication/placeholder.md
ships the required value. dedup_template reads the live file at each
model-call boundary; it does not consult
embedded defaults or alternate text. Supported variables are {current_call_id},
{reference_call_id} and {tool}. Empty text, malformed braces, unsupported variables
and templates over 8192 bytes are rejected. Prompt files are bounded to 64 KiB each, edited
in place and need no Rust compilation. Enabled suppression with missing/invalid configuration
pauses before model dispatch. New placeholders capture current validated text;
compaction can use captured assignment configuration when policy is later off.
That captured configuration is not a hardcoded/alternate-template fallback.

## Planner and host connections

| Functions / source | Purpose and boundaries |
| --- | --- |
| context-contracts/tool_results::canonical, key, fingerprint | Canonical input/scope identity and exact-text fingerprints; never normalize result content. |
| validate_template, replacement | Validate required syntax, substitute variables once and compare serialized sizes. |
| context-assembly/tool_results::project; context-contracts/tool_results::validate_plan | Plan and independently validate sequence resets, stable prefixes, bounded state and direct full-result references. |
| context retention: dedup_policy, dedup_included, dedup_template | Resolve fresh host-owned policy, per-tool inclusion and mandatory live text without granting tool authority. |
| dedup_scope, record_dedup_origin | Capture existing call/run identity, scope and original hash before pending state is cleared; native names come from recorded calls. |
| dedup_prepare (production calls `dedup_prepare_bounded`, `crates/modules/engine/src/context/retention.rs`) | Recover authorized journal originals, reject ambiguous/mismatched provenance, order observations, invoke linked/live planner, validate and persist through run fences. |
| dedup_summary_source, dedup_config_fingerprint | Expand original summary evidence and fence changed policy/template/inclusion at model dispatch. |
| pause_dedup | Preserve input; use a restorable component marker only for unavailable context-assembly, otherwise report projection/configuration error. |
| storage/activity::tool_result_origin, tool_result, tool_call_record | Resolve session-scoped immutable output and native call identity; reject ambiguity. |
| history/session storage and Base recall_adapter | Carry projection state between turns, mark compaction/history rebase and recall original output without reference mutation. |

The planner uses tool_results contract version 1, the webagent-context-assembly
library and existing webagent-context-service prepare envelope. Stable builds link
the library; live builds reuse the confined component generation. It adds no
per-ability connection. context-assembly remains context.prepare interface 2,
implementation 0.2.1. Its catalog declares service/implementation/contracts, Cargo
inputs and context-compaction config as build dependencies, no runtime component
dependencies, one concurrent request, 16 MiB framed request/response and 30 seconds.
Configuration, credentials, permissions, scope, encrypted persistence, original
reconstruction, final validation and run authority remain in the host.
