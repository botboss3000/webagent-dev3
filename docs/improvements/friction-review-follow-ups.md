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

- **Status:** open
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

- **Status:** open
- **Category:** bug (false positive), workflow friction
- **Symptom:** `build_work finish` refused this docs-only spec twice with "Possible
  credentials in changed files", naming the file but not the line. The match was a broker
  task label made of words joined by hyphens whose first word ends in the letters s and k
  (for example a label starting with the word for a job, then "progress"): the guard's API
  key prefix check finds that prefix inside the word.
- **Evidence:** `key_at` in `crates/modules/worker/src/git/guard.rs` (near line 95) tests
  the prefix at every byte, with no check that the byte before it is a word boundary.
- **Proposed fix:** require a non-word byte (or the start) before the prefix, like the
  public fixture check in `secret()` does after it; and name the matching line and pattern
  kind in the refusal so the author can fix it in one try.
- **Acceptance:** guard tests: a hyphenated label containing the prefix mid-word passes;
  a real-shaped key at a word start still fails; the refusal names file and line.
- **Release lane:** code (worker guard, shared broker samples must match).

Back to the [improvement specs](README.md).
