# A queued broker job cannot say what it is waiting for

Status: proposed · Lane: broker (Python, `build-service/host.py`) + notice text · Found: 2026-12-13 session 18730e5f

## Symptom

Python check `feb553b2` (task `failed-release-current-reopen`, `python_tests` naming two
files) stayed in phase `queued_check` for about 52 minutes (created 1797172234, cancelled
1797175353) without starting. The user noticed first and asked whether it had stalled.

- `build_work status detail=phases` returned one entry, `{"phase":"queued_check","outcome":"queued","reason":null}`,
  and `next` said only "still queued. Do not poll status again".
- It gave no queue position, no jobs or resources ahead of it, no wait estimate, and no
  admission reason (slots, memory, claims, maintenance drain).
- The background notice promises word "if a stage runs slow or stalls", but that covers
  running stages only. A job that never leaves the queue sends nothing.
- The agent could not say if the wait was normal load, a stuck job ahead or a scheduler
  fault, so the only choices were to wait blind or cancel.

Cost: here, a 52-minute silent wait, a user prompt, and a cancelled check that must be
rerun. Every queued job hits the same gap when the broker is busy (34–37 open tasks this session).

## Proposed fix

1. **Queue reason on status.** For a queued job, `build_work status` (all details) adds a
   `queue` block: position, the blocking resource (`check slot`, `compiler memory`,
   `file claims`, `drain`), and the jobs ahead (job id prefix, operation, task label, phase,
   running time). Show other callers' jobs without their task labels to keep tasks private.
2. **Long-queue notice.** When a job stays queued past a threshold (configurable, e.g.
   10 minutes, then every 20), the owning session gets a background notice with the same
   `queue` block and the next steps: wait, cancel, or narrow the check.
3. **Stuck-ahead detection.** If the job at the head of the queue is waiting on a running
   job that has no progress for longer than its stall threshold, name that job in the
   notice as the probable blocker, so an administrator can act.
4. Update the `build_work` skill: "queued" names its reason in `queue`; there's no
   need to poll.

## Shipped part: the whole queue held by an uncertain release

Found 2026-12-13 after this spec was written. Its own release (`cc60768e`) and check
`d4f63acb` sat queued for about an hour with no reason because release `6c749763`
(`build_deploy`, task `remove-tier-model-lists`, another in-app session) lost its host
authorization during `checking_api` after its containers were already replaced. It ended
`uncertain` and, unadopted, held the whole queue (`_start_next` admits nothing while
`_unresolved_releases()` is non-empty). `finish` still accepted new work, and the only
place that named the hold, the UI publication refusal, never ran. The operator found it in
the job receipts, confirmed the live containers ran its images, and adopted it; the queue
moved at once.

Shipped in broker task `queue-held-visibility` (job `7504b40b`):

- every queued job's `waiting_reason` names the holding release (job, task, owning
  session) and the reconcile call, and the reason is dropped when the hold clears;
- `finish` and `check` replies carry `queue_held_by`; `maintenance` `status` returns
  `held_by` with `serving` (the release's images are the ones running now);
- any administrator may reconcile another session's holding release, only with that
  call's approved host lease, and the broker leaves a board note on the release's task.

Items 1–4 above remain open for ordinary queue waits.

## Acceptance

- Broker test: with one check slot held by a running job, a second job's status carries
  `queue.position == 1`, `queue.reason == "check slot"`, and the running job's id.
- Broker test: a job queued past the threshold emits exactly one long-queue notice per
  interval, naming the same fields; a job that starts before the threshold emits none.
- Another user's job appears in `queue` without its task label.

Back to the [index](../index.md).
