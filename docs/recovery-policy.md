---
status: living
covers: crates/modules/engine/src/runtime/recovery.rs, crates/modules/engine/src/runtime/failure.rs, crates/modules/engine/src/runtime/resume.rs, crates/modules/models/src/health.rs, tools/harness-bridge/harness-bridge.py
summary: Failure classes, retries, run limits by agent level and owner's plan, bridge route model detection and timers, and a build finish that got no broker reply
---

# Recovery policy

What WebAgent v3 does when a model call fails, when a bridge model's client is offline, when a
tool call is cut off, and when the app's processes restart. Each section says what happens, what
the user sees, and which setting controls it. Settings marked "live" are read from their file on
every use, so editing them needs no rebuild. Stop, Undo, Stop and undo, Fork and messages sent
during a run are described in [message-policy.md](message-policy.md).

## 1. When a model call fails

Moved to its own page: [1. When a model call fails](recovery-policy/when-a-model-call-fails.md).

## 2. Bridge models (Claude, OpenCode, Kilo, Freebuff, Codex, Antigravity, Gemini, Grok and Copilot Bridges)

A bridge model's calls are answered by `harness-bridge.py`, a script running on a paired computer
that uses the matching local command-line tool (`claude`, `opencode`, `codex` and so on; no desktop app needed). WebAgent
queues each call; the script fetches it, confirms it, sends a progress signal while it runs, and
posts the reply. Code: `crates/modules/models/host/harness_bridge.rs`.

Kilo Code is a fork of OpenCode 1.x and is run by the same functions as OpenCode, with its own
commands, settings and store (`Flavour`).

Freebuff's CLI has only a terminal screen. The client starts the separate freebuff-acp adapter, which
operates that screen, and talks to it over the Agent Client Protocol (`FreebuffChat`). Each chat keeps
one adapter process, closed when idle like the OpenCode servers. After a stop, a failure, a restart or
a changed tool set the next call starts a new Freebuff session with the whole conversation. Freebuff
Desktop need not be open. Freebuff picks its own model and reports no token counts. The client refuses
every permission the adapter asks for.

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
which models it offers, without a model call: OpenCode `opencode models --standalone`, Kilo
`kilo models --verbose` (only the free ones until Kilo is signed in), Claude the
`initialize` reply of `claude -p --input-format stream-json` (resolved model ids), Codex
`codex debug models`, Gemini `gemini --list-models`, Grok `grok models` and Antigravity
`agy models` (background, refreshed every 5 minutes; a failed run keeps the last good list).
Copilot (no listing; its ACP session offers only "auto") and Freebuff keep the provider file's list.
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
(`harness-bridge.py` `SANDBOXED`: OpenCode, Kilo, Codex, Antigravity, Grok and Copilot under bubblewrap, own tools off; it refuses
to start without a working sandbox unless started with `--personal-own-tools`). Someone else's chat
is offered only to a client that, within `client_online_seconds`, reported the sandbox for that
provider or a route its owner added as running without one (`"sandbox": "off-acknowledged"`); with none online it fails at once as "model unavailable" (so it moves to
the backup model). The link owner's own chats go to any client. A saved route of a removed bridge (Muse) is ignored
by the client and the server, so the computer's other bridges keep working; a computer with no other
route stops and says so. Claude, Gemini and Freebuff
clients never report a sandbox, so they answer only their owner's chats unless their route is
acknowledged that way. Freebuff does run inside bubblewrap where it is installed, with a private
settings folder per chat, but its own terminal tool cannot be switched off and could read the sign-in
it runs with, so it is not reported as sandboxed and the server ignores such a report.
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
  with the chat, every one the chat used (OpenCode, Kilo, Claude, Codex, Antigravity, Gemini, Grok
  and Copilot).

**Parallel calls per link.** A link runs at most `max_parallel_calls_per_link` = 4 calls at once
(offered within their lease or claimed with a live heartbeat; 0 = no limit). A further call waits
in the queue for a place up to `busy_wait_seconds` = 600, then fails as temporary ("Bridge link
busy") and follows the usual retry and backup steps.

**Online and offline.** The script keeps a request open to WebAgent at all times (each held up to
`poll_hold_seconds` = 10). A bridge with no request seen for `client_online_seconds` = 120 shows as
offline on the Models page. On a computer that has routes, a connection without a route of its own asks
for no work, so it shows as offline too; the script names it when it starts. A connection the server
refuses is named in the script's log and tried again every 5 minutes.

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

Moved to its own page: [5. When the app restarts](recovery-policy/when-the-app-restarts.md).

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
