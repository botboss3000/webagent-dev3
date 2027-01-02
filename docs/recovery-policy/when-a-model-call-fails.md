---
title: "1. When a model call fails"
status: living
summary: "1. When a model call fails, a part of Recovery policy"
index: false
covers: crates/modules/engine/src/runtime/failure.rs
---

# 1. When a model call fails

Part of [Recovery policy](../recovery-policy.md).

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
| Not retried | Malformed request, cancelled by the user, refused by policy, protocol error | The run fails. An answer the model itself declined (stop reason `refusal`) reads "The model declined to answer"; an unknown stop reason is named in the operator detail |

The order of steps for one call:

1. **Retry on the same model** (temporary failures only): `same_model_retries` = 2 times, waiting
   `retry_delays_seconds` = 2 s then 8 s, plus up to `jitter_percent` = 25 % at random. A
   provider's own Retry-After wins when it is longer, up to `max_retry_after_seconds` = 60.
2. **Switch to the backup model.** Each model on an agent's Models page has an ordered list of
   backup models ("Backup" in the models table). The call moves down that list to the next model able to do the call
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

A Compaction call with no retry or backup left does none of steps 3 and 4: its summary is asked for
in pieces or from the chat's own model at once ([compaction.md](../compaction.md#summarizer)).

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
record ([model-health.md](../model-health.md)): quota used up, key rejected and model not found at
once, a temporary error only after its same-model retries are used up. Malformed requests,
policy refusals, context limits, cancels, billing or catalog refusals, and replies that already
started never mark a model. New runs and other callers skip inactive models through the shared
picker (`pin_model_plan`); a run already on a backup stays there until it ends. When every model
of the ladder is inactive, the existing wait above still applies (one automatic resume after
180 s, then stop with Resume); probes later do not wake it early. The probe schedule, window,
call limits, parallel cap and jitter are in `config/models/model-health.json`
([model-health.md](../model-health.md#configuration)).

Each retry row also names the failed attempt: the model, provider and bridge route, the failure
class, which model call of the turn it was (`call`) and how long it ran (`elapsed_seconds`, from the
call's start), beside the scheduled wait. The figure covers the whole attempt, including a client
or loop that was slow to answer; rows written before this addition carry only the wait and error.

Other limits on model calls:

| Limit | Default | Where | Effect |
| --- | --- | --- | --- |
| `response_start_seconds` | 60 | `config/chat/model-backup.json` | A provider that has not started answering by then counts as a temporary failure |
| `streaming.stall_seconds` | 120 | `config/models/models-runtime.json` | A stream with no new data for this long counts as a temporary failure |
| Attempts per step (`runtime.max_attempts`) | 3 (1–10) | Agent abilities page → Tool Settings & Runtime, per capability level | Model calls allowed within one turn; reaching it pauses the run: after failed calls the chat shows "The model is unreachable" (with the agent administrator's contact email from Identity → Profile, when set) and administrators get a `model_unreachable` activity row with the model, provider, recovery tried and last error |
| Steps per run (`runtime.max_steps`) | no limit | Agent abilities page → Tool Settings & Runtime, per capability level | Turns allowed in one run since it started or was continued; reaching it pauses the run with "This run reached its limit of N steps" |
| Run time (`runtime.max_run_seconds`) | no limit | Agent abilities page → Tool Settings & Runtime, per capability level | Seconds from the run's first step since it started or was continued; time waiting for a person (an approval) does not count; reaching it pauses the run, and continuing it starts a new time budget |
| Plan steps and time (`tiers.<tier>.owner_limits.run_steps`, `run_seconds`) | Free 100 / 1,800 s, Plus 500 / 14,400 s, guest-owned 40 / 600 s, Administrator none | `config/access/policy.json`, by the plan of the agent's owner | Met with the agent's own limits: the stricter of each applies (`RuntimeLimits::meet`, absent = no limit). A run at the plan's limit pauses with "This run reached the N-step limit of the agent owner's Free plan; continue it to run up to N more steps" (or the N-minute time limit). Runs by an administrator and on an administrator's agents have no plan limit |

Runtime settings live on each capability level (`CapabilityLevel.runtime`, `crates/modules/access/src/runtime.rs`). A lower level follows an upper level's reductions; a raise never flows down, and the save returns `kept_lower` so the page offers "Update lower levels". The same settings turn the repeat guard and the tool (critical) guard to warn only: a held repeat runs with a `repeat_warning`, and a failing guard verdict is recorded but does not hold the call. There are no admin-wide step or attempt limits; the plan limits above follow the agent owner's plan, read at every step (`LiveAccess::run_limits_of_plan`, the run's check in `workflow::run_limit_pause`). Continuing a run resets its steps and its clock (the resume route), and a run leaving an approval wait moves its clock's start on by the time waited (`workflow::skip_person_wait`, in the run save). An approval is the only wait for a person inside a run: an answer to a choice or form panel arrives as a new message, so it starts a new run with a fresh clock, and `waiting_external` (a broker build job) is a machine wait that counts.

Run errors shown in chat are split by reader (`failure::public_error`). Chat users read
the action they can take; setup, policy and internal errors read "This agent needs its
administrator's attention" with "Contact the administrator at <email>." Agent operators and
installation administrators also see an "Administrator detail" line with the full cause
(the server drops it from notices for everyone else, in the chat read and the live event stream alike: both use one projection, `reader_messages` in the chat module's `sessions.rs`, which reads the reader's authority fresh each time). State inspection (the state-inspect route and the agent's `state_inspect` tool) never shows it to anyone: chat previews drop it and the runs view shows each run's public error. A settled run's note on its session (the session list and the live stream's session updates) is the same public text, never the raw error. Notes stored before that change can still hold a raw error; the session list and summaries show them through `failure::public_note`, which keeps any public text and turns anything else into the public one, without rewriting the stored record. Send refusals from the chat send
button (agent or model unavailable, provider not authorized, run limit) follow the same split.

## When the app's own database is the problem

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

## Staying on the backup model, and switching back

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
