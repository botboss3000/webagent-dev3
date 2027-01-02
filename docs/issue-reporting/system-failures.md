---
title: "System failures"
status: living
summary: "System failures, a part of Issue Reporting"
index: false
covers: crates/modules/issue_reporting/**, abilities/*/issue_reporting/**
---

# System failures

Part of [Issue Reporting](../issue-reporting.md).

Failures nobody files by hand reach the tracker through the same `file_detected` intake
(`crates/modules/issue_reporting/src/system.rs`).

**Whose failures count.** One rule, `system::counts`, decides at filing time:
- the app's own work (no account involved) and an administrator's own turns (in a chat they own)
  always count; an administrator writing in someone else's chat counts like any account, by the
  rule below;
- another account's work counts only while that account has Issue Reporting on through an agent
  it owns, saved on for the owner level (`crates/store-host/src/issue_consent.rs`). Where the
  agent is known (failed runs, provider errors, uncertain actions, a run's log lines) it must
  own that agent; where it is not (HTTP 500s, request log lines) any agent it owns will do.
  Members and visitors of someone else's agent, and guests, are not counted: the owner's
  choice is not their consent. Turning the ability off stops counting at once, including
  failures queued but not yet filed. A failure that cannot be matched to an account, or whose
  ability state cannot be read, is not counted.
- Failed calls and tests of a person's own Custom provider ([model providers](../model-providers.md))
  are never filed, whoever's they are.
- Nothing about the account is stored: it stays in memory until the filing decides, and every
  entry and occurrence is the system's (`created_by` `system`, no chat id). The ability's
  description on the Abilities page says this before it is turned on.

The failing code calls
`system::report`, which only puts the failure on a bounded in-process queue (256 distinct keys;
a repeat only counts, new keys past it are dropped), so filing never blocks or fails what failed.
One task per process (API and each loop, `system::spawn`) wakes every 5 minutes, asks the rule
once per owner, groups the queue by key and files each key once, with its count as evidence
(at most 50 keys a pass; the rest wait). Lines logged by the filing task itself are not counted,
and a failed filing is dropped. Every key opens an entry at once (`AtOnce`), except an error log
line or a browser script error, which opens on its second sighting within 7 days (`ON_REPEAT`); repeats count on it as above.

| Source | Where it is noticed | Key | Priority |
|---|---|---|---|
| A run that ends `failed` | `save_run` in `crates/store-host/src/store.rs`, once per failure (`failure_filed` on the run) | `run failed: <phase>: <cause of its error>` | high |
| Model unavailable, protocol error | `model_failure` in the engine's `failure.rs` | `model provider <id>: model_unavailable: <reason>` (a fixed phrase, for example `model not found`) / `protocol`. Not filed: a bridge whose own program is not running (a computer that is switched off) | normal |
| Temporary provider errors | same, counted per provider per clock hour in each process (each loop counts its own) | `model provider <id>: temporary errors over 20 an hour` | normal |
| An error log line, on its second sighting within 7 days; warnings are never filed | `system::LogCounter`, beside the log output | `log ERROR in <file> (<the event's field names>)`: names fixed in the code, so a release moving the line keeps the entry. The message is formatted text that can hold values, so neither it nor any field value is read. Two errors of one file are told apart by line as sightings (`Detected.sighting`), so they do not open the entry together. Each occurrence keeps `file`, `line` and `commit` (the live checkout's HEAD when filed), and its evidence says how to read the line: `git show COMMIT:FILE, line N`, or the next commit that changed the file when the release was committed after it | normal |
| An HTTP 500 answer to a signed-in account | `file_server_errors` in host-core `error.rs` | `HTTP 500 <METHOD> <route template>: <error type>` | normal |
| A script error in a signed-in app page | `web/boot/boot.js` keeps file, line, column and a standard error name (never the message, stack text, page address or browser), the same file and type once, at most 5 per page load; `web/shell/script-errors.js` sends them once the page knows the person is signed in (none when signed out or a guest) to `POST /api/v3/diagnostics/script-errors` (signed in, CSRF, 1 KB body, fixed fields, 30 per account per hour; the file must be one the running release serves, other types become `Error`) | `script error at <file>: <type>` (line and column only in the occurrence pointers) | normal |
| An action that settles uncertain (not a remote MCP tool's own error reply, `remote_error`) | `notify_uncertain` in `crates/store-host/src/actions_ledger.rs` | `action uncertain: <tool>` | high |
| A failed dependency scan, failed nightly tests | the supply-chain and opt-in test watches, whatever the alert settings | `dependency scan failed`, `nightly tests failed: <tests>` | normal |
| A problem of the host's protected copy of account events, or no good run for an hour | `check_audit_copy` in the supply-chain watch, whatever the alert settings; `webagent_administration::audit_copy` | `protected copy of account events: <fixed words>` | normal |
| A provider test that failed because of the provider or its settings file ([model providers](../model-providers.md)), whoever tested; the entry has no account, only how many people met it | `crates/modules/models/host/api/provider_test.rs`, at once; a later passed test resolves the provider's entries (`settle_detected`) | `provider test <id>: <cause>` | normal |
| A run of failed broker starts that ended in a good start | the supply-chain watch reads the broker's `broker_failures` (dashboard feed) every 30 minutes and soon after the app starts; `webagent_administration::broker_failures` | `broker start failed: <most frequent exception type at file:line>` | high |
| A release that failed on the broker's own side (not compile, test, check or audit results) | same | `broker release failed: <operation> at <phase>`, then `: <exception type> at <file>` when the broker names it | normal |
| A build auditor run that ended without a result | `file_failed_run` in `crates/modules/administration/host/api/audit_watch.rs`, at once | `<auditor>: run failed: <reason>`; a stop because the model is unreachable goes to the one shared place `build auditors: model unreachable` with no cause, so one outage is one entry (#448); a stop because its account reached the provider's usage limit goes to `build auditors: model usage limit reached` in the same way (#499) | normal |
| Three reads of that feed in a row with no answer, once until one answers | same | `broker not answering` | high |

**Log lines are default-deny.** A line counts only when the work that logged it is marked:
a request (its signed-in account), a run (`system::with_owner` around each run's task in the
loop scheduler, named again at each step) or a system service (`system::system_task`). Marked
system services: the loop heartbeat, slot counters and memory release; the API's storage
cleanup, tool-use totals, loop stall watch, host and production watches, build audit watch, supply-chain watch,
memory watch and release, browser folder sweep and the administrator watch. Unmarked, so their
lines are not counted: the API's notification relay, mail, tier-end and widget-trial
services; the loop's naming, reasoning cleanup, manager, modules, background and keep-alive services, and tasks a
run spawns for itself (its lease watcher included).

Cancelled, stopped and paused runs, quota errors, a check's own failing tests and compile
errors are not filed. A run already `failed` before this intake shipped is filed if it is
saved again. Log lines are keyed by code location only: their text can hold user
content. The 500 log line of `error.rs` is not counted twice; its request is filed by route. The error type is the database or I/O cause, `broker call failed: <stage>/<code>` for a broker call that got no answer (`BrokerUnreachable`), or `not a database or I/O error`. A Builds page read that gets no broker answer (an install restarting it) answers 503, not 500, so it is not filed (#403).

**Daily cap.** At most 20 new detected entries open per UTC day (`DAILY_DETECTED`); past it,
each new cause is counted on one entry, `intake overflow: new detected entries over the daily
cap`, whose occurrences name the cause. High-priority causes (failed runs, uncertain actions)
have their own cap of 20 and their own overflow entry (`HIGH_OVERFLOW_KEY`), so a serious
failure never counts against, or folds into, the other one. Causes with an entry still count
there.

Each broker item is filed at most once (it is queued in memory, then marked filed): the filed ids (newest 64) are kept in the memory row
`broker_failures_filed`, so a restart does not file them again. The first read that answers only remembers what is already listed; a read with no answer never counts as that one. A release's entry is keyed by operation, phase, kind and, when the broker names it, the exception type and file that failed (not the line, which moves with every broker release), so repeated jobs with one cause count as occurrences on one entry; the job id, task and full reason are kept as occurrence pointers; the memory row remembers each job id. A broker without the field gives nothing to file
(build-service/README.md "Broker failures").

**Not filed yet.** Failed systemd units other than the broker: the app cannot see them without new host access.
