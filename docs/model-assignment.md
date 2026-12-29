---
status: living
covers: crates/modules/models/src/selection.rs, crates/modules/models/src/catalog_switch.rs, crates/modules/models/src/levels.rs, crates/modules/models/src/agent_rosters.rs, crates/modules/models/src/backup_policy.rs, crates/modules/models/src/health.rs, crates/modules/models/src/transport/anthropic.rs, crates/modules/engine/src/runtime/models.rs
summary: Which model serves each kind of call, backups, pinning, Claude API wire format
---

# Model assignment

Which model serves each kind of model call, its backups, and when a choice is pinned or
changed. Limits and compaction for the chosen model are in
[compaction.md](compaction.md); failure handling in
[recovery-policy.md](recovery-policy.md). Verified against the code on 2026-12-19.
Paths are relative to the checkout; "sel" is `crates/modules/models/src/selection.rs`.

## Roster and appointments

Each agent has a roster (`AgentModels`, sel), edited on the agent's Model page and published as
one draft. `agent_rosters.rs` stores it in the agent's own database under
`agent:<agent id>:model_roster`, sealed with the agent's key. It holds only references: the models
and connections themselves are in the owner's own model database, under `model_selection:catalog:v1`.
A reference to a model the owner no longer has is dropped when the roster is read, so deleting a
model unassigns it from every agent. The roster's parts:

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
| Standard ("Modes default", ★) | text | Chat calls when no mode or chat pick applies; stand-in for Image, Voice and Dictation. |
| SystemDefault ("System default", ⚙) | text | Stand-in for Compaction, Session naming, Run status, Message review's text model, Helper, and the critical tool guard when no decision model is set or none answers. |
| DecisionDefault ("Decision default", ◆) | decision | Optional. Stand-in for the decision jobs: Critical guard, Scout and Message review's decision model. Also asked first by the turn-end flag check (`runtime/turn_flag.rs`), which uses the Run status model when it is unset or gives no sure answer. |
| Compaction | text | Summaries the running model may not write itself. |
| SessionNaming ("Session naming") | text | Chat titles. |
| RunStatus ("Run status") | text | The flag and note a finished run leaves in the session list, and up to three next-prompt suggestions after a completed run (same call). |
| ReviewDecision ("Message review", decision model) | decision | Asked first for the incoming-message review ([manager.md](manager.md#the-decision-model)). May be "None", saved as an empty `entry_id` (`RoleAssignment::is_none`): then only the text model reviews. No other role may be empty. |
| Manager ("Message review", text model) | text | Decides the incoming-message review when the decision model leaves it open, and alone when the message has pictures, which only its models that see images are asked about ([manager.md](manager.md#pictures-and-long-files)). |
| Decision ("Critical guard") | decision | Critical tool guard, `decide_with_jev`. |
| Scout | decision | Picks the parts of a large file, search or log that match a tool call's `focus`. |
| Helper | text | Writes the short Scout summary with line references; also answers Scout's pick for an agent with no Scout model or Decision default. |
| Image ("Image generation") | image | Image generation tool. |
| Voice | voice | Voice conversation lane. |
| Dictation | transcription | Reserved; no caller resolves it yet, and dictation runs on the local recognizer. |

One model holds each default; the first text model added to an empty roster holds the Modes and System defaults
(`default_first_model`). On the Model page the Modes and System defaults are never unchecked,
only moved by marking another model, and a model holding one cannot be removed while another
text model could take it. The Decision default is optional: it is marked only on decision
models and may be unchecked; the Model page marks the first decision model added to a roster with
no other decision model. When one model holds both the Modes and System defaults and the roster has
a cheaper text model (by the provider's published price), the Model page names it as a
possible System default after a save; it never moves the default itself. Publish is refused while either default does not name a text model of
the roster (`ModesDefaultMissing`, `SystemDefaultMissing` in `publish_problems`). The
retired `system` role below is unrelated to the System default. When a saved roster loads,
`roles_without_retired` drops `premium`, `vision`, `admission` (Message admission, a job no call used) and any role name this version does not know (a later version
may have saved it), and a saved `system` appointment fills
Session naming and Manager where those have none. Role-level
`backup_entry_ids` and `limits` are ignored.

An agent's identity read (`GET /models/agents/{id}/identity`, the `get_agent` tool) carries
`models`: the Standard (text) entry and its backups, each as entry id and upstream model, plus
the per-mode text models (`models_view` in `crates/modules/agents/host/api.rs`).

## Models per member level

The agent's `model_levels` document (`PATCH /api/v3/agents/{id}/chat-config/model_levels`, owner only)
holds a sparse record per level below Operator: `entry_ids` (the roster models it may use),
`standard` and `mode_models` (what its chats start on) and `max_effort`. A level with nothing of its
own is as the level above it, and never has more (`crates/modules/models/src/levels.rs`).
The Models page offers Visitor to edit only while the agent takes visitors (docs/web-chat-config.md, "Controls per member level").
In a chat with several people each person has their own saved pick, which serves their own requests only
([shared-conversations.md](shared-conversations.md)).
For a person's own chat, admission, resume, a model change during a run and the model picker resolve
from the roster narrowed to that level: other models are gone, also as backups; without an allowed
default the first allowed text model serves; each model's effort stays within the highest. A saved
pick the level lost stays stored but does not apply. Sub-agent and auditor chats, and the agent's own
jobs (Compaction, Session naming, Run status, guards), keep the whole roster.

## Model facts: limits, effort levels and image input

`crates/modules/models/src/providers.rs` merges three sources for each model, field by field.
Context limit, output maximum and input limit (`max_input`, the largest request when it is
smaller than the context limit, from models.dev `limit.input`): reported, then public, then file;
bridges take their margin off the context and input limits. Effort levels: the file's
own row, then reported, then public, and only for a provider whose file shows effort control.
Image input: reported, then file, then public. Names: the file, then reported, then public.
Measured values (`characters_per_token`, cache timeout): the file.

| Source | Saved as (under `state/model-facts/`) | Written when |
| --- | --- | --- |
| Reported | `reported-<provider>.json` | An API provider's listing, or a ChatGPT account's model catalog, is read by the model picker; a bridge computer polls. Codex, OpenCode and Gemini report context limits, Claude its effort levels; Grok and Antigravity only names. |
| Public | `public.json` | models.dev is read by a picker listing, or on a bridge poll once the copy is 6 hours old. A failed fetch keeps the last copy. |
| Provider file | `config/models/providers/<provider>.json` | By hand; needed only for gaps. |

Only a bridge computer paired on an administrator's or the Model Catalog's link sets facts,
because every agent uses them (`save_facts` in `host/harness_bridge.rs`). A ChatGPT subscription
takes nothing from models.dev and Codex no limits from it (no context, output or input limit): it lists the larger API limits. The
Grok and Antigravity bridges pass text only, so the public catalog never adds image input there.

## Resolution

- `resolve_role(agent, role)`: the role's own appointment; else the first of
  `ModelRole::defaults` whose model has the role's capability; else the error "<role> model
  required". System slots (Compaction, Session naming, Run status, Message review's text model) try the
  System default, then the Modes default (an agent saved before the System default existed);
  Helper tries the System default, then the Modes default; Decision, Scout and ReviewDecision try the Decision
  default; Image, Voice and Dictation try the Modes default; the defaults have no stand-in,
  so a mode with no model of its own and no Modes default refuses to start.
- `resolve_roster`: the chosen entry, then its backups in `backup_order` (sel): first the
  entry's Model Catalog backups (`platform_catalog::Entry.backups`, read from the agent's
  platform pin), each followed by its own catalog backups, then the agent's aliases for the
  entry, each again followed by its catalog backups. A model already listed is skipped and
  the list stops at `MAX_CANDIDATES` (8). The chosen entry must be
  usable or the call fails; an unusable backup is skipped. Catalog backups are set per
  catalog model on the Model Catalog page (at most 8, other catalog models only, never
  itself, no duplicates) and are adopted with the model when an agent adds it, where the
  owner may use them. Usable (`usable`): in the roster,
  has the capability, connection not revoked, and both entry and connection allow this
  agent. Each candidate carries its default effort, any platform pin, and whether it has
  `vision`.
- Usage-limit auto-resume is per model: `auto_resume_on_usage_reset` on the catalog entry
  (copied into the adopted entry) or the owner's own entry, bridge models only, carried on
  each candidate; `failure.rs` reads the failing candidate's value (see
  [context-assembly.md](context-assembly.md#bridge-harnesses-claude-opencode-muse)).
- Vision: a candidate with the `vision` capability receives sent images directly; others
  get the stored text description.

## Each use

**Chat (main calls).** Precedence: the chat's own composer pick (`resolve_custom`, with that
entry's aliases), then the mode's model (`resolve_mode`), then the Modes default. Pinned when the
message is admitted (`chat/host/api/message_admission.rs`). A session created by the same
admission (direct message, delegation) starts on the Modes default and moves to its mode's model at
its first call. Effort: on the first candidate the chat's effort, on backups the
candidate's default effort; a level the provider file no longer lists falls back to the
provider default.

**Compaction.** Pinned at admission in `compaction_selection_plan` with its own cursor
`compaction_failover_state` (`role_plan`, `chat/host/api/chat_controls.rs`); the
Compaction appointment, else the System default, else the Modes default. Per running model, its row's `summarizer`:
`self_within_cache` (default) lets the running model summarize itself only while its cache
is warm (it made the chat's last call within its cache timeout: row value, else the
provider file's) and it can fork (non-bridge, or a bridge whose harness forks);
`compaction` always uses the Compaction model. The Compaction model also takes: a fold at
the hard limit when the running model may not write it, is past its own limit, could not
start its fork or failed its last own summary, every fold when the cache was lost, the provider context-limit
emergency fold, a bridge summary after repeated failed forks, and a self-summary that would
not fit under the ceiling. Effort: the candidate's default, else the provider's. All
candidates failing pauses the run (`COMPACTION_FAILED`, resume retries from the first);
with no usable Compaction model the cache-lost fold is skipped and the running model (the
chat's model for its next call) writes every needed fold. Publish requires a Compaction or
default text model. A whole-session summary (Compact now with a note) is the running
model's first, then the Compaction model's, in chunks when one call cannot hold it.

**Run status.** Pinned at admission in `run_status_selection_plan` with its own cursor
`run_status_failover_state` (`role_plan`, `chat/host/api/chat_controls.rs`); the Run status
appointment, else the System default, else the Modes default, left out when none resolves.
One short call per finished run writes its flag and note
([context-assembly.md](context-assembly.md#run-status-flag-and-note-stays-out-of-context)); a
failed call takes same-model retries, then the entry's backups, without pausing the run, and
with no plan the fallback flag applies.

**Session naming.** `prompts/session_naming.json` `model_role`: `session_naming` (default)
or `standard`; a retired `system` value means Session naming. Resolved with `resolve_role`.

**Message review.** `resolve_role(ReviewDecision)`, then `resolve_role(Manager)`, in the manager
runtime and scheduler, for the incoming-message review; enabling review (`agents/host/api.rs`) requires the
text model (`Manager`) to resolve and pin.

**Critical tool guard.** `resolve_guard`: the Decision appointment (else the Decision default)
and its aliases, then the System default (else the Modes default) and its aliases. The later ones are
asked only when no earlier one answered: an answer, also "unclear", is final. A text-model alias answers as text. Unusable models are
skipped; each plan holds one model (no failover inside a plan). Each model gets
`guard.model_seconds`, all together `guard.total_seconds` (details:
[tool-policy.md](tool-policy.md)). `decide_with_jev` uses `resolve_role(Decision)`.

**Scout.** `engine/src/runtime/scout.rs` reads the agent's catalog once per call.
`resolve_role(Scout)` (one model, pinned) answers the pick and, for a long plain-text pick, a
second question over its pieces; when it does not resolve, `resolve_role(Helper)` answers the same
question in one line (`scout.text_fallback`), and `resolve_role(Helper)` serves the Helper read.
Both resolved models are part of Scout's pick memory key, so a model change takes effect at once
([scout.md](scout.md)).

**Image generation and Voice (media lane).** `lane_run(session, role)`
(`engine/src/runtime/lane.rs`) resolves the role and pins the plan to the session's
execution epoch; each call rechecks the epoch. A failed call follows that plan's backup
policy like a chat run (same-model retries after the standard delays, then the role's
Models-page backups) on a cursor local to the call (`lane_answer_gated`); a timeout is not
retried. Session naming does the same on its own pinned plan; only blank titles use its
`attempts_per_job` and `retry_delay_ms`.

## Sources, access and pinning

- Platform entries (`platform:<id>`) come from the published app catalog. An agent may use them
  while its owner's plan includes catalog models; see
  [The owner's catalog switch](#the-owners-catalog-switch). Bring-your-own entries must be inside the
  account's live tier when pinned ("BYO model outside tier").
- Bridge entries carry `bridge_clients` and `bridge_route`; running a bridge outside its
  sandbox is limited to the link owner's own chat (`owner_chat`).
- `pin_model_plan` (`models/src/runtime.rs`) is the shared picker: it first drops every
  candidate whose model is inactive in the shared health record ([model-health.md](model-health.md)),
  keeping the ladder order; when every candidate is inactive the ladder stays as resolved so
  the run takes the normal retry and Resume path. Then it restores platform pins, checks the
  role's capability and tier, and pins the backup policy into the plan. Every caller of a new
  model call uses it (chat, compaction, run status, message review, Scout, the critical guard,
  media lanes, session naming), so an inactive model is skipped everywhere. A catalog entry
  refused by the owner's catalog switch is not model health: it shows inactive with the reason
  `catalog credit used up`, starts no probe and writes no health record. A run already on
  a backup keeps its pinned plan until it ends. A backup platform entry
  that no longer pins (removed from the published catalog, or its transport or capability
  changed) is dropped from the plan, as selection drops unusable aliases; only a primary
  that no longer pins fails, with `Model "<name>" is no longer available in the Model
  Catalog`, which message admission returns as its 409 text.
- A catalog model's key also carries who pays for its calls (the agent's owner; on the
  built-in Designer the person it works for, [billing.md](billing.md#who-pays)), the agent, who asked,
  the model and what the call is for (`catalog_call`, never sent to a provider). Every such call is
  recorded from it ([model-usage.md](model-usage.md#one-record-per-model-catalog-call)); a key of an
  own or Local model carries nothing. A new kind of call whose role does not say what it is for sets
  `call_kind` on its temporary run.
- `authorize_candidate`: ordinary roster edits do not reroute a pinned plan; deleting the
  entry, replacing its credential, revoking its connection or removing the agent's grant
  blocks it.
- Writes to rosters and appointments go through the models API `authority` check (agent
  owners and delegated administrators); others get 403.

## The owner's catalog switch

Whether an agent may use catalog models is its **owner's** property, whoever chats (on the built-in
Designer, that of the person it works for): `LiveAccess::owner_catalog`, always allowed for an
administrator, else the administrator's own setting for the account (`catalog_models`), else, once
billing is connected, billing's switch, else the tier's `owner_limits.catalog_models`
(`config/access/policy.json`; Free: false). The full order, the pause while billing makes no progress
and who pays are in [billing.md](billing.md). `catalog_switch.rs` asks it and holds the texts.

- **Covered:** every platform entry except the self-hosted ones (`Transport::Local`). The owner's
  own connected models are never covered, except on the built-in Designer once billing charges:
  there they are refused to everyone who is not an administrator, wherever a plan holds them.
- **Asked at every new model call,** where its credential is read: `Runtime::tokens_for` (replies,
  summaries, run status, naming, guards, Scout, Helper, Manager, images, voice) and
  `platform_dispatch_tokens` (`decide_with_jev`). Never where a run's right to go on is checked
  (`run_candidate`): tools of an answer already received still run, approval cards can still be
  answered and runs still recover. An answer that arrives after the switch went off is used.
  Changing the switch alone does not raise the account's access revision, for the same reason.
- **Picking models** (`pin_model_plan`): refused models are left out of the pinned plan, so the next
  allowed backup answers. With none left the plan's `stand_ins` do (`selection.rs`): the job's own
  appointment, its defaults, then any other own or self-hosted model on the agent's list that can
  do the job, so a model the owner just connected answers before it is appointed, also in a chat
  that had picked a catalog model and for its compactions. An own model without a saved key or
  finished sign-in is passed over. The saved order and the chat's pick are not changed.
  With none left a message is refused before it is saved or replaces a stopped run of its chat,
  which stays ready to resume.
- **Effort:** in a chat that picked the refused model, a stand-in uses its own default effort, not
  the one chosen for that model. In a chat on "Mode default" the chosen effort belongs to the mode
  and stays, as when the owner changes the mode's model; the composer shows it with the stand-in.
- **`decide_with_jev`** asks only the appointed Decision model, never a backup or stand-in: while the
  switch refuses that model the tool returns the refusal, also with an own TypeSafe model on the
  agent's list. The owner appoints that one to use it.
- **Automations:** a due time whose message is refused this way ends with the neutral sentence, shown as the
  automation's last error until a later one starts, and is not tried again. The automation keeps its
  later times and Run now; a one-time automation has none and is paused, and Resume runs it.
  When the switch refuses the run after it started, the run waits as below: the automation shows no
  error, and its later times wait until that run goes on or is cancelled.
- **Background notices** (sub-agents, builds, background calls, answers to requests) are stored in
  the chat with the second text below as their reason and start no run; the agent reads them in its
  next run. While the chat has an unfinished run they wait, not shown yet, until the agent has a
  model again or that run ends (docs/session-messaging.md).
- **Runs paused at a daily limit** are not tried again every hour: the first refused automatic
  Resume makes them wait for the switch like the runs below.
- **During a run** (`catalog_stop` in `failure.rs`): the run moves to the next own model of its plan.
  An own model refused on the built-in Designer gives way to the next catalog entry instead.
  With none it waits ("A run that waits" below), and so does a refused summary: when every call of it
  that failed was refused, whatever its earlier blocks answered. No retry is used up
  and no provider fault is reported. Resume picks the models again. A run that waits while tools of a
  received answer are left resumes on the plan it had, runs them, and is refused only at its next
  model call.
- **Guard:** a refused model gives way to the guard's next one (its backups, then the default text
  model), then to the models the run answers with. With none, the call waits for the person's
  approval, and its card says no model is available for the safety check.
- **Offering and saving:** the composer's model list, a new agent's first model and adoption leave
  out or refuse catalog models. A saved roster keeps the ones it has but takes no new ones. These
  choices ask only whether the plan and balance include catalog models, not whether billing is away
  right now, so a pause takes no model from an agent.

### A run that waits

A run left without a model is `paused` and continues by itself once its payer's catalog models may
run again (`crates/modules/engine/src/balance_wait.rs`):

- **The mark** `run.balance_wait` holds the wait's number, when it began, the reason and whether the
  person it runs for pays. The number never repeats within a run. The same wait is a row in
  `balance_waits` (`app.db`: run, chat owner, payer, agent, number, time), written before the run is
  saved. Both hold ids, never text.
- **The pass** runs with the API's minute jobs (`resume_waiting_runs` in `src/access_jobs.rs`). It asks
  the switch once for each payer with waiting runs, then continues their oldest runs in turns, at
  most 100 in one pass, through the ordinary Resume with the request id `balance-resume-<number>`.
  That id is refused unless the run still waits under this number, so a run continues once, also after
  a crash between the Resume and the removal of its row.
- **As whom:** the person the run is for, a guest or someone in a shared chat too. Whoever may no
  longer use the agent or the chat is not continued.
- **24 hours.** After that the row is removed and only a person continues the run, with Resume.
- **It does not wait** when no balance helps (`AdminsOnly`: on the Designer, a model its owner connected
  while catalog models are allowed), while a tool's effect is uncertain, or as one tool call of an
  outside agent: it stops. A hidden Designer run ends as failed.
- **Until then:** Stop in the chat's notice, a typed stop, Stop everything and the end of a parent run
  cancel it. A message that the switch, a message limit or the daily calls refuse leaves it waiting;
  one that is accepted replaces it.
- A Resume that is refused leaves it waiting under the same number; the pass tries again after 5 minutes.

### Texts

`catalog_switch::text` holds every sentence. **Only the person who pays reads why**: the agent's owner,
or on the Designer the person using it. Everybody else, agent administrators included, reads "This
agent can't reply right now. Please try again later."

| Reason | The payer reads |
| --- | --- |
| `NotIncluded` | Catalog models aren't included in your plan. Connect your own model on the agent's Model page. |
| `BillingAway` | Catalog models are temporarily unavailable, then: This chat continues by itself. / Press Resume to try again. (after 24 hours) / Please try again later. (a refused message) |
| `UsedUp`, `NoBalance` | That the usage and credit are used up, or that catalog models need Plus or credit. It offers credit only while it is for sale to this person and their buying is not paused (`can_buy`) |
| `AdminsOnly` | This model isn't available for your account. Choose another model. |

- `NoBalance`, `UsedUp`, `BillingAway` and the button need billing connected and charging
  ([billing.md](billing.md)). Without it every refusal is `NotIncluded`.
- A run, its notice row, the chat list and every error or log line hold the neutral sentence, since
  everyone in a chat reads them. The payer's sentence is made when they read the chat
  (`refusals` in `crates/modules/chat/host/api/sessions.rs`, `shared_projection::runs_with`), so it changes by itself
  after 24 hours. Outside the chat it is always the neutral one, also when the payer asks: an outside
  agent's answer, a tool result and an automation's last error (`catalog_switch::neutral`). Their notice then also carries `add_credit` when the sentence offers credit.
- `add_credit` shows **Add credit** beside Resume, and beside a refused message, whose text goes back
  into the box. It opens `/app?tab=account`. An embedded chat never shows it. While a run waits, its
  notice carries `waits` for everyone and leaves out "write a new message", which would replace the
  run. With `can_stop` (the chat's owner and whoever asked for the run) it offers **Stop**.
- The administrator detail says only that the payer's plan or balance does not allow catalog models.

## Backups and failover

`FailoverState::failed` (sel): a failure after the response started, an uncertain tool
effect, or a malformed, cancelled, policy-rejected or protocol failure stops. A transient
failure retries the same model up to `same_model_retries`, then moves to the next alias if
the policy allows; quota, credential and unavailable-model failures switch at once when
`switch_on` allows; a context-limit failure never switches (it folds instead). Events are
recorded as `FailoverEvent`s.

Policy: `config/chat/model-backup.json`, with an optional per-agent sparse overlay
(`model_backup`, merged by `backup_policy::effective`; an overlay that no longer validates
is ignored), then the caller's capability level `runtime.model_backup` (agent abilities page
→ Runtime; `runtime::backup_policy_for`). Each retry delay is at most 120 s. Defaults: 2 retries, delays 2 s and 8 s, 25% jitter, Retry-After capped at
60 s, 60 s to response start, all `switch_on` flags on, automatic resume after 180 s once.

A bridge model whose client is offline has its own resume schedule, because nothing was sent and a
client that comes back should get the run quickly. When no backup is left, the run resumes after
30 s, 2 min and 5 min (`offline_resume_delays_seconds`: 1–8 waits of 1–3600 s, the last one
repeats), at most `offline_resume_attempts` times per run (3; 0–8). The jitter applies, Retry-After
does not. After that the automatic resume above still applies. A hidden Chat designer chat never
waits for an offline client. The whole recovery order is in [recovery-policy.md](recovery-policy.md).

## Changes during a run

Applied at the next model call (`chat/host/api/chat_controls.rs`):
- a changed backup policy is copied into the chat, compaction and run status plans;
- a new catalog revision re-resolves Compaction and Run status; a
  removed appointment falls back to the defaults (no plan when none resolves), and an
  appointment that cannot be resolved keeps the pinned plan;
- a mode change or a composer pick re-resolves the chat plan; the chat's own pick
  outranks mode and role changes;
- every re-pin resets its failover cursor; a run admitted before Compaction or Run status had
  its own plan pins one at its next call.

## Claude API wire format

The Claude API provider (`anthropic_api`) calls Anthropic's native Messages endpoint
(`models/src/transport/anthropic.rs`), not its OpenAI-compatible route, which ignores effort
and caching. Each call sends adaptive thinking, the chosen effort as `output_config.effort`
(levels from `config/models/providers/anthropic_api.json`, default `medium`), a cache
breakpoint on the system prompt (caching the tool list and instructions), and an explicit
breakpoint on the last block of the shared history, just before the per-step message that
is not saved between calls, so each step reads the previous one's prefix from cache. Cache
reads and writes are reported as `cached_tokens` / `cache_write_tokens`. Thinking blocks are
not replayed into later calls.

## Where the code is

- `crates/modules/models/src/selection.rs`: `ModelRole`, `resolve_role`, `resolve_roster`, `resolve_mode`, `resolve_custom`, `resolve_guard`, `backup_order`, `authorize_candidate`, `FailoverState`
- `crates/modules/models/src/agent_rosters.rs`: `PARTITION_KEY`, `roster_key`
- `crates/modules/models/src/levels.rs`: `allowed`, `Allowed::narrow`
- `crates/modules/models/src/model_draft.rs`: `default_first_model`; `crates/modules/models/src/compaction.rs`: `publish_problems`
- `crates/modules/models/src/providers.rs`: `merged`; `crates/modules/models/src/facts.rs`: `save_reported`, `save_public`
- `crates/modules/models/src/runtime.rs`: `pin_model_plan`, `backup_policy_for`
- `crates/modules/models/src/catalog_switch.rs`: `CatalogBlocked`, `covers`, `Candidate::catalog_model`
- `crates/modules/models/src/backup_policy.rs`: `BackupPolicy`
- `crates/modules/models/host/harness_bridge.rs`: `save_facts`
- `crates/modules/models/src/transport/anthropic.rs`: the Claude API request
- `crates/modules/engine/src/runtime/models.rs`: `ModelServices`; `crates/modules/engine/src/runtime/lane.rs`: `lane_run`, `lane_answer_gated`
- `crates/modules/chat/host/api/message_admission.rs`: `resume_model_plans`; `crates/modules/chat/host/api/chat_controls.rs`: `role_plan`, `refresh_role_plans`, `apply_chat_model_preference`

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
