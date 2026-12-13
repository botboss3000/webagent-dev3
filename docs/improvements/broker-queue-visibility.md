# Broker queue visibility

Found 2026-12-13 in session "Pinned Session Circle Rendering Bug" (task `shared-session-avatar`).

## 1. A queued check never says what it is queued behind

- **Status:** open
- **Category:** diagnosability, workflow friction
- **Symptom:** `build_work check ui_test` job `e0a7fa66-ca05-4c6c-8198-73eac353d498` stayed `queued` (phase `queued_check`) for about 30 minutes and was cancelled before it ran. Its `status` showed `execution_observation.reporting: "unavailable"`, an empty `execution_history` and no blocker. The host was idle (CPU pressure 0.06, memory 0.0), and `reservations` showed the task `owned` with `blocked_by: []`.
- **Evidence:** the same task had a queued patch (`sess-avatar-index-1`, `docs/index.md`, `fits: true`) left unapplied after an `ownership_conflict` against the orphaned task `doc-chat-scrolling`.
- **Unknowns:** whether the pending queued patch, a broker scheduler gate or something else held the check. This is not verified.
- **Code locations:** the broker's job status builder and its check scheduler (search for `queued_check` and `execution_observation`).
- **Proposed fix:** a queued job's status names its gate, for example `queued_behind: {kind: "pending_patch" | "claim" | "capacity" | "slot", detail}`, plus the time queued. If a pending queued patch blocks a check, refuse the check at start with that reason instead of queuing it silently.
- **Acceptance:** a test queues a check under each gate, and status names that gate.
- **Release lane:** broker (Python, with `tests/test_*.py`).
- **Pitfalls:** do not poll. The reason belongs in status and in the stall notice.

## 2. `build_work resources` returns about 97 KB

- **Status:** open
- **Category:** token cost
- **Symptom:** `build_work action=resources` returned 97,626 bytes, mostly finished phase history across many tasks, and the result was cut. The useful part was the host summary (CPU, memory, pressure).
- **Proposed fix:** by default return the host summary, running and queued phases only, and counts. Put finished history behind `detail=phases` with `limit` and `offset`.
- **Acceptance:** the default result is under 4 KB on a busy host, and the history is still reachable.
- **Release lane:** broker (Python test).
- **Pitfalls:** keep the queued phases, since they answer "what am I waiting behind".

## 3. A closed task's stale hold on `docs/index.md` blocks every doc's index-row update

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `file_edit` of `docs/index.md` (only one row's date) was refused with `ownership_conflict`. The blocker was `doc-chat-scrolling`, `state: orphaned`, whose own session said it had closed after adopting release `cf439533`. Every doc change must update its index row, so one stale hold on `docs/index.md` blocks all doc work.
- **Proposed fix:** release a task's claims once its release is adopted and it is closed or orphaned. Alternatively, let `docs/index.md` row edits merge as non-conflicting line edits instead of taking a file claim.
- **Acceptance:** after a task closes, another task can edit `docs/index.md` at once, and a test covers it.
- **Release lane:** broker (Python test).
- **Pitfalls:** never drop the live claims of a task that is still editing. Related: [broker-reservation-awareness](broker-reservation-awareness.md) item 4 (release driven by whether the owner can be reached).

## 4. `finish` returns `not_submitted` with no cause or next step

- **Status:** open
- **Category:** diagnosability, workflow friction
- **Symptom:** right after check `675b870f` passed, `build_work finish` (task `shared-session-avatar`, digest `ac14ae66…`) returned `{"status":"not_submitted","reason":"Task remains open; no build was submitted"}`. `status` then showed the task `open` with `job_id: null`, `busy: true`, and no finish attempt in `release_attempts`. An identical finish sent with `_repeat_of` was admitted at once and released as job `78281e01`.
- **Root cause (partly verified):** the text comes from `build_result` in `crates/modules/engine/src/runtime/recovery.rs` (near line 631). It runs on the recovery path when the pending finish has no `job_id`, so the broker never admitted the finish. Why it was not admitted is unknown; `busy: true` suggests the broker was busy.
- **Proposed fix:** carry the broker's admission refusal (busy, claims, digest) into the result, and add the safe next step: "Nothing was built; status shows no release attempt, so finish again with the same digest."
- **Acceptance:** a Rust test of `build_result` with an open task and no job id checks that the result names the next call.
- **Release lane:** engine crate (Rust, `check test`).
- **Pitfalls:** say "retry" only when `release_attempts` has no new entry, never for an uncertain finish.

Back to the [improvements README](README.md).
