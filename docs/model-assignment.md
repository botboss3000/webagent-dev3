---
status: living
summary: Which model serves each kind of call, backups, pinning, Claude API wire format
---

# Model assignment

Which model serves each kind of model call, its backups, and when a choice is pinned or
changed. Limits and compaction for the chosen model are in
[compaction.md](compaction.md); failure handling in
[recovery-policy.md](recovery-policy.md). Verified against the code on 2026-12-10.
Paths are relative to the checkout; "sel" is `crates/modules/models/src/selection.rs`.

## Roster and appointments

Each agent has a roster (`AgentModels`, sel, stored per owner under
`model_selection:catalog:v1` by `agent_rosters.rs`), edited on the agent's Model page and
published as one draft:

| Key | Meaning |
| --- | --- |
| `entry_ids` | The models the agent may use. |
| `roles` | Appointment per role: `{entry_id}`. |
| `mode_models` | Model per execution mode (ask, plan, auto, custom). |
| `aliases` | Ordered backups per entry: roster entries only, at most 7 (8 candidates with the entry), no duplicates, never itself (`validate_aliases`). |
| `efforts` | Default reasoning effort per entry. A Model Catalog model without one uses the catalog's `effort`, filled in when the plan is pinned (`pin_model_plan`). |
| `compaction` | Per-entry limits and summarizer (`ModelCompaction`; see [compaction.md](compaction.md#model-limits-the-ceiling-replaces-the-window)). |

Roles (`ModelRole`) and the capability each needs:

| Role (UI label) | Capability | Used for |
| --- | --- | --- |
| Standard ("Default") | text | Chat calls when no mode or chat pick applies; stand-in for other roles. |
| Compaction | text | Summaries the running model may not write itself. |
| Admission ("Message admission") | text | Incoming-message review gate; status call on bridges that cannot fork. |
| SessionNaming ("Session naming") | text | Chat titles. |
| Manager | text | Manager runtime and scheduler. |
| Decision ("Critical guard") | decision | Critical tool guard, `decide_with_jev`. |
| Image ("Image generation") | image | Image generation tool. |
| Voice | voice | Voice conversation lane. |
| Dictation | transcription | Reserved; no caller resolves it yet, and dictation runs on the local recognizer. |

Exactly one model is the Default; the Model page makes the first model added the Default.
There is no System, Premium or Vision role any more. When a saved roster loads,
`roles_without_retired` drops `premium` and `vision`, and a saved `system` appointment fills
Session naming, Message admission and Manager where those have none. Role-level
`backup_entry_ids` and `limits` are ignored. The run fields `system_selection_plan` and
`system_failover_state` keep their old names but hold the **Message admission** plan.

## Resolution

- `resolve_role(agent, role)`: the role's own appointment; else the Default, only if the
  Default model has the role's capability; else the error "<role> model required".
- `resolve_roster`: the chosen entry, then its aliases in order. The chosen entry must be
  usable or the call fails; an unusable alias is skipped. Usable (`usable`): in the roster,
  has the capability, connection not revoked, and both entry and connection allow this
  agent. Each candidate carries its default effort, any platform pin, and whether it has
  `vision`.
- Vision: a candidate with the `vision` capability receives sent images directly; others
  get the stored text description.

## Each use

**Chat (main calls).** Precedence: the chat's own composer pick (`resolve_custom`, with that
entry's aliases), then the mode's model (`resolve_mode`), then Default. Pinned when the
message is admitted (`chat/host/api/message_admission.rs`). A session created by the same
admission (direct message, delegation) starts on Default and moves to its mode's model at
its first call. Effort: on the first candidate the chat's effort, on backups the
candidate's default effort; a level the provider file no longer lists falls back to the
provider default.

**Compaction.** Pinned at admission in `compaction_selection_plan` with its own cursor
`compaction_failover_state` (`compaction_plan`, `chat/host/api/chat_controls.rs`); the
Compaction appointment, else Default. Per running model, its row's `summarizer`:
`self_within_cache` (default) lets the running model summarize itself only while its cache
is warm (it made the chat's last call within its cache timeout: row value, else the
provider file's) and it can fork (non-bridge, or a bridge whose harness forks);
`compaction` always uses the Compaction model. The Compaction model also takes: every fold
at the hard limit, every fold when the cache was lost, the provider context-limit
emergency fold, a bridge summary after repeated failed forks, and a self-summary that would
not fit under the ceiling. Effort: the candidate's default, else the provider's. All
candidates failing pauses the run (`COMPACTION_FAILED`, resume retries from the first);
with no usable Compaction model the cache-lost fold is skipped and the running model (the
chat's model for its next call) writes every needed fold. Publish requires a Compaction or
Default text model. A whole-session summary (Compact now with a note) is the running
model's first, then the Compaction model's, in chunks when one call cannot hold it.

**Message admission.** Pinned at admission in `system_selection_plan`: an explicit but
unusable appointment refuses the message (409); otherwise it inherits Default and is left
out when that cannot resolve. Uses: the incoming-message review gate (an enabled gate needs
it to resolve), and the run-status call on bridges that cannot fork (Muse, Antigravity,
Gemini).

**Session naming.** `prompts/session_naming.json` `model_role`: `session_naming` (default)
or `standard`; a retired `system` value means Session naming. Resolved with `resolve_role`.

**Manager.** `resolve_role(Manager)` in the manager runtime and scheduler.

**Critical tool guard.** `resolve_guard`: the Decision appointment and its aliases, or with
none the Default and its aliases. A text-model alias answers as text. Unusable models are
skipped; each plan holds one model (no failover inside a plan). Each model gets
`guard.model_seconds`, all together `guard.total_seconds` (details:
[tool-policy.md](tool-policy.md)). `decide_with_jev` uses `resolve_role(Decision)`.

**Image generation and Voice (media lane).** `lane_run(session, role)`
(`engine/src/runtime/lane.rs`) resolves the role and pins the plan to the session's
execution epoch; each call rechecks the epoch.

## Sources, access and pinning

- Platform entries (`platform:<id>`) come from the published app catalog; every active
  account may use them (`account_catalog.rs`). Bring-your-own entries must be inside the
  account's live tier when pinned ("BYO model outside tier").
- Bridge entries carry `bridge_clients` and `bridge_route`; running a bridge outside its
  sandbox is limited to the link owner's own chat (`owner_chat`).
- `pin_model_plan` (`models/src/runtime.rs`) restores platform pins, checks the role's
  capability and tier, and pins the backup policy into the plan. A backup platform entry
  that no longer pins (removed from the published catalog, or its transport or capability
  changed) is dropped from the plan, as selection drops unusable aliases; only a primary
  that no longer pins fails, with `Model "<name>" is no longer available in the Model
  Catalog`, which message admission returns as its 409 text.
- `authorize_candidate`: ordinary roster edits do not reroute a pinned plan; deleting the
  entry, replacing its credential, revoking its connection or removing the agent's grant
  blocks it.
- Writes to rosters and appointments go through the models API `authority` check (agent
  owners and delegated administrators); others get 403.

## Backups and failover

`FailoverState::failed` (sel): a failure after the response started, an uncertain tool
effect, or a malformed, cancelled, policy-rejected or protocol failure stops. A transient
failure retries the same model up to `same_model_retries`, then moves to the next alias if
the policy allows; quota, credential and unavailable-model failures switch at once when
`switch_on` allows; a context-limit failure never switches (it folds instead). Events are
recorded as `FailoverEvent`s.

Policy: `config/chat/model-backup.json`, with an optional per-agent sparse overlay
(`model_backup`, merged by `backup_policy::effective`; an overlay that no longer validates
is ignored). Defaults: 2 retries, delays 2 s and 8 s, 25% jitter, Retry-After capped at
60 s, 60 s to response start, all `switch_on` flags on, automatic resume after 180 s once.

## Changes during a run

Applied at the next model call (`chat/host/api/chat_controls.rs`):
- a changed backup policy is copied into the chat, admission and compaction plans;
- a new catalog revision re-resolves Message admission and Compaction; a removed
  appointment clears that plan, and a resolution that fails keeps the pinned one;
- a mode change or a composer pick re-resolves the chat plan; the chat's own pick
  outranks mode and role changes;
- every re-pin resets its failover cursor; a run admitted before Compaction had its own
  plan pins one at its next call.

## Claude API wire format

The Claude API provider (`anthropic_api`) calls Anthropic's native Messages endpoint
(`models/src/transport/anthropic.rs`), not its OpenAI-compatible route, which ignores effort
and caching. Each call sends adaptive thinking, the chosen effort as `output_config.effort`
(levels from `config/models/providers/anthropic_api.json`, default `medium`), a cache
breakpoint on the system prompt (caching the tool list and instructions) and automatic
caching of the history, so each step reads the previous one's prefix from cache. Cache reads
and writes are reported as `cached_tokens` / `cache_write_tokens`. Thinking blocks are not
replayed into later calls.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
