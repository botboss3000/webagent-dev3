# Broker restart errors and repeat-guard holds

Found in session 18730e5f ("Chat Message Bottom Position"), reports r15 and r16.

## 1. `build_work` returns `outcome_unknown` while a broker install restarts the broker

- **Status:** open
- **Category:** diagnosability, workflow friction
- **Symptom:** During `host_admin broker_install` request `1f22d7aabec0b34d2f679989dca3f26b` (drain, stop, restart, health test), `build_work begin` and then `build_work status` both returned `error_kind: outcome_unknown`, "The tool failed before confirming its result; it may or may not have taken effect." The agent could not tell whether the begin had created a task.
- **Evidence:** After the install finished, `status broker_id=source-write-hints-refusal-only` returned "Unknown Broker ID", so the begin never reached the broker. Two calls were lost, and one later retry needed user approval (see item 2).
- **Unknowns:** Whether the Rust tool layer (`crates/modules/administration/host/src/tools.rs`) sees a connection refusal or a timeout. A refused connection means the call definitely never ran.
- **Code locations:** the broker socket client in the administration host crate; `build-service/host.py` drain and install path.
- **Proposed fix:** When the broker socket refuses the connection, or the broker is draining for an install, return `error_kind: not_started` (`no_effect: true`) with the text "Broker restarting for install <request id>; retry after its finish notice." Keep `outcome_unknown` only for calls that were sent and got no answer. Alternative: queue the call until the restart ends.
- **Acceptance:** A Rust test where the broker socket is unreachable gets `not_started`, not `outcome_unknown`.
- **Release lane:** Rust app build (build_deploy).
- **Pitfalls:** Never mark a call `not_started` once its request bytes were written.

## 2. The repeat guard holds retries of calls that were refused or never ran

- **Status:** open
- **Category:** workflow friction
- **Symptom:** The guard held a `build_work finish` retry, saying the earlier call (`call_968ed4be…`) "ended … with an unknown outcome". That call had returned a definite `error_kind: broker_rejected` ("Broker-only change is not installed…"). It also held the `begin` retry of `call_6aaa6b28…`, which the broker had no record of. The second hold required a user approval card.
- **Evidence:** In the same session the `finish` repeat needed `_repeat_of` and a reason; the `begin` repeat waited on approval as `bg_5c0c146c…`.
- **Root cause (assumed):** The guard treats any non-success result as uncertain, rather than holding only `uncertain: true` results.
- **Code locations:** the repeat guard in the runtime (search for "Possible duplicate, not run").
- **Proposed fix:** Do not hold a repeat when the earlier result had a definite failure kind (`broker_rejected`, `unsupported`, `not_started`). For an `outcome_unknown` call, let a read that proves no effect (such as "Unknown Broker ID" for that label) clear the hold without an approval card.
- **Acceptance:** A runtime test where a repeat after `broker_rejected` runs without being held, and a repeat after `outcome_unknown` is still held.
- **Release lane:** Rust app build.
- **Pitfalls:** Keep holding repeats after genuinely uncertain writes; see `roadmap/schema-aware-repeat-normalization.md`.

Back to the [improvement specs](README.md).
