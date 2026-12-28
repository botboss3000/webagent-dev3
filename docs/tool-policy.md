---
status: living
covers: crates/modules/engine/src/runtime/policy.rs, crates/modules/engine/src/runtime/critical_guard.rs, crates/modules/engine/src/tools/money_guard.rs, crates/modules/actions/src/**, crates/modules/storage/src/tool_use.rs, crates/modules/chat/host/api/tool_use_totals.rs, crates/modules/access/src/authority.rs
summary: Tool decisions, saved approvals, gates, history retention, tool guidance layers (intended design)
---

# Tool policy: how a tool call is decided

One place for the whole path a tool call takes, from the model's tool list to execution.
Field formats live in [drop-in-abilities.md](drop-in-abilities.md) (`<tool>.tool.json` and
ability manifests); how the tool list reaches the model is in
[context-assembly.md](context-assembly.md).

## 1. Is the tool in the model's list?

The tool definitions sent with a call are every installed tool of an ability that is not
Off, minus tools switched Off, abilities removed from the session and tools whose permission
for the caller is Off (`crates/modules/engine/src/runtime/run.rs`, schema gating;
`crates/modules/abilities/src/catalog.rs` `tool_gates`). Only a direct change alters it:
a user turning an ability or tool Off or on, removing an ability from the session, a
permission change, an administrator installing, enabling or disabling an optional package,
or a release or live edit that changes a tool definition.

- An ability's discoverable (`on_request`) or visible (`loaded`) mode decides only whether
  its skills are in the instructions, never whether its tools are listed.
- Optional packages (Automation, outbound notifications, MCP, Optimization) count while
  installed and enabled, whatever their health; the catalog's host interface has no health
  input. A call made while a package is unhealthy fails at execution (step 5).
- In a run somebody other than the chat's owner asked for, the tools that reach what is the owner's are left
  out before any other rule, and a call to one is refused without a question
  ([shared-conversations.md](shared-conversations.md), "Tools that are not for joined people").
  For staff in somebody else's chat the tools that change the agent (`AGENT_CHANGE_TOOLS`) are left out the same way.

## 2. May this caller use it?

`live_tool_decision` (`crates/modules/engine/src/runtime/policy.rs`) resolves Allow, Ask
or Off from the caller and the agent: Administrator tools serve only administrator
accounts; `owner_tier` and `role_access` limit who may ever have the tool; the capability
level's saved permission applies, else the tool's `default_policy` for the role, then the
next role down, then the effect (a read allows, a write asks). Core tools skip ability and
tier gating but keep their own policy. An ability is offered only when it is available on
the capability level: a saved `ability_exposure` choice, else the manifest `default_policy`
for the level's role, off when none is declared, and capped by the levels above; Base is
always loaded. When an ability is unavailable its tools and skills are omitted. A tool
switched Off is refused as if it did not exist.

Off has two sources. A permission of `off` (from `owner_tier`, `role_access`, a role default
or a level) means the agent never has the tool. An owner switching a tool Off on the
Abilities page saves its availability (`tool_modes` or a level's `tool_exposure`) as `off`
instead, so the permission it keeps (Allow or Require approval) is inactive configuration
that applies once the tool is turned back on. `deny` is read as the older name of the `off`
permission; elsewhere "deny" means a person refusing a request (an approval decision).

**Staff in somebody else's chat.** In a run that staff of the agent asked for in a chat they joined, a tool that changes something (its
definition is no read, or `critical: true`; one without a definition counts as changing) becomes Ask where it would be Allow, and the
chat's owner decides. Tools that write only what the chat shows (`CHAT_ONLY_TOOLS`: `task_list_write`, `offer_choices`, `set_app_view`)
keep their permission. This is `LiveAccess::staff_in_chat` (`crates/modules/access/src/authority.rs`), set by the chat's `live_access`
and also when it cannot be told whose chat a call belongs to; it only narrows. The approval covers that call and nothing an automation
does later ([shared-conversations.md](shared-conversations.md), "What staff may do in somebody else's chat").

## 3. Execution mode and arguments

The session's execution mode adjusts the decision (`for_execution_mode`): Auto runs calls
that would ask (so does a hidden Chat designer session in any mode, docs/designer-agent.md),
Plan keeps changes back and requires the agreed plan to leave it. Denied
calls and invalid arguments return a result to the model without running. Arguments are
checked against the tool's `parameters` (`crates/modules/engine/src/tools/arguments.rs`).
A rejection names the argument and the rule it broke, then adds the tool's `hints` text for
that argument and for the call's `action` value, then its tool-wide `usage_hint` (section 9).
Its first clause reads `<tool> <problem>` with the argument unquoted and no colon (for example
`build_work argument summary is longer than 200`), so the issue tracker's `cause_key`, which
keeps the text up to its first `: ` or `. ` and masks quoted words, groups detected
occurrences by the argument and rule rather than by the tool name.

**Saved approvals** ("Remember this approval"; rules in
`crates/modules/access/src/saved_approvals.rs`, which are pure and tested on both sides).

- *Offer.* When the policy asks about a call in Ask or a custom mode, the engine
  (`Runtime::saved_approval`, for single calls in `run.rs` and parallel batches in
  `batch.rs`) puts a `remember` offer on the waiting call, and its card shows a "Remember this
  approval" checkbox with two pickers: Match (these values / any values) and Where (this
  chat / this agent, all my chats). Approve with `remember` (chat module `tool_approval.rs`)
  writes the entry in the same commit as the decision.
- *Use.* Before asking, the engine looks in the chat owner's `saved_approvals:{agent_id}`
  document (user plane, one per agent, at most 64 entries, integer revision). A current
  entry marks the call approved and adds an `approval:` activity row ("Approved by saved
  approval"), which context assembly skips. An entry is current when it has the same owner
  and tool; the same chat, or any chat with the agent when `saved_approvals.agent_wide`
  allows; and an unchanged permission fingerprint (`LiveAccess::tool_permission_fingerprint`
  over the tool's tier, agent, capability-level and owning-ability permissions). For "these
  values", every short argument (up to 1000 characters) must also be equal, and only
  arguments left free when it was saved may differ. A messaging approval leaves `text` and
  `title` free (`MESSAGE_ARGS`), so it fixes the destination and delivery, not the words.
- *Never.* Saved approvals are never offered or used in Plan mode, for critical tools,
  `set_execution_mode`, agent messaging in a run an agent message started, another user's
  credential, another person's run, any run while other people are in the chat
  ([shared-conversations.md](shared-conversations.md)), or a Browser Control call while the chat's browser is
  unknown. A Browser Control approval counts only in the browser it was given for: an own-browser
  entry records `browser: own` and an `own:` fingerprint, an entry without it is a server entry, and a
  call decided for one browser (recorded when it is first decided, Auto calls too) never runs in the other, nor
  while the chat's browser is unknown, when it is refused with nothing done
  ([roadmap/browser-control-merge.md](roadmap/browser-control-merge.md)). Repeat,
  separate-action and guard confirmations still ask, but may offer Remember. An Off permission is never
  changed.
- *Lapse.* When the tool's permission inputs change, the fingerprint differs: the entry is
  ignored (fail closed) and kept, shown as lapsed.
- *Review.* The agent's Permissions & Actions page
  (`/app?tab=agents&agent=<id>&agentView=permissions-actions`; handlers in the chat module's
  `saved_approvals_page.rs`) shows only the caller's own entries, administrators included.
  `GET /agents/{id}/saved-approvals` lists them with `lapsed`. `POST
  /agents/{id}/saved-approvals/{entry}` with `expected_revision` and `action` `revoke`,
  `change` (`match`, `reach`) or `reapprove` (records the fingerprint now) changes one entry.
  "These values" cannot be restored on an entry saved with any values. The page also holds
  the action ledger list.
- *Switches.* `config/access/policy.json` `saved_approvals.enabled` (off: no offer, every
  entry ignored but kept) and `saved_approvals.agent_wide` (off: no "this agent" choice, and
  agent-wide entries are ignored).
- *Old routes.* `remember_messaging_route` is still accepted but no longer offered. Existing
  messaging routes stay delivery checks for queued messages and are not converted.

**Tool-use counters** (`crates/modules/storage/src/tool_use.rs`). Each user's store keeps a
lifetime row per agent and tool (`tool_use`: the counters in `TOOL_USE_COUNTERS`, last used) and
a row per day, agent and tool for the last 30 days (`tool_use_days`). A run counts in its own
record (`_tool_use`): its model-issued calls, once per model turn (`count_model_calls` in
`repository.rs`); approvals it asked for; calls a saved approval let through
(`runtime::policy::count_tool_use`); and the repeat guard's events (section 5): `repeat_held`,
`repeat_low` (a low-risk repeat ran), `repeat_asked`, `repeat_approved`, and from the denial
path `repeat_declined` or `repeat_expired` (`count_declined` in `tools/retry_guard.rs`; any other
denial counts nothing). The save that first ends the run adds them to both rows and drops
day rows older than 30 days (`add_run`), inside the run-end transaction. There is no
statement per call or per model call, and a crashed run's counts are lost. Older stores get
the repeat columns added with zeros when they open.

`GET /agents/{id}/tool-use` returns the caller's own lifetime rows, each with `repeats`
(`held`, `low`, `asked`, `approved`, `declined`, `expired`), for the page's Tool use section
and the Abilities page's Advanced policies. For an administrator it also returns `all_users`:
per window (`"7"`, `"30"`: the whole UTC days before today; today is left out) and tool, every
user's counters summed plus `people`, the number of accounts, and `updated_at`, when the last
pass finished. Those come from `tool_use_people` in the application database, which the API
fills hourly (`crates/modules/chat/host/api/tool_use_totals.rs`): it copies the day rows of each
account whose database changed since its last pass (`changed_user_ids`), so the read never
opens an account's database. The wait counts from the last recorded pass, not from the API's
start, so frequent releases do not hold it back: a due pass runs 5 minutes after a start. An
account that cannot be read is logged and tried again at the next pass; the pass still records
its finish, with the number of such accounts (`failed_accounts`), so one damaged account does
not freeze the totals.
Privacy (`totals` and `shown` in `tool_use.rs`): a total shows only when the accounts in it
other than the viewer's are none or at least three, so the viewer cannot subtract their own
counts and see one or two other people's. The 7-day total is also hidden when one or two other
accounts used the tool in the 30-day window's earlier days, which the difference of the two
totals would show. Remaining limit: an administrator who compares the totals day by day can
see one day's change; the counts carry no names, chats or arguments.

### When a settings or access change takes effect (decided 2026-12-11)

- **Next step or call, never mid-call.** Policy, guidance, tool lists and the model are read
  again at every model call, and every tool call is decided against the live settings and the
  caller's live access just before it runs (`foreground_authorized`). A call already running
  finishes under the settings it started with.
- **Waiting approvals stay open.** No settings change (ability visibility, ability settings,
  tool modes, permissions, caller rules, capability levels) stops a run or cancels a waiting
  card. When the user approves, the call takes the current settings revisions and dispatch
  decides it against the current settings: a call that is no longer allowed is refused with
  "Not run: the agent's settings or this user's access changed after the call was requested,
  and the call is no longer allowed under the current ones". Approving one card (for example
  `save_site`) therefore never cancels another chat's card.
- **Exception: owner authorization** (credential ownership, `pending.authorization`) is still
  cancelled when the policy or mode changes before it is given.
- **Access removed** (membership, tier order, page access, leaving an agent): queued and
  waiting work stops at once; a running run finishes the call it is in, then its next model
  call stops it ("Access changed; run stopped") or its next tool call is refused. The user's
  session resources (browser, host jobs, terminals) still close at once, since they carry the
  user's own sign-in.
- **Connection or credential changes** (repository, MCP, bridge connections) stop the agent's
  running work at once (`stop_agent_runs`), since the call in flight may be using them.

## 4. The task gate

Before a tool call the gate covers runs, the session task list accounts for every user
request: the gate files unfiled ones itself and never refuses the call
(`Engine::task_gate` in `run.rs`, also on the parallel batch path in `batch.rs`; rules in
`crates/modules/chat/src/task_list.rs` `gate`). Keeping the list costs the agent no
model call of its own.

- `task` in `<tool>.tool.json` is `required` or `exempt`. Absent: a core tool is exempt,
  otherwise a write is required and a read exempt. Coordination and housekeeping tools
  (asking the user, messaging sessions, Main Notes, the agent's own prompt and skills, model
  switching, opening a terminal, presenting a sandbox) are marked exempt.
- Every user request gets a session label `u1`, `u2`, ... when its message is stored: typed
  messages, messages sent while the agent works, other participants' and other sessions'
  messages, and an automation's trigger. Approvals, background notices and the agent's own
  messages are not requests. Labels live in `base_tasks:{sid}:labels`, apart from the list,
  so a new message never makes the agent's list write stale.
- A request is accounted for when a section or step cites it (`requests`) or it is set
  aside with a reason (`set_aside`). When a run publishes its final reply, requests still
  unfiled were answered without tool work and are set aside (`settle`), silently, and
  open sections with no unfinished step close as done with the reply's start as summary
  (not while the run's own background work continues).
- The gate cites unfiled requests on the newest open section, or opens a section titled
  from the first one when none is open; no step needs to be in progress. The call runs and
  the agent receives the filing as a `task_list_read` row on its next call, and may move a
  request to another or a new section in a later write. One filing cites at most 16
  requests; older unfiled ones are set aside.
- A `task_list_write` in the same model step counts as made, whichever order the calls run
  in, so a step can file its work and make its change in parallel; a write the rules would
  refuse, or one citing an unknown request, counts as not made. Only writes that have not run
  yet count (a serial step's calls before the current one, and a parallel batch's `done`
  items, have run). A filing into a section such a write is about to open waits: the next
  covered call files the request there. A filing that does not fit the stored list is judged
  on that list alone; one the rules still refuse is logged and skipped. Filing never fails or
  pauses a run.
- What it covers is the agent's Task Progress setting `task_gate`: `all_tools` (the
  default: every tool call except core tools, the task list, skill, time and mode basics,
  whatever `task` says; a newest request set aside as needing no tools is cited when it
  gets tool calls), `changes` (only tools whose `task` is required) or `off` (no filing
  before calls; the turn end still sets unfiled requests aside).
- Plan mode is independent: approving a plan still seeds its section.
- Steps are not checked before a call; the turn-end check reminds an agent whose reply would
  leave task work undone (docs/task-progress.md).

## 5. Messaging, the action ledger and the repeat guard

Private messaging tools pass their own destination and authority preflight. Tools with
`duplicate_protection` or `critical` go through the action ledger
(`app.actions.preflight`), which refuses a repeat inside its window or records the call.
Their published schema also offers the ledger's optional `_action` metadata (a stable
intended-action `id`); the tool's own argument check sets `_action` aside for these tools
(`arguments::for_schema`) and the ledger validates and strips it, while any other unknown
argument is still refused.
A tool runs with the call's arguments minus the runtime's own fields (`_execution_mode`,
`_repeat_of`, `_repeat_reason`, `_action`), and its permission recheck compares them with the
saved call minus the same fields (`dispatched_arguments`, `runtime/actions.rs`); any other
difference is refused. A permission refusal by a tool's first recheck, before it did anything,
returns `no_effect: true` and settles the action as failed, so it may be retried with the same
`_action.id`. A refusal by a later recheck, a stop, a lost run lease and a worker request that
failed inside the tool stay an unknown outcome.
`mcp_call_tool` (`connections::model_call`, `mcp_bridge::response`) settles as follows:
- `status: denied`, so settled as failed: the MCP plugin is unavailable, or the host's own checks
  refuse before a request is built (connection unavailable, disabled or changed, tool not
  permitted, arguments not an object, credential missing, connection revoked meanwhile).
- `no_effect: true`, so settled as failed: the package answers with an error it marks as not
  sent (`uncertain: false`; it sets this until just before `tools/call`).
- Unknown outcome, still reported as an uncertain action: every error raised inside
  `bridge::call` (plugin not initialized, package unavailable or changed, request too large,
  cancellation, timeout, a broken socket), even when some of them happen before sending; a
  package error without `uncertain: false`; and a remote tool's own error reply (`isError`). That
  last one shows its reason (scrubbed of the bearer, cut to 1000 characters), because the server
  may have changed something first, and it is not filed as a detected issue (`remote_error`,
  `notify_uncertain`). The action ledger passes that reason on: `outcome::finished`
  (`crates/modules/actions/src/outcome.rs`) replaces every other uncertain result with the fixed
  "Action outcome requires reconciliation; no blind retry", but keeps the output of one marked
  `remote_error`, still `uncertain`.
`_action.separate_from` names the earlier action of an additional matching call. It is also
accepted for an earlier action of the same tool that is recorded as failed; naming any other
action is refused with its own message, and the `_action.id` stays unused.
The Abilities page shows each write tool's repeat risk in its tool menu (Advanced
policies); agent managers also see its agent hint and approval warning. For a low- or
high-risk tool it also shows the viewer's own repeat counts and, for an administrator, every
user's totals of the last 7 and 30 days (section 3, "Tool-use counters"). From 5 approved,
declined or expired repeats on it adds one piece of advice, from every user's 30 days when
shown, else the viewer's own counts: every repeat approved suggests Low risk may fit; more
declined or expired than approved suggests a clearer hint (`repeatLines` in
`web/pages/agent/abilities/ability-row-controls/advanced-policies.js`).
The repeat guard (`repeat_guard`, writes default to high risk) holds or asks for an
identical repeat within one run. "Identical" compares the tool name and its arguments
after removing the runtime's reserved fields and canonicalizing a copy for identity only:
an object member whose value is `null` is treated as omitted and an integer-valued
number matches its integer form (`3` and `3.0`), while the executed and stored arguments
are unchanged and negative zero stays distinct. A high-risk repeat also needs the
agent's short `_repeat_reason` before the user is shown the card; the card shows that
reason and the full arguments in a collapsed, openable details block and is not capped
to a fraction of the viewport. Read-only actions of write tools (`build_work` status and
reviews, `host_admin` `check`/`status`) are not held. A few write actions whose repeat only
adds a harmless record (`issue_write` `occurrence`; `LOW_RISK_ACTIONS` in
`tools/retry_guard.rs`) count as low risk: a repeat naming `_repeat_of` runs without the
user's approval, and one without it is still held. Calls that would ask wait for the
user's approval card; after an approval the step runs again and passes every check a
second time. Schema-aware normalization beyond these representation-independent rules was
not pursued (`docs/roadmap-deferred/schema-aware-repeat-normalization.md`).

A native tool that refuses its arguments before changing anything says so: an error message
starting with `invalid_arguments:` or `missing_argument:` becomes a `rejected` result with
`no_effect: true` and the reason (`argument_refusal`, `crates/modules/engine/host/native.rs`),
so the model sees why and the repeat guard does not hold the corrected call. So does an
automation call its package refuses (`refusal_result`, `modules.rs`). Any other native
error on a write is an unknown outcome.

## 6. What `effect` drives once a call runs

`effect` (`read` or `write`) never decides access. It drives recovery (an interrupted
write is uncertain and never rerun; a read is retried), parallel batches, background work,
which stale reads history retention drops (section 7), the repeat guard's default and,
absent a `task` value, the task gate.

## 7. History retention and the action ledger

Every call's full arguments and result are saved in the session's history. Once the
conversation has moved past a call (behind the compaction point, or in a session idle for
`storage.trim_idle_days` in `config/access/policy.json`), the cleanup
(`crates/store-host/src/history_retention.rs`) trims the stored row to the
tool's `retention` level in its `tool.json`:

| Level | Tools | What the stored row keeps |
| --- | --- | --- |
| `disposable` | reads and lookups | the outcome fields only |
| `log` | commands and edits | the outcome, short fields and the end of long text; listed inputs become their size |
| none (`record`) | everything else, and every critical tool | the whole call |

- A trimmed row records the fingerprint and size of what it replaced
  (`original_sha256`, `original_bytes`), so it stays checkable.
- Calls the compacted conversation still carries word for word (`checkpoint_input`) are
  never trimmed, even behind the compaction point: a background compaction can finish after
  calls that its summary does not cover.
- The duplicate-result check (`dedup_prepare`, see context-assembly.md) uses the
  conversation's copy when the stored original was trimmed and the trim's fingerprint matches
  it (or predates fingerprints); any other mismatch still pauses the run.

`critical: true` marks significant actions: payments and store changes, messages sent,
infrastructure and access changes, and settings and agent changes. `mcp_call_tool` is critical
as a whole, since a remote tool can do any of these: every remote call, reads included, is put to
the guard and recorded in the ledger, and "Remember this approval" is never offered for it. A critical call is never
trimmed and always goes through the action ledger (section 5). Its ledger record keeps the
full arguments, the result, and the user requests it answers (`requests`, `request_link`):

- `cited`: the requests the in-progress task step cites (its section's when the step cites
  none). Request labels (`u1`, `u2`, ...) are counted whatever the task gate setting.
- `inferred`: no step cites one, so the requests labelled since the session's previous
  ledger record (`action_link:{sid}`), the newest 16; a session's first record takes only its
  newest request.
- `none`: no request to link; the Actions panel flags the record.
- `automated`: the run was started by an automation or another agent, not a user message.
- `guard`: the critical tool guard (section 8) matched the call to this request.
- `outside`: an outside agent asked for it; the record's `outside` names it and its connection.

Each request's text is cut to `ledger.request_text_max_chars` (default 1000) in
`config/access/policy.json`. Ledger records (`action:{id}`) are kept when their session is
deleted.

## 8. The critical tool guard

Before a critical call reaches the action ledger, one model request asks whether the user
asked for this action and which of their messages did
(`crates/modules/engine/src/runtime/critical_guard.rs`, rules in
`crates/modules/engine/src/tools/critical_guard.rs`).

- **What it sees:** the user's newest own messages in order, the last marked newest, each with
  its label (`u1`, ...), and the call's arguments. A message longer than
  `guard.message_max_chars` is shown by its start and end. Messages of other agents and
  automations are never shown (`typed_by_person`). It never sees tool results or the agent's
  reasoning.
- **Not shown whole:** an argument longer than `guard.argument_max_chars` (20,000 characters
  when the tool's `guard.show` names it) is shown only as its size, and the call is held
  whatever the model answers. So is a call whose linked message, or a later one, had its middle
  left out. A `guard.hide` argument never holds a call: the tool declares it does not matter.
- **Automations:** the prompt of an automation is shown in its own runs as `task` ("The user set
  up this scheduled task and asked: ...") only when it is `endorsed`: the person wrote it on the
  Automation page, or the call that saved it passed the guard or was approved by the person
  (`accepted_call`). It is listed first, followed only by what the person typed since then
  (`endorsed_ms`), which counts as newer and may take it back. When more was typed than
  `guard.messages`, a call linked to `task` is held. New words need a new acceptance; a call
  let through by an automation's own approval (next item) gives none. Without it the run's critical calls wait for the person; saving the automation on its page endorses it.
- **Tools approved at setup:** `schedule_task`, `event_subscribe` and `update_automation` take
  `critical_tools`, the critical tools the automation's task will call, each with a purpose and,
  in `only`, the argument values every call must have (`tools/automation_approval.rs`). A call that
  names any always waits for the person (`pending.automation_tools`), whatever the mode, the
  guard's answer or an earlier approval, and its card lists them. Approved, they are kept on the
  automation (`critical_tools`) and copied to each of its runs. There a covered call is put to no
  model, passes the guard (its record names the `automation`) and is not asked about by an Ask
  policy either (activity row "Approved when the automation was set up"). It lasts until the
  automation is cancelled, removed or ends, and does not come back when that automation is
  restored or run again; a run already going keeps it until it is stopped.
  An agent that changes the prompt, timing, source, filter or destination must name the tools again
  for a new approval, or `[]` to give it up (`critical_tools_required`); the person's own edit on
  the Automation page keeps it, and "Remove tool approvals" there ends it. It never covers an
  Off permission, Plan mode, an outside agent's run, a call with other values, or a call that
  itself asks for tools to be approved. Repeat and separate-action confirmations still ask.
  `mcp_call_tool` reaches any remote tool, so its entry must fix both `connection_id` and `tool`
  in `only` (`MUST_FIX`); an entry without them is refused with what to add.
- **MCP call card:** a pending `mcp_call_tool` card names the remote tool and the connection in
  plain view ("Remote tool X on connection Name (id)", `web/chat/core/approval-card.js`); the name is
  read from the agent's MCP settings, and a person who may not read them sees the id. A person the
  call's input is private from (`waiting_call`) sees only the tool name `mcp_call_tool`, as on any card.
- **Rule:** one universal rule. A tool's `tool.json` may add a `guard` object: `check`
  (details that must match, at most 300 characters), `show` (parameters shown up to 20,000
  characters) and `hide` (never shown). Only a critical tool may have one, and it cannot loosen
  the rule.
- **Runs of an outside agent** (`run.outside`, docs/outside-agents.md; no address
  starts one yet): no model is asked and the call never passes, because words an outside agent sent are not
  the person's own request. Enforcing, it waits for the person in every mode; recording, it is
  recorded and the execution mode decides (`outside::guard_record`).
- **Models:** the agent's Decision model (a System One decision model such as TypeSafe
  Jev; the request goes to `{base_url}/v1/systemone` from its provider file), then that
  model's aliases in order, which may be decision or text models, then the System default (else
  the Modes default) and that model's aliases. The next model is asked only when the one before
  gave no answer; an answer, also "unclear", is final. A catalog model the agent
  owner's plan excludes is passed over, and the models the run answers with come last
  ([model-assignment.md](model-assignment.md#the-owners-catalog-switch)). A text model answers in one line
  (`requested u3`). Each model gets `guard.model_seconds`, all together
  `guard.total_seconds`. Every question carries an `instructions` text.
- **Local models:** self-hosted decision models (Laya, Kev on the sidekick) are the `local`
  provider ("Local models"). The containers cannot reach the private network, so the
  request goes over `/runtime/local-models/relay.sock` to the host's local models relay
  (`build-service/local_models_relay.py`; registry, keys and install in
  `build-service/README.md`), which holds each model's address and key. The administrator
  adds them in the Model Catalog from the relay's list (`GET
  /admin/models/catalog/local-models`, no key) as decision-only entries; once published,
  each is offered on every agent's Models page and is stored for an agent when its saved
  roster uses it. Such a model reads only `max_input_tokens` (from the relay's list), so
  the guard shows it the newest messages whose whole request still fits (about four
  characters a token). The `decide_with_jev` tool stays TypeSafe-only; the app sends its request
  for it, like every other decision request to a provider (`Provider::decide`), with the tool's own
  limits: HTTPS only and 20 seconds.
- **When:** the question is asked with the loop's lock let go, so other chats go on meanwhile; the
  critical calls of a parallel turn are asked together. The answer is saved on the run, bound to
  the call and its arguments, and the step starts again with every check made afresh. A run
  stopped or taken over meanwhile drops the answer, and a missing answer never counts as passed.
- **Outcome:** a `requested` answer that names the message asking for the call, at or above
  `guard.pass_confidence` (a text model's answer has no confidence), lets the call continue. Anything
  else, including no model answering, holds the call for the user's approval
  (`pending.guard_hold`): Auto mode does not convert it and only a human approval
  dispatches it. The approval card shows the verdict line. An approved call is not checked
  again.
- **Broker coordination exception:** a held `message_session` is released without approval
  only when, after its destination is resolved in the sender's own store
  (`pending.messaging_binding`), the target is a different session on the same agent and
  is one of the server-issued session IDs the broker lists in `linked_sessions` for the
  sender's own tasks (`reservations`): the same user's open tasks that share a claimed
  draft path with it (the case behind an automatic overlap note), block it, or wait
  behind it. Docs edits share one advisory docs claim, so two tasks that only share a
  doc are not linked; queue and install holds are not linked either. The rule is `coordination_message` in
  `tools/critical_guard.rs`, applied in `runtime/batch.rs` and `runtime/run.rs`. The guard
  record is kept with `coordination: true`. Every other cross-session message, and any
  case where the broker cannot be read, keeps the hold.
- **Record:** the verdict, confidence, linked request and model are kept on the pending
  call (`pending.guard`) and in the ledger record (`guard`, `request_link: guard`).
- **Whose money (recorded only, broker tasks shop-money-guard and money-answer-fix):** at the same
  moment a second, separate request asks the same guard models whose money or value the call moves
  (`tools/money_guard.rs`, asked in `runtime/critical_guard.rs`). It is shown only the action:
  the tool, its `tool.json` description and the arguments as the guard shows them, never the
  chat. Answers: `none`, `customer_pays`, `business_pays`, `unsure` (a text model replies with the
  one word). The question's options say that using a code, voucher or gift card the customer
  already holds in their own checkout is `customer_pays`; that creating, issuing or topping one up that nobody pays for,
  accepting a chargeback and spending on advertising are `business_pays`; and that looking up
  refunds, payouts, balances or gift cards is `none`. Fixed rules that settle the answer: no answer,
  or an argument too long to show, is `unsure`; `none` or `customer_pays` below
  `guard.money_confidence` (default 0.85) is `unsure`. Only a decision model's own answer can be
  `business_pays`: a text model (the fallback) never settles `business_pays`, its answer is
  recorded and the call goes to the normal guard; the same when no model answers. A word such as
  refund, payout, gift card or mark as paid in the tool's name, an argument's name or the remote
  tool named in `tool` turns `none` or `customer_pays` into `unsure`, never into `business_pays`,
  except when the acting name (the remote tool for `mcp_call_tool`, otherwise the tool) opens with
  a whole reading word (get, list, search, find, read, fetch, retrieve, lookup, check) or closes
  with status or balance and the model itself answered `none` at or above
  `guard.money_confidence` (a text model's `none` has no confidence, so it stays `unsure`).
  `voucher` and `gift card` count in an argument's name only when it does not end in code or
  number (a customer's own code). A critical tool whose own `tool.json` sets `guard.moves_no_money: true` is
  not asked; its record is `none` with `skipped`. Only a definition shipped with the app can set
  it (today `shop_refund_request`; `shop_checkout` and `shop_order` are not critical, so the
  question is never asked for them); `mcp_call_tool` is always asked, whatever the remote tool's
  name or arguments say. The result is written only to the
  server log (`money question (recorded only)`: tool, answer, the model's own answer, confidence,
  model, the name findings, milliseconds, error, skipped; never the arguments or the chat). It is
  kept off the pending call, which reaches the person chatting whole, and off the ledger.
  **Time:** the call waits for both answers, so while nothing depends on it yet the money question
  can add time up to its own limit (`guard.model_seconds` per model, `guard.total_seconds` in
  all); the log line records how long it took. **Planned (not in force):** when the person asking
  is not the agent's owner or an operator and the settled answer is `business_pays`, the call is
  refused before any approval card, telling the agent to pass it to staff; every other answer goes
  to the normal guard. It waits for a retest on new cases and the user's yes (2026-12-28). An
  administrator's `POST /admin/guard/probe` with `question: "money"` asks it of one model, for the
  benchmark (`messages` is still required and may be an empty list). Calls an automation's own
  approval covers, and outside agents' calls, are not asked yet.
- **Training examples:** an approval card for a call a model judged has a checkbox "Save this
  check for training", ticked by default. Approve or Deny then sends `save_example`, and
  `tool_approval.rs` keeps what the guard was shown (rule, messages, arguments), its answer and
  the person's in `guard_examples:{session_id}`, encrypted in the chat owner's store, at most 50 a
  chat, erased with the chat. Unticked, or without the field, nothing is kept. Only the signed-in
  owner of the chat is offered it. Until the decision the guard's question waits on the run
  (`guard_inputs`), never in a page or the ledger. Nothing reads or trains on the examples yet.
- **Mode:** the agent's Task Progress setting `critical_guard`: `enforce` (default),
  `record` (checked and recorded, never held) or `off`. It is changed by whoever may change
  the agent's ability settings. When the caller's capability level turns the guard off,
  `enforce` acts as `record`.
- **Settings:** the `guard` section of `config/access/policy.json` (defaults: 0.85, 12
  messages, 4,000 characters each, 8,000 characters per argument, 5 s per model, 10 s in total;
  `money_confidence` 0.85, timed apart from the guard's own question).

## 9. Tool guidance layers (intended design)

This section states the intended design for how a tool's guidance is split across
the schema, the skill, argument hints, and event/result texts, so that **new tools
are designed to it from the start**. The working conversion roadmap (per-tool
index, tally of reworked vs. not-yet-reworked tools, and update log) lives in
[tool-guidance-roadmap.md](tool-guidance-roadmap.md).

Goal: a tool costs the fewest tokens on every request, and an agent still gets the
detail it needs at the moment it needs it. Guidance lives in the cheapest place
that still reaches the agent in time.

| Layer | Sent | Holds |
| --- | --- | --- |
| Schema (`parameters`) | every request, for every tool | Names, types, limits, enums, patterns and `required` only: no `description` on a property. The tool's own one-line `description` stays. |
| Tool skill (`<tool>.skill.md`) | when the agent loads it (or preloaded by the operator) | The most common and the critical guidance, kept condensed: what the first-try call looks like (one table of what each action takes), the workflow and its order, and rules whose breach causes no error. A rare action or argument gets one line or nothing. |
| Argument hints (`hints` in `<tool>.tool.json`) | only inside a rejection | The detail for one argument or one `action` value, so rare arguments and actions do not fill the skill in every session. |
| Event and result texts (a result's `next`, notices, refusals) | when the event happens | What to do next for that outcome: a job's end, a stalled alert, a refused edit, a claim grant, a board note. The code that produces the event owns the text, so it is always current. |

How to place a piece of guidance, in this order:

1. If an event or a result produces the moment it applies, put it in that event's text.
2. Else if it is about one argument or action and a wrong call is rejected, put it in `hints`.
3. Else if it is common or critical, or its breach causes no error, put it in the skill, as
   short as it can be said.
4. Keep nothing in two layers. When a hint or event text carries it, remove it from the skill
   and leave at most a one-sentence pointer to the behaviour.

Rules for the split:

- The schema never tells the agent to load the skill; the skill is loaded by the operator's
  design, and the same sentence in every tool would only cost tokens.
- Guidance whose absence does not produce an error (the order of checks, "do not poll", "never
  abandon another writer's task") stays in the skill, because a hint appears only on a
  rejected call.
- A hint is one to 1000 characters. `hints.arguments` is keyed by argument name and
  `hints.actions` by value of the `action` argument; release refuses a key that names
  neither, so a rename cannot leave a hint that never shows. Only the hints that match the
  failure are appended, specific first, then the tool-wide `usage_hint`.
- A schema cannot say "this action needs that argument". The tool refuses those itself, after
  the schema check. When it reports them with the error kind `unsupported`,
  `missing_argument` or `invalid_arguments`, the engine adds the call's `action` hint to the
  result (arguments::add_action_hint); other error kinds get no hint.

Isolated plugin tools (plugin.json `dispatch: isolated`) use the same tool folders as native
tools, `tools/<tool>/<tool>.tool.json` and `<tool>.skill.md`, listed in the package's
`build.assets`; there is no separate schema file, so their argument errors carry the same
hints.

When designing a new tool, apply this split from the start: a bare schema, a consolidated
skill for the common/critical cases, and hints for rare arguments and actions. Track its
conversion (or initial compliance) in [tool-guidance-roadmap.md](tool-guidance-roadmap.md).
