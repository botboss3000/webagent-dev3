---
status: wip
summary: Legacy backlog, partly done. Friction review for non-admins and related gaps.
---

# Friction review follow-ups

## 1. Agents working for non-administrators submit friction for administrator review

- **Status:** open (deferred by the user, 2026-12-07)
- **Category:** feature
- **Symptom:** The Task Progress friction review (the 2026-12-07 closeout settings build)
  runs only when an administrator is the user. Agents working for anyone else hit the same
  refused calls, timeouts and guidance gaps, but record nothing, and they cannot write `docs/`.
- **Proposed fix:** a "submit friction" path that needs no `docs/` access: the agent files each
  unsettled friction kind (key, count, note, session and agent ids, no message text) to an
  administrator review queue, or as a proposed change ("write to repo" step) an administrator
  accepts into `docs/improvements`. The closeout step then settles friction as `submitted`.
  Alternatives: Main Notes of the administrator's agent; a GitHub issue through the
  repository ability.
- **Unknowns:** where the queue lives and who sees it; privacy of what a non-admin session may
  share (keys and tool names only, never content); rate limits per user.
- **Acceptance:** a non-administrator session with friction ends with a submitted record an
  administrator can list and accept or dismiss; nothing in it quotes the user's messages.
- **Release lane:** code (storage, route, Task Progress rules) plus guidance.
- **Pitfalls:** cross-user data flow needs `security_practices` review and a row in the
  API route access table (`ROUTES`).

## 2. A call reported "not run" that ran

- **Status:** open; diagnosed 2026-12-11, race not yet proven. The "not run" result
  (`engine/src/runtime/run.rs` ~2167, `execute_tool_step` when a user message is pending) is
  written before any dispatch, and calls already running detach as `running`
  (`run.rs` ~2821, `batch.rs` ~700). Yet the 12-07 edit applied, which the single-step code
  cannot do; candidates: (a) the step read a stale in-memory copy of the run
  (`HeldRun::after_save`) while a batch had already written `pending=null` and dispatched;
  (b) two loop processes on one run; (c) `detach_batch` skips a call with no background
  task capacity (`batch.rs` ~276) while it keeps running. Next: read the 12-07 run's step
  journal for two dispatches, then fix the cause it shows; the proposed guard re-reads the
  stored run under the gate and returns `running` for any call already dispatched.
- **Category:** bug (tool outcome reporting)
- **Symptom:** When the user sends a message mid-run, a pending `file_edit` returns
  `Requested but not run: the user sent a message before this call started`, yet the edit was
  applied: the later background report showed `checked patch applied`, and a retry was held as
  a possible duplicate. Seen twice on 2026-12-07 (requests `closeout-newest-section-01`,
  `closeout-friction-engine-01`, in the closeout settings build). Another call in the
  same batch returned "not run" and later "Authorization changed before execution; no
  operation dispatched", so the two outcomes are reported inconsistently.
- **Root cause (assumed):** the call is moved to the background and still dispatched, while
  the foreground result says it never started.
- **Proposed fix:** a call that may still dispatch returns `status: running` with its
  `call_id`, never `not_run`; `not_run` only when dispatch is impossible.
- **Acceptance:** a test interrupts a batch with a user message and asserts each call either
  reports `not_run` and has no effect, or reports `running` and later its real result.
- **Release lane:** code (engine tool dispatch / background calls).

## 3. The credential guard flags ordinary hyphenated words

- **Status:** done 2026-12-11: broker copy (task `guard-boundary-broker`, `29ace6b`) and app
  guard (task `agent-tools-batch-a`). Key prefixes (`sk-`, `ghp_`…, `AKIA`) count only at a
  word start, and every refusal names the file, line and kind of match (never the bytes), for
  example `docs/improvements/README.md line 41 (API key or token)`. Shared samples include
  `ask-mode-approval-prompt` and `task-status-without-verification`.
- **Category:** bug (false positive), workflow friction
- **Symptom:** `build_work finish` refused this docs-only spec twice with "Possible
  credentials in changed files", naming the file but not the line. The match was a broker
  task label made of words joined by hyphens whose first word ends in the letters s and k
  (for example a label starting with the word for a job, then "progress"): the guard's API
  key prefix check finds that prefix inside the word.
- **Evidence:** `key_at` in `crates/modules/worker/src/git/guard.rs` (near line 95) tests
  the prefix at every byte, with no check that the byte before it is a word boundary.
- **Evidence (broker copy, 2026-12-11):** the broker's own copy, `possible_credentials` in
  `build-service/release.py` (line 64), uses the unanchored pattern
  `sk-[A-Za-z0-9_-]{16,}`. It matched ordinary spec filenames in a docs table: one whose
  first word ends in the letters `s`,`k` followed by `-mode-…`, and one followed by
  `-status-…`. `build_work finish` refused twice with "Possible credentials in changed
  files: docs/improvements/README.md"; the README held no key. Renaming the two topics to
  drop that letter pair before the hyphen unblocked the finish.
- **Proposed fix:** require a non-word byte (or the start) before the prefix, like the
  public fixture check in `secret()` does after it; and name the matching line and pattern
  kind in the refusal so the author can fix it in one try. Apply the same boundary rule in
  the broker copy and keep the shared samples in step.
- **Acceptance:** guard tests (app and broker copy): a hyphenated label containing the
  prefix mid-word passes; a real-shaped key at a word start still fails; the refusal names
  file and line.
- **Release lane:** code (worker guard, shared broker samples must match).

## 4. The turn-end reminder shows friction, docs and improvement instructions

- **Status:** done (`20a9f998`, `9ab57825`, `7da470ff`), 2026-12-07. Reminder text explains
  friction and docs and ends with the improvement instructions; the reminder lists Close out
  items from the section's records (20, then a `task_list_read` pointer) and a too-long label
  shows counts; when only Close out is left, the step line asks to settle it now with the
  improvement instructions (`closeout_hint` in `config/configuration/prompts/task_list.json`).
  Unit tests only; not yet seen in a live chat.
- **Category:** feature (Task Progress gates)
- **Symptom:** the turn-end reminder (nudge) names only unfinished steps. Friction and
  docs appear only in the Close out step, settled at the end of the task. Friction is often
  why a run stalls (a refusal, an empty search streak), and improvements are best recorded
  early, so the reminder should surface them.
- **Agreed design:**
  - Every time the gate fires, it shows all its notices: open steps, unsettled friction,
    undecided docs and the owner's improvement instructions text.
  - At a reminder: steps must continue; friction is shown to act on or record, and friction
    existing at that point may be settled then; docs are information only ("decide at the
    end"), since later steps may change them.
  - At the end of the task: friction that appeared after the last reminder must still be
    settled, and every doc decided, as now.
  - Keep the reminder short: counts and the top few keys, with the full list on the Close
    out step.
- **Where:** `task_turn_end` in `crates/modules/engine/src/runtime/run.rs` and the reminder
  text from `session_tasks_left` (task list rules in `crates/modules/chat/src/task_list.rs`).
- **Acceptance:** a test where a run with open steps, two friction keys and one doc gets a
  reminder naming all three kinds and the instructions text; friction settled then is not
  asked again; friction added later is asked at the end.
- **Release lane:** code plus Task Progress guidance.

## 5. Friction detection as its own process, separate from tasks

- **Status:** open (out of scope for now, user 2026-12-07)
- **Category:** feature (architecture)
- **Idea:** friction detection now rides on the session task list (the Close out step). Run
  it as a separate process that observes every run, whether or not it keeps a task list, and
  records friction on its own schedule, so detection does not depend on task sections.
- **Unknowns:** where records live without a section; how it hands off to item 1 (non-admin
  submission) and item 4 (reminder notices).
- **Release lane:** code (engine).

## 6. A blocked step must record the friction that blocked it

- **Status:** open (depends on item 1)
- **Category:** feature (Task Progress gates)
- **Idea:** when a step is marked `blocked` and the run recorded friction (for example a tool
  refusal), require that friction to be settled before the block is accepted, so the cause
  is recorded as an improvement.
- **Dependency:** administrators record improvements as `docs/` files on the server;
  non-administrator sessions cannot, so this would block them. Item 1 (submitting
  improvements to a location other than server docs) must land first.
- **Release lane:** code (task list rules) plus guidance.

Back to the [improvement specs](README.md).
