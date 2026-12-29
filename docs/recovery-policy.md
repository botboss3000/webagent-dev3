---
status: living
covers: crates/modules/engine/src/runtime/recovery.rs, crates/modules/engine/src/runtime/failure.rs, crates/modules/engine/src/runtime/resume.rs, crates/modules/models/src/health.rs
summary: Failure classes, retries, run limits by agent level and owner's plan, bridge route model detection and timers, and a build finish that got no broker reply
---

# Recovery policy

What WebAgent v3 does when a model call fails, when a bridge model's client is offline, when a
tool call is cut off, and when the app's processes restart. Each section says what happens, what
the user sees, and which setting controls it. Settings marked "live" are read from their file on
every use, so editing them needs no rebuild. Stop, Undo, Stop and undo, Fork and messages sent
during a run are described in [message-policy.md](message-policy.md).

## 1. When a model call fails

Every failed model call is sorted into one failure class, and the class decides what happens next.
The rules live in `crates/modules/engine/src/runtime/failure.rs` and
`crates/modules/models/src/selection.rs`; the numbers come from the backup policy
(`config/chat/model-backup.json`, live, with a per-agent overlay edited through the configuration
composer or All Settings).

| Failure class | Examples | What happens |
| --- | --- | --- |
| Temporary | Connection error, HTTP 408/429/5xx, stream stalled, bridge client stopped responding | Retried on the same model, then switched to the backup model, then resumed later automatically |
| Quota used up | Provider usage limit reached | Switched to the backup model at once |
| Key rejected | Provider refused the credentials | Switched to the backup model at once |
| Model unavailable | Provider says the model does not exist; bridge with no client running | Switched to the backup model at once |
| Not retried | Malformed request, cancelled by the user, refused by policy, protocol error | The run fails |

The order of steps for one call:

1. **Retry on the same model** (temporary failures only): `same_model_retries` = 2 times, waiting
   `retry_delays_seconds` = 2 s then 8 s, plus up to `jitter_percent` = 25 % at random. A
   provider's own Retry-After wins when it is longer, up to `max_retry_after_seconds` = 60.
2. **Switch to the backup model.** Each model on an agent's Models page has an ordered list of
   backup models ("Aliases"). The call moves down that list to the next model able to do the call
   (for example one that can read images when the call has images). `switch_on` turns switching on
   or off per failure class; all four are on. The switch is silent: no error appears in the chat,
   only an activity row "Switched from A to B (reason)".
3. **Resume automatically.** When every model on the list has failed on a call that is safe to
   resume (a temporary failure, or an offline bridge, with nothing sent back yet and no tool effect
   in doubt), the run waits `auto_resume_after_seconds` = 180 and starts again with a fresh retry
   budget, `auto_resume_attempts` = 1 time. The activity row reads "Retries used up (<failure
   class>) · resuming automatically in 3 min". Stop cancels the wait.
4. **Stop with a Resume button.** After that the run is stopped (not failed) and the chat offers
   Resume. Resume is refused when part of a reply had already arrived or a tool effect is
   uncertain (section 4).

**An offline bridge client has its own resume schedule.** A bridge model whose paired client is
offline (the model call never left the server) skips the same-model retries and switches to the
backup model at once. With no backup left, the run resumes on
`offline_resume_delays_seconds` = 30 s, 2 min, 5 min, up to `offline_resume_attempts` = 3 times
per run, counted separately from the generic auto-resume. The activity row reads "No client for
this model · waiting for a paired client to return · attempt N of 3 · retrying in 30 s", the
progress note counts down to the next attempt ("Retrying connection in 1:42", "Waiting for a
paired client in 0:12"), and a client that comes back picks the run up at the next attempt. After
the offline budget is spent, step 3's generic auto-resume takes over once before the run stops.
The offline failure's message names the fix: a pinned model names its pinned clients and says to
start one or clear the pin on the Models page; an unpinned model says no paired client with the
model's route is connected.

A call is never retried or switched once part of its reply has arrived, or while an earlier tool
call's outcome is uncertain: the run fails instead, so nothing is done twice.

**Inactive models are skipped by new runs.** A provider failure records the model target
(connection plus upstream model, or the shared catalog model) as inactive in the shared health
record ([model-health.md](model-health.md)): quota used up, key rejected and model not found at
once, a temporary error only after its same-model retries are used up. Malformed requests,
policy refusals, context limits, cancels, billing or catalog refusals, and replies that already
started never mark a model. New runs and other callers skip inactive models through the shared
picker (`pin_model_plan`); a run already on a backup stays there until it ends. When every model
of the ladder is inactive, the existing wait above still applies (one automatic resume after
180 s, then stop with Resume); probes later do not wake it early. The probe schedule, window,
call limits, parallel cap and jitter are in `config/models/model-health.json`
([model-health.md](model-health.md#configuration)).

Each retry row also names the failed attempt: the model, provider and bridge route, the failure
class, which model call of the turn it was (`call`) and how long it ran (`elapsed_seconds`, from the
call's start), beside the scheduled wait. The figure covers the whole attempt, including a client
or loop that was slow to answer; rows written before this addition carry only the wait and error.

Other limits on model calls:

| Limit | Default | Where | Effect |
| --- | --- | --- | --- |
| `response_start_seconds` | 60 | `config/chat/model-backup.json` | A provider that has not started answering by then counts as a temporary failure |
| `streaming.stall_seconds` | 120 | `config/models/models-runtime.json` | A stream with no new data for this long counts as a temporary failure |
| Attempts per step (`runtime.max_attempts`) | 3 (1–10) | Agent abilities page → Runtime, per capability level | Model calls allowed within one turn; reaching it pauses the run: after failed calls the chat shows "The model is unreachable" (with the agent administrator's contact email from Identity → Profile, when set) and administrators get a `model_unreachable` activity row with the model, provider, recovery tried and last error |
| Steps per run (`runtime.max_steps`) | no limit | Agent abilities page → Runtime, per capability level | Turns allowed in one run since it started or was continued; reaching it pauses the run with "This run reached its limit of N steps" |
| Run time (`runtime.max_run_seconds`) | no limit | Agent abilities page → Runtime, per capability level | Seconds from the run's first step since it started or was continued; time waiting for a person (an approval) does not count; reaching it pauses the run, and continuing it starts a new time budget |
| Plan steps and time (`tiers.<tier>.owner_limits.run_steps`, `run_seconds`) | Free 100 / 1,800 s, Plus 500 / 14,400 s, guest-owned 40 / 600 s, Administrator none | `config/access/policy.json`, by the plan of the agent's owner | Met with the agent's own limits: the stricter of each applies (`RuntimeLimits::meet`, absent = no limit). A run at the plan's limit pauses with "This run reached the N-step limit of the agent owner's Free plan; continue it to run up to N more steps" (or the N-minute time limit). Runs by an administrator and on an administrator's agents have no plan limit |

Runtime settings live on each capability level (`CapabilityLevel.runtime`, `crates/modules/access/src/runtime.rs`). A lower level follows an upper level's reductions; a raise never flows down, and the save returns `kept_lower` so the page offers "Update lower levels". The same settings turn the repeat guard and the tool (critical) guard to warn only: a held repeat runs with a `repeat_warning`, and a failing guard verdict is recorded but does not hold the call. There are no admin-wide step or attempt limits; the plan limits above follow the agent owner's plan, read at every step (`LiveAccess::run_limits_of_plan`, the run's check in `workflow::run_limit_pause`). Continuing a run resets its steps and its clock (the resume route), and a run leaving an approval wait moves its clock's start on by the time waited (`workflow::skip_person_wait`, in the run save). An approval is the only wait for a person inside a run: an answer to a choice or form panel arrives as a new message, so it starts a new run with a fresh clock, and `waiting_external` (a broker build job) is a machine wait that counts.

Run errors shown in chat are split by reader (`failure::public_error`). Chat users read
the action they can take; setup, policy and internal errors read "This agent needs its
administrator's attention" with "Contact the administrator at <email>." Agent operators and
installation administrators also see an "Administrator detail" line with the full cause
(the server drops it from notices for everyone else, in the chat read and the live event stream alike: both use one projection, `reader_messages` in the chat module's `sessions.rs`, which reads the reader's authority fresh each time). State inspection (the state-inspect route and the agent's `state_inspect` tool) never shows it to anyone: chat previews drop it and the runs view shows each run's public error. A settled run's note on its session (the session list and the live stream's session updates) is the same public text, never the raw error. Notes stored before that change can still hold a raw error; the session list and summaries show them through `failure::public_note`, which keeps any public text and turns anything else into the public one, without rewriting the stored record. Send refusals from the chat send
button (agent or model unavailable, provider not authorized, run limit) follow the same split.

### When the app's own database is the problem

A database failure is not counted as the model's (`webagent_storage::fault`): it uses up no model
retries, switches to no backup model and never reads "The model is unreachable".

- **Before the call is sent** (`failure::retry_busy_database`): when no connection was free, or the
  database stayed locked, nothing left the server, so the run is queued again after 5, 15 and 45 s.
  After the third retry it stops with a Resume button.
- **While a bridge call waits for its reply** (`models/host/harness_bridge.rs`): the client goes on
  working, so a busy bridge database counts as "nothing new yet" for up to 3 minutes. Its
  heartbeats go to the same database, so for a while after a shortage that the waiting call itself met, a
  silent client is not judged gone, which would send the call twice. Queueing the call waits the same way, because a refused
  write stored nothing.
- **When access is checked again** before or after a call, a database that cannot be read never
  counts as changed access: the check is repeated ("An access check that cannot be read" below).
- **Anywhere else in a model call** the call may already have been sent, so it is not repeated: the
  run fails (a history summary pauses it instead). A run whose steps fail on the database three times in a row pauses.

The chat then reads "The app's own database was too busy to finish this step; the model is not the
problem. Wait a minute, then try again". A database that is broken rather than busy reads "The app's
own database failed on this step" and names the agent administrator. Agent operators also see the
cause. Known gap: a history summary that meets a busy database pauses the run without an automatic
retry.

### Staying on the backup model, and switching back

Applies to every provider, not only bridges. Once a backup model has answered for a chat, the chat
stays on it for its later messages too, so that model's provider cache keeps working. The session
record `model_backup:{session}` remembers which model was replaced and by which backup; a new run
starts on that backup and shows the activity row "Switched from A to B (backup still in use)".

The chat tries its first model again at the next **major context reorder**: when the chat has been
idle longer than the model's cache timeout, or its tool definitions changed. At that moment no
cache is left to lose. The activity row reads "Switched from B to A (trying the first model
again)". If the first model still fails, the normal steps above move the chat back to the backup.
This switch-back is tried at most once per run.

Two consequences:

- With keep-alive switched on, the cache never times out, so the chat stays on the backup until its
  tools change or keep-alive ends.
- The Compaction and Run status models each keep their own separate backup state and
  do not stay on a backup between runs.

## 2. Bridge models (Claude, OpenCode, Muse, Freebuff, Codex, Antigravity, Gemini, Grok and Copilot Bridges)

A bridge model's calls are answered by `harness-bridge.py`, a script running on a paired computer
that uses the matching local command-line tool (`claude`, `opencode`, `codex` and so on; no desktop app needed). WebAgent
queues each call; the script fetches it, confirms it, sends a progress signal while it runs, and
posts the reply. Code: `crates/modules/models/host/harness_bridge.rs`.

Muse and Freebuff have no CLI: a live agent on the computer answers handoff files in the chat's
`muse-inbox/` or `freebuff-inbox/` (`answer_muse`, `answer_freebuff`). A live Freebuff thread picks
up each handoff with the client's `freebuff-inbox --wait SECS` command.

**The client reports its harness health.** With each 5-second heartbeat the client sends what
its harness is doing: `stage` (`starting`, `running`, `waiting`, `probing`), how long it has
produced nothing (`silent_seconds`), when it last did (`last_activity_at`) and how many probes it
has made. The server stores the latest report on the call and quotes it in a heartbeat or
answer-window failure ("the client last reported waiting with no harness output for 240 s over 1
probe"). The report is display data only: the heartbeat timeout, the answer window and the client's
own probe rule remain the enforcement, so a client that wedges or lies cannot extend a call. A
silent turn that keeps answering probes fails on the client itself after `SLOW_PROBES` (= 2)
cycles, about five minutes, with the total silent time and probe count in the error.

**Which computer answers.** Any number of paired computers ("clients") may serve one bridge
provider. A model answers on every client by default; with more than one client paired, the Models
page shows a checkbox per client, and a model with some unticked is offered only to the ticked ones.
"Offline" is then judged by those clients alone. The same model can be added once per client, with
one entry listed as the other's alias, so one computer backs up another.

**Detected models.** The client asks each route's harness CLI, in that route's sign-in home,
which models it offers, without a model call: OpenCode `opencode models --standalone`, Claude the
`initialize` reply of `claude -p --input-format stream-json` (resolved model ids), Codex
`codex debug models`, Gemini `gemini --list-models`, Grok `grok models` and Antigravity
`agy models` (background, refreshed every 5 minutes; a failed run keeps the last good list).
Copilot (no listing; its ACP session offers only "auto"), Muse and Freebuff keep the provider file's list.
It reports up to 512 valid model ids with the route on its next poll. The server
validates and stores them on the paired client record; `/models/discovery` replaces the bridge
provider's provider-file listing with those live ids, keeping the provider file's name, vision
and free metadata for listed ids and giving unknown ids a basic text row. When no client has
reported models for that provider, discovery falls back to
`config/models/providers/<provider>.json`. Administrators' discovery sees their own link's
reports and the Model Catalog link's reports; other callers see only their own link's.

**Who it answers** (owner decision 2026-11-23). A bridge model on an agent answers everyone the
agent admits, like any other model: the owner, members and website-widget visitors, on the link of
whoever added it. Every other check still applies (agent access, the owner's tier models, limits,
tool checks and approvals). A caller who has added their own link for the same model to that agent
is answered on their own link. Because every such chat then runs through one person's account and
computer, the agent Model page shows a standing warning under any bridge model holding a role
("recommended for personal use only"), stronger when the agent is open to others or has the website
widget on. Bridge links are still not offered to other owners' agents or published in the app catalog.

**Sandboxed clients for other people's chats** (bridge hardening, 2026-11-24). A run marks its
bridge call as the link owner's own chat only when its requester owns the link (a run without a
requester is not). Each client reports with every poll which providers it runs inside its sandbox
(`harness-bridge.py` `SANDBOXED`: OpenCode, Codex, Antigravity, Grok and Copilot under bubblewrap, own tools off; it refuses
to start without a working sandbox unless started with `--personal-own-tools`). Someone else's chat
is offered only to a client that, within `client_online_seconds`, reported the sandbox for that
provider or a route its owner added as running without one (`"sandbox": "off-acknowledged"`); with none online it fails at once as "model unavailable" (so it moves to
the backup model). The link owner's own chats go to any client. Claude, Gemini, Muse and Freebuff
clients never report a sandbox, so they answer only their owner's chats unless their route is
acknowledged that way.
Someone else's hidden Chat designer chat follows the same rules (the former Designer-only exception was
removed on 2026-12-26).

What the sandbox does not cover (residual risks):
- It shares the computer's network: services listening on localhost, the local network and the
  tailnet are reachable from inside (reaching them needs a command-running tool, which is off or
  refused for every sandboxed harness).
- It binds `/etc` read-only as a whole, so a harness can read the computer's world-readable
  configuration files (for example service settings and host names; no password hashes or other
  root-only files).
- The server takes the computer's own report that it runs sandboxed. The link owner controls that
  computer, so this protects the owner's visitors from accidents and from a harness, not from the
  owner.
- One harness store per bridge: the chats of everyone who uses one link share that harness's own
  store on the computer (OpenCode's database, Codex's thread files, Antigravity's conversations),
  holding each chat's harness-side conversation. A separate store per chat would also need a sign-in
  per chat (OpenCode keeps its sign-in in the same database). Only the harness program reads it: its
  own tools are off or refused and the sandbox shows nothing else. Idle chats' sessions are deleted
  with the chat (OpenCode, Claude, Codex; not Antigravity, which has no delete command).

**Parallel calls per link.** A link runs at most `max_parallel_calls_per_link` = 4 calls at once
(offered within their lease or claimed with a live heartbeat; 0 = no limit). A further call waits
in the queue for a place up to `busy_wait_seconds` = 600, then fails as temporary ("Bridge link
busy") and follows the usual retry and backup steps.

**Online and offline.** The script keeps a request open to WebAgent at all times (each held up to
`poll_hold_seconds` = 10). A bridge with no request seen for `client_online_seconds` = 120 shows as
offline on the Models page.

| Situation | Noticed after | Result |
| --- | --- | --- |
| No script has checked in for 120 s | At once | Model unavailable, bridge offline: switch to the backup model |
| Call not picked up | `unclaimed_call_seconds` = 15 | If any script checked in since the call was queued: temporary failure, retried. Otherwise: bridge offline, switch at once |
| Call fetched but never confirmed | `offer_lease_seconds` = 15 (plus the 15 above) | Same rule as above |
| Script stopped sending progress signals | `heartbeat_timeout_seconds` = 15 (script sends one every `client.heartbeat_seconds` = 5) | Same rule: no check-in since the last signal means the script is gone, so switch at once |
| Script running but no reply at all, heartbeats or not | `answer_seconds` = 1800 after the call was taken | Temporary failure "Bridge reply timed out" (the server's clean-up keeps the call `unclaimed_call_seconds` longer, so this is the verdict, not "offline") |

A claimed call with no heartbeat yet counts from the moment it was claimed, so a first heartbeat
lost in a race with the acknowledgement costs one heartbeat window, not the whole answer window.
The same goes the other way: the script keeps beating through that race instead of writing the
call off, and it always tries to report its harness's failure even when a beat saw the call gone.

All bridge timers are in `config/models/models-runtime.json` (`harness_bridge`, live). The script
receives the `client` values with every request, so changing them needs no reinstall.

**Offline bridge with no backup model.** The call is safe to resume (nothing was sent), so the run
follows section 1's offline schedule: 30 s, 2 min, 5 min, then the generic auto-resume once, then
it stops with the Resume button. The Models page warns under the backup list of any bridge model
that has none.

**Nothing waits in the queue for a returning bridge.** A call that failed as offline is not picked
up later; the run moves on (backup, automatic resume or Resume). A restarted script needs no
re-pairing: its saved secret stays valid until revoked on the Models page.

**Summaries on bridge models** are made by forking the bridge's own session. A bridge that cannot
fork (no script online that supports it) sends the summary to the Compaction model instead.

## 3. Planned, not built: provider status ping

Today WebAgent can tell only whether a bridge script is running. It cannot tell whether the
provider behind it (or any API provider) is answering, except by sending a real call. The bridge
script does ask its own throwaway question ("Reply with the single word OK") when a real OpenCode
call goes silent, but WebAgent never sees that check, and keep-alive pings run inside real chats.

Planned: a status ping per provider connection and bridge model, sent in a throwaway session (never
a user's chat), with the last result shown on the Models page. It would let the switch-back in
section 1 test the first model before moving a chat back to it, instead of trying a real call.
Not implemented; no setting exists for it yet.

## 4. Tool calls cut off or in doubt

| Situation | What happens | What the user sees |
| --- | --- | --- |
| A read was running when the app restarted | Run again from the start | Nothing |
| A write and a read of the same turn were running when the app restarted | The write as below; the read runs again from the start | The run continues |
| A message arrived during parallel calls and the list of 256 background calls filled up while they were being moved there (when it is full before that, the message waits for the calls) | The call that found no room is stopped: a read is reported as stopped, a write as outcome unknown | The agent's next turn |
| A single file, shell, Python, Git or terminal write (`RESUMABLE` in `runtime/resume.rs`; not `commit_and_push` or another tool the action ledger protects) was running when the app restarted | Not run again. The next step asks the tool worker for the saved outcome: the call's real result, or "The tool did not start" (no effect). If the worker cannot say, the outcome is unknown, as in the next row | The run continues |
| Any other write, or a write of a parallel step, was running when the app restarted | Not run again. The action ledger marks it interrupted and the agent receives an "outcome unknown" result naming the cause (planned restart, restart for a deploy, unexpected restart), telling it to check for a partial change instead of resending | The run continues; the uncertain action shows in the Actions panel, where the user can mark it done or failed |
| The user pressed Stop, or the global shutoff came on, during a write | The run goes to `recovery` and holds the chat's queued follow-up messages | Recovery panel: Run again, Use my result, End run |
| An identical write is repeated later in the same run | Held as "Possible duplicate, not run" unless the agent says it is a deliberate repeat; high-risk tools then also need the user's approval | An approval request for high-risk tools |
| A background (detached) tool call lost its owner in a restart | Never re-run: a read is reported as failed, a write as outcome unknown | The agent's next turn |

A step of parallel calls that finds a call marked running which nothing is running ends with an
error, so the run is recovered and, after three such failures, paused. It never repeats silently.

Risk levels (exempt, none, low, high; high by default) and duplicate-protection windows come from
each tool's `tool.json`. Code: `crates/modules/engine/src/tools/retry_guard.rs`,
`crates/modules/engine/src/runtime/batch.rs`, `crates/modules/actions/`.

### Queued runs whose person lost access

When the loop picks up a queued run and its person's access is refused (#440), the run does not
wait forever. The access check says why (`LiveAccess::refusal`, from records it already reads):
- the account is suspended or disabled, or the membership was left, blocked or removed: the run
  ends `stopped` with "You no longer have access to this agent, so this run was stopped.";
- the agent is archived: it ends `stopped` with "This agent is no longer available, so this run
  was stopped.";
- anything that can pass (a pending account, an agent policy that does not admit them now, a
  page setting): the run keeps waiting, counting from its first refusal (`refused_since` on the
  run), and ends `stopped` like the first case once it has been refused without a break for
  `scheduler.refused_run_expiry_seconds` (`config/engine/loop-runtime.json`, default 24 hours, 60 seconds to 30 days).
  Served again in between, the count starts over.
The same rule decides when recovery takes back a run whose lease lapsed (`recovery.rs`), so a run waiting on a passing refusal stays queued there too instead of being stopped. Access that cannot be read leaves the run as it is for the next pass. A run cut off in the middle of a tool call is not part of this rule: when recovery finds it refused, it still ends `stopped`, the safe direction while the tool's effect is uncertain. A stopped
run is not a failure and files no issue.

## 5. When the app restarts

The app runs as an API process and a separate agent-loop process (`webagent-dev-v3` and
`webagent-dev-v3-loop`), sharing the same databases.

**Who owns a run.** The loop claims a queued run with a 90-second lease (`RUN_LEASE_SECONDS` in the
engine repository), renewed every 5 seconds. A run saved by a process whose lease has expired is
refused, so two processes never advance the same run. Renewal reads the run record to check its
generation, status and lease epoch (a plain read that takes no writer lock), then makes one `UPDATE`
of the run index matched on owner, lease epoch and `running`. It runs on its own one-connection pool to the user's
database that waits up to the lease length for the writer lock, so other runs of the same user
holding long write transactions delay a renewal instead of failing it. The lease stays in the
user's database because the write fences elsewhere check it inside their own transactions; moving
it to a separate file is tracked in issue #299. A renewal that finds the run no longer owned stops
it at once. A renewal that fails is logged and retried; the run stops only once no renewal has
succeeded for 80 seconds (`lease_lost` in `runtime/scheduler.rs`), so a busy database no longer
cuts off tool calls in flight and turns their results into unknown outcomes.

**Planned restart (deploy or update).** The loop stops taking new work, records that the restart
was planned, and waits up to `scheduler.drain_timeout_seconds` = 180 for running runs to pause
between steps ("Paused for app update; resumes automatically"). Runs still going after that are
cancelled and recovered at startup as below.

**Startup.** Before the loop reports ready it restores the global shutoff state (a missing record
counts as shutoff on), then recovers every unfinished run. It reads the account's runs by
status (paused at startup, running and waiting on an external job) with no window, so old
stopped runs never hide one that needs taking back (`recovery.rs`, broker task
`run-lookup-active-window`):

| Run was | After restart |
| --- | --- |
| Queued | Stays queued and runs when its retry wait has passed |
| Running, between steps or mid model call | Queued again; the interrupted model call is simply sent again |
| Running a read | The read is reset and the run queued |
| Running a write | Queued; the outcome comes from the tool worker or is settled as unknown (section 4) |
| Waiting for a build (`waiting_external`) | Follows its build job again |
| Paused because the restart interrupted context preparation (within 24 h) | Queued again, "Recovered after interruption" |
| Paused because the payer's plan or balance refuses catalog models | Still waits: the first pass after the start continues it once they may run again, within 24 hours of the pause ([model-assignment.md](model-assignment.md#a-run-that-waits)) |
| Waiting for approval | Stays waiting. An approval past `tools.approval_expiry_seconds` = 86400 counts as denied; a changed authorization stops the run; in Auto mode a plain approval is queued |
| Stopped, paused, failed, completed, cancelled | Unchanged |

Any run that would be queued is stopped instead when automatic startup resume is off (the
administrator setting `boot_orphan_resume`, on by default, stored in the database: "Automatic
startup resume is disabled; explicit resume required"), the shutoff is on, the model is no longer
authorized, or its chat no longer exists.

**A build finish with no broker reply.** When `build_work` `finish` fails in transport (the
broker socket closed, or the broker was stopped or restarting, for example during a broker
install), the run cannot know whether the broker received it. It never sends `finish` again:
it records the call as `waiting_external` with `no_reply: true` and follows the task by ID. If
the broker then shows the task still open with no job for that finish, the call's result is
`not_submitted` with: "The broker was unreachable or restarting and never answered this finish;
no job was created and nothing was built. Wait a minute, then finish again with the same
expected_inputs_sha256." That result carries no list of earlier release attempts (they are
unrelated to this finish). There is no automatic retry. A finish that did get a broker reply
and still created no job keeps the older text, "Nothing new was built", with those attempts
listed. Code: `crates/modules/engine/src/runtime/run.rs` (the transport-error branch) and
`not_submitted_reason` in `crates/modules/engine/src/runtime/recovery.rs`.

While running, the loop repeats this check every `scheduler.recovery_interval_ms` = 10000 for runs
marked running that no process is executing: a running run is taken back only when its lease has
lapsed (the owning loop renews it every 5 s for 90 s) or its lease owner is not a live loop member.
Start-up recovery takes back every running run of the loop's own accounts except one leased to a
live loop of another index. A run whose processing errors three times on the same
turn pauses with "Paused after 3 failed attempts".

**An access check that cannot be read.** When an access check fails because its records cannot be
read (a busy or failing database), that is neither a permission nor a refusal: nothing runs on it,
and nothing is ended as "Access changed". Only an answer that access is gone, a missing account or
agent included, does that. What happens instead (#442, #605):

| Check | When it cannot be read |
| --- | --- |
| At the start of a step, right before a model call or a single-call summary, after such a call (the reply is kept) | Repeated every 2 seconds, 5 times in all; then the run stops with the database text above and the Resume button. A model call that was not sent because of it does not count as one of the step's attempts (unless that cannot be saved either) |
| When an approved call starts | The approval stays and the step starts again, with the check above |
| Before a tool call | Repeated the same way; then the call is not run and the agent is told that access could not be checked; an approval given for this call is used up |
| After a restart, for a waiting approval card, before a background call starts or its result is delivered | Left as it is for the next pass |
| Before one block of a block summary | That summary fails with the database text and the run pauses |
| At start-up, for a run paused in the middle of a model call | It stays paused, with the Resume button |
| While a background call runs | The call ends once access has been unreadable for 10 seconds |

**Unexpected hangs.** Each loop process writes its row in `loop_members` (`app.db`) every 2
seconds. Its watchdog warns after 120 seconds without progress and exits after 180 seconds so that
Docker restarts it. Before that, each per-account dispatch step that has waited longer than
`diagnostics.dispatch_wait_warn_ms` (10 s by default) logs a warning naming the step and the
account, and keeps waiting ([logging.md](logging.md)). `/health/ready` and the loop container's health check fail unless every loop
`0..n` has a serving row (written once its start-up recovery is done) younger than 10 seconds
and all live rows agree on `n`.

While no loop is serving, the API process applies the same rule every 10 seconds and, after 30
seconds without a live loop, writes one stall notice to every chat with a running run: "Stalled —
The agent loop is not responding", with the action to wait for the restart. The
notice uses the engine's own chat row (`notice:<run>`, `status: "stalled"`): a run that later
pauses has it replaced by the pause notice, a run that settles removes it, and the sweep deletes
the stall notice it wrote as soon as a loop serves again (by its exact bytes, so a pause notice
written in the meantime is kept), so no stale notice survives a recovery. An open chat page
(and the embedded chat) learns of either deletion at its next run-progress read (within 3 seconds
while a run is busy, 15 seconds otherwise): it names the notice cards it holds and the answer's
`removed_notices` lists the deleted ones, which leave the page at once and its saved copy at the
next open. A loop that starts but
never reports a serving row also keeps the stall notice until its recovery finishes. `src/api/loop_stall.rs` holds the sweep; a restart or drain shorter than the
30-second grace writes nothing.

**Several loop processes.** Loop `k` of `n` (`V3_LOOP_INDEX`, `V3_LOOPS`)
serves only the accounts whose id hashes to it (`webagent_engine::partition`; the administrator is
always loop 0, with board notes and the local model warm-up). It keeps its own lock
(`loop-k.lock`), wake socket (`dispatch-wake-k.sock`) and restart mark (`restart-cause-k.json`);
loop 0 keeps the single-loop names. A loop does not start while a live loop of another index runs
with a different `n`, and stops when one appears.

`scheduler.loops` in `config/engine/loop-runtime.json` (1 to 16, absent means 1; the shipped file sets 2) sets `n`. It is
read when the loop container starts: with `n` above 1 its program supervises `n` loop processes of
itself, forwards a stop (SIGTERM) to each and waits for their drains, restarts a loop that exits
on its own (or cannot be started) after 1, 2, 4 and 8 seconds, and exits (Docker then restarts the container) after a
loop's fifth exit within a minute of starting. To change `n`, edit the setting and restart the
loop container; to go back to one loop, remove the setting (a release without it rejects the
file while it is there) and restart. The server-wide run ceiling `scheduler.max_active_runs` and
the administrator's reserved runs are counted over every loop in `running_runs` (`app.db`). Host-level recovery of unhealthy
containers is described in `docs/boot-supervisor.md`.

**Background work after a restart.**

| Work | After restart |
| --- | --- |
| Context summary in progress | Marked failed ("Background summary interrupted by a restart"); the next trigger plans a new one. A summary that fails on the chat's model is retried on the Compaction model |
| Keep-alive pings | Their records survive; pings resume within 30 seconds and are sent about 2 minutes before a cache would expire, never after it has expired |
| Session naming | A failed call follows its pinned plan's backup policy (same-model retries, then Models-page backups); blank titles and failed jobs are retried with its own limits (`config/configuration/prompts/session_naming.json`: `attempts_per_job` = 3, `recovery_retry_delay_seconds` = 60, `max_job_attempts` = 3); after that the "New:" title stays |
| Queued follow-up messages | Re-checked on every pass. After a failed or cancelled run the queue holds ("Previous run stopped or failed; resume the queue when ready") |
| Bridge calls waiting in the queue | Dropped; the waiting run fails over as in sections 1 and 2 |
| Broker builds and claim waits | Followed again |

**Settings files after a restart.** A live settings file that becomes invalid keeps serving its
last good version, but only in memory: after a restart there is no last good copy, so the invalid
file is rejected. For `config/engine/loop-runtime.json` this means the loop logs "Live runtime
configuration rejected" and runs nothing until the file is fixed.

**Power loss.** The databases use SQLite write-ahead logging with full sync, and the shutoff marker
and key files are synced to disk. There is no special handling for a settings file left empty by
a power loss; it is treated as invalid as above.

## 6. The chat page

The chat page follows a numbered event stream. When the connection drops it shows "connecting",
fetches a snapshot to fill any gap, and reconnects. The browser retries a dropped connection
itself, but gives up when a reconnect is answered with an error status (a 502 while the app
restarts, for example); the page then opens a new stream after the last delivered message, with
waits growing up to 30 seconds. The server ends each stream after an hour and the page reconnects. Retry and switch activity rows appear as
described in section 1, grouped under "retry" or "recovering". A run whose tool outcome is in doubt
shows the recovery panel (section 4) with its diagnostics collapsed. Code: `web/chat/core/client.js`,
`web/chat/core/activity.js`, `web/chat/core/recovery-details.js`.

**Waiting for a retry counts down.** A queued run waiting to retry its model call carries
`provider_retry_at` (the server's next-attempt time) in its run view. The composer's progress note
counts down to it ("Retrying connection in 1:42", "Waiting for a paired client in 0:12", "Resuming
run in 2:58") instead of only saying the run waits; the matching activity row states the wait and
the attempt ("attempt 2 of 3 · retrying in 2 min").

**The Resume button.** A stopped or waiting run's notice (and a failure marked safe to resume) carries
`resumable`; the notice card shows a Resume control at its bottom right. It calls the same resume
endpoint a reconciled recovery uses (`POST /runs/{id}/resume`): the run re-runs its own message
with the session's current model and effort — a model or effort changed while the run was stopped
applies, because the resume re-pins the selection, system and compaction plans exactly as a new
message's admission would, and resets every retry budget. Nothing about the resume enters the
model's context or the chat transcript; the run simply runs again. The endpoint still refuses an
uncertain run, another active run of the conversation, or a reply that had already started.

**A consumed stop leaves the transcript.** While a stopped run's notice is the newest thing in
the chat it shows as the card above. Resuming the run deletes its notice row (the run is no
longer stopped, so the notice no longer qualifies); sending a new message instead keeps the
row but folds it into the run's activity group as a system row "Stopped — <the notice's
public text>", with no card between the messages. Model context never included notice rows;
this only changes what the page draws.

## Where the code is

- `crates/modules/engine/src/runtime/failure.rs`: `model_failure`, `retry_busy_database`, `database_stop`, `public_error`, `public_note`, `refused_run`
- `crates/modules/engine/src/runtime/recovery.rs`: `recover_with`, `cancelled_context_pause`, `not_submitted_reason`
- `crates/modules/engine/src/runtime/resume.rs`: `RESUMABLE`, `mark`, `settle`, `resume_cut_off`
- `crates/modules/engine/src/runtime/batch.rs`: `settle_cut_off_writes`, `requeue_cut_off_reads`, `cut_off_result`
- `crates/modules/engine/src/runtime/scheduler.rs`: `lease_lost`, `note_interrupt`
- `crates/modules/engine/src/runtime/mod.rs`: `access_unreadable`
- `crates/modules/engine/src/runtime/watchdog.rs`: `WARN_AFTER`, `EXIT_AFTER`
- `crates/modules/engine/src/workflow.rs`: `run_limit_pause`, `skip_person_wait`
- `crates/modules/engine/src/tools/retry_guard.rs`: `admit`
- `crates/modules/engine/src/repository.rs`: `RUN_LEASE_SECONDS`, `renew_run_lease`, `beat_loop_member`, `loops_ready`
- `crates/modules/engine/src/partition.rs`, `crates/modules/engine/src/supervisor.rs`: several loop processes
- `crates/modules/access/src/runtime.rs`: `RuntimeLimits`
- `crates/modules/models/src/selection.rs`: `FailoverState::failed`; `crates/modules/models/src/backup_policy.rs`: `BackupPolicy`
- `crates/modules/models/host/harness_bridge.rs`: `may_take`, `BUSY_DATABASE`; `tools/harness-bridge/harness-bridge.py`: `SANDBOXED`, `SLOW_PROBES`
- `src/api/loop_stall.rs`: the stall notice
- `web/chat/core/client.js`, `web/chat/core/activity.js`, `web/chat/core/recovery-details.js`, `web/chat/core/composer-progress.js`: the chat page
- `config/chat/model-backup.json`, `config/models/models-runtime.json`, `config/engine/loop-runtime.json`, `config/access/policy.json`: the numbers

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
