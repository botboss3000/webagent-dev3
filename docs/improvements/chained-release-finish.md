# Chained release finish after a passing check

Found 2026-12-13 in session "Phone view frames" (tasks `chat-view-frames`,
`chat-swipe-pair`, `chat-drawer-polish`, `chained-release-spec`).

## 1. `finish --if-checked`: release only on a full green check for the current inputs

- **Status:** proposed
- **Category:** workflow friction, release safety
- **Symptom:** a passing `check --check ui_test` never releases. The operator must
  run `finish` as a second, separate action, and the release then runs the UI
  fixtures again even though the same inputs just passed. In this session each
  release re-ran them (`8f8e0fde` 4.7 min, `5a9ebd42` 4.8 min, `e324a84e` 4.1 min
  of UI checks), and one release waited solely for the missing manual step.
- **Evidence:** `check` documents itself as "without deployment" and writes
  `last_check_job_id`; only `finish` sets `task.job_id`, so nothing follows a check.
  The release plan reported "No full ui_test check passed on this task's current
  inputs, so the release runs the UI tests first" even after a full pass, because
  the pre-finish checks in this session were `--ui-test` selections marked
  `partial: true`. Check `6025b17a` (partial, shell fixture only) and release
  `e324a84e` ran the same fixture file minutes apart.
- **Root cause:** verification (`check`) and release (`finish`) are separate
  operator actions with no admission path that reads the last check's evidence for
  the current inputs. That separation is deliberate (side effects, input binding),
  but the evidence already exists in the check job.
- **Code locations:** `build-service/buildctl.py` (`check` and `finish` parsers,
  `call`, `monitor`); `build-service/host.py` (`_release_plan`, check job
  scheduling, the `ui-test-evidence` reuse store); `build-service/README.md`,
  "Agent guide: releasing and monitoring".
- **Proposed fix:** `finish --if-checked` on the operator CLI (and the same option
  on the `build_work` finish action). It queues the release only when the task's
  most recent check job satisfies all of:
  - `status == completed`;
  - its result passed — Rust `test` passed, or `ui_test_result.status == "passed"`;
  - `ui_test_result.partial` is not true (a `--ui-test` selection never qualifies);
  - its `inputs_sha256` equals the task's `workspace_inputs_sha256` read again at
    admission, not when the check was queued;
  - the existing finish gates hold (owned task, applied patch, clean preflight).

  Otherwise refuse with the exact failing condition and the safe next call
  ("run `check … ui_test` again for these inputs", or "finish explicitly"). When it
  admits, the release plan reuses the check's evidence (same inputs, same fixture
  selection) and skips the UI stage, so the chained path is also faster than today's
  check-then-finish.

  **Alternatives considered.** (a) A local operator chain in
  `tools/broker-cycle.py`: rejected because it re-derives the broker's policy and
  drifts silently; the evidence and the lane decision belong to the broker.
  (b) Auto-finish on any passing check: rejected — partial checks and edits after
  the check would release bytes that never passed. (c) Do nothing: workable, but it
  keeps the release-time cost of re-running the fixtures and the manual step.
- **Acceptance:**
  - a broker test: with a full passed UI check for input hash H, `finish
    --if-checked` queues a release whose plan reports reused UI evidence;
  - a partial check, a failed check, a check for an older input hash, and no check
    each refuse, queue nothing, and name the next call;
  - a passed Rust `check test` qualifies the same way;
  - without the flag, `finish` behaves exactly as today.

- **Release lane:** broker (Python, `build-service/` with its `tests/test_*.py`);
  installed through the normal broker task workflow, no app image rebuild.
- **Pitfalls:** never let a partial check qualify, and bind the fixture selection
  as well as the inputs hash; re-read `workspace_inputs_sha256` at admission; keep
  the normal preflight and gate; never let a refusal look like a queued release.

## 2. The task monitor is silent when the task has a check but no release job

- **Status:** proposed
- **Category:** diagnosability, workflow friction
- **Symptom:** `buildctl monitor --task chat-drawer-polish` (and the local
  `tools/broker-monitor.py --task` wrapper) printed nothing and did not exit while
  a `check ui_test` job ran and completed. The operator was not woken and had to
  poll the check by hand; a 13-minute wait ended only with a user nudge.
- **Evidence:** `buildctl.py`'s `monitor` reads `own_task(task_id)` and loops on
  `task.job_id`, which only `finish` sets; with a check only, it pauses every
  `POLL_SECONDS` until the 3600 s timeout and exits 2. `inputs --task` shows the
  check separately as `last_check_job_id`. It also printed nothing at start, so the
  silence was indistinguishable from a queued release.
- **Root cause:** task mode is release-only by design, and it says nothing about a
  check job that exists but is not a release.
- **Proposed fix (either):**
  - when `task.job_id` is null and `last_check_job_id` names a queued or running
    job, follow that job and exit on its terminal state with a line that names it as
    a check; or
  - print one line immediately ("waiting for a release job; check `<id>` is
    running — follow it with `--job <id>`") and repeat it on a state change.
- **Acceptance:** a task with only a running check wakes the monitor when the check
  ends (or reports the check state at start), and the exit line is distinguishable
  from a release result; `--job` keeps its current semantics.
- **Release lane:** broker (Python test), as above.
- **Pitfalls:** a partial check must not look like release evidence; do not make a
  check's exit code mean "released"; keep `--job` exact.

Back to the [improvements README](README.md).
