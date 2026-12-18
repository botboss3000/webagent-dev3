---
status: open
summary: Legacy backlog. not_run for a call that ran; edits staling running checks; digest-less refusal; empty filtered search; clipped match lines; paged reads; models catalog fixture.
---

# Tool friction from session 9b12309b (removed catalog model fix, 2026-12-13)

Found while fixing issue entry 1 (broker task `tolerate-removed-catalog-models`).
Each item: verify against current source before fixing; line numbers drift.

## 1. `not_run` result for a call that later ran in the background

- **Status:** open
- **Category:** correctness of tool results, workflow friction
- **Symptom:** a `file_edit` (request_id `pin-removed-models-4`) returned
  `status: not_run` ("Requested but not run: the user sent a message before this call
  started ... issue the call again"). A background report then showed the same call
  finished `success` and changed the task digest. The re-issued edit was refused as
  `stale` (current digest `7eaa0c20…`).
- **Evidence:** reports r5, r6, r7 in this session.
- **Root cause (unknown):** the run loop classifies the call as not started while the
  tool worker had already taken it.
- **Code locations:** search the runtime for `Requested but not run`.
- **Proposed fix:** only return `not_run` once the worker has provably not taken the
  call. Otherwise return `running` with a `call_id`, and deliver the outcome as a
  background notice. Alternative: on a re-issue with the same `request_id`, replay the
  earlier receipt.
- **Acceptance:** a test interrupts a write mid-dispatch; the result is either
  `not_run` with no effect, or the real outcome. Never both.
- **Release lane:** Rust runtime release.
- **Pitfalls:** keep `no_effect: true` truthful; uncertain writes must never be
  advertised as safe to retry.

## 2. Edits that make a running check stale give no warning first

- **Status:** open
- **Category:** workflow friction
- **Symptom:** checks `eb648bae` (crate) and `73badf89` (test) ended `stale` because
  a later edit to the same task changed its inputs. The edit result warned only after
  it had applied (`warning: check … is running on this task; this edit makes its result
  stale`).
- **Evidence:** reports r9 and r12.
- **Proposed fix:** add the warning to the `build_work` skill's check section
  ("finish every edit before you start a check"), and return the running job's id in
  the edit result so the agent can cancel it. Optional: an edit flag that refuses while
  a check runs.
- **Acceptance:** guidance names the rule; the edit result carries the job id.
- **Release lane:** live-file lane (guidance); broker release for the flag.

## 3. Missing-digest refusal does not carry the current digest

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `file_edit` without `expected_inputs_sha256` was refused with
  "existing task writes require expected_inputs_sha256 from a task read or review",
  so getting the digest needed another call. The `stale` refusal already includes it.
- **Evidence:** report r3.
- **Proposed fix:** include `current expected_inputs_sha256 is <digest>` in this
  refusal too, as the stale refusal does.
- **Acceptance:** the refusal text carries the digest; a test asserts it.
- **Release lane:** broker / Rust, wherever the refusal text is raised.

## 4. Empty `file_search` with a `path` filter gives no hint

- **Status:** open
- **Category:** workflow friction, token cost
- **Symptom:** three searches in a row (`fn conflict` in `crates/modules/chat/host`, a
  regex in `crates/modules/models`) returned empty output with no explanation. The same
  query without `path` found `crates/host-core/src/error.rs:137`.
- **Evidence:** report r2.
- **Proposed fix:** on an empty result, say how many files the path filter matched and
  suggest dropping `path` or `regex`.
- **Acceptance:** an empty filtered search names the file count and the suggestion.
- **Release lane:** Rust (file tools).

## 5. Long matched lines clipped from the start, hiding the match

- **Status:** open
- **Category:** token cost
- **Symptom:** a search for `progress` in `config/web/chat/chat-footer.json` clipped
  line 2 so the matched word was mostly out of view (`…[line clipped]`).
- **Evidence:** report r11.
- **Proposed fix:** clip a long line around the first match position.
- **Acceptance:** a long line with a late match shows the match text.
- **Release lane:** Rust (file tools).

## 6. Search hits need several paged reads to see a small function

- **Status:** open
- **Category:** token cost
- **Symptom:** `message_admission.rs` was read in three pages to see `blocked_summary`,
  `explain_blocked` and its test, each of them found by search first.
- **Evidence:** report r8.
- **Proposed fix:** when the enclosing block of a hit is under about 40 lines, include
  it in the search result (bounded total).
- **Acceptance:** searching `blocked_summary` returns the function body.
- **Release lane:** Rust (file tools).

## 7. No platform-catalog fixture in the models crate

- **Status:** open
- **Category:** test coverage, workflow friction
- **Symptom:** testing `pin_model_plan` against published catalog entries needed the
  root test `platform_adoption_pins_independent_credentials_and_denies_rotation` in
  `src/runtime_tests/models_tests.rs`. `crates/modules/models` has no fixture that
  publishes a platform entry, so the exploration took 15+ calls (report r4).
- **Proposed fix:** add a `storage::fixtures` helper that drafts, credentials and
  publishes one platform entry. Then move the removed-model assertions into
  `models/src/runtime.rs` tests.
- **Acceptance:** a models-crate test pins a plan with a removed backup.
- **Release lane:** Rust (models crate).

Back to the [improvements README](README.md) and the [documentation index](../index.md).
