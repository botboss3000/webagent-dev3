---
status: wip
summary: Legacy backlog, partly done. Bridge grep, digest races, broker refusals and closeout.
---

# Tool friction from session 4eb24b9d

Tool problems the agent in session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84` (2026-12-11) hit
and settled as "expected" or never recorded (see
[agent-follow-through](agent-follow-through.md) item 2). Evidence below comes from that
agent's own replies (turns 71, 85, 117) and its tool turns; the raw native-tool results were
not re-read, so items 1 and 2 need their reproduction step before a fix.

## 1. Native `grep` refused in a non-interactive bridge run

- **Status:** prompt fix released 2026-12-12 (job `73e91fa1`: `OPENCODE_PROMPT` names the
  refused native tools and the WebAgent file tools to use instead); not yet checked live
  with a free OpenCode model. The per-client prompt rework stays open in
  [bridge-client-prompts](bridge-client-prompts.md). It was an OpenCode run, not Claude
  (Claude bridge runs get only `--tools Read`): `opencode_config` in
  `tools/harness-bridge/harness-bridge.py` (~line 610) sets the model's own tools to "ask"
  for free `opencode/` models ("deny" for paid ones), and a headless run cannot answer
  "ask", so every `grep` is refused. `OPENCODE_PROMPT` says "Never use your other tools"
  without naming them.
- **Category:** bug or guidance gap (bridge models)
- **Symptom:** the agent, on a bridge model with native tools, ran native `grep`; it was
  rejected with "permission requested: external_directory …; cannot ask the user for
  permission" (agent's quote, turn 85), so it fell back to `file_search`. A similar refusal
  of native directory and glob tools appears in bridge check session `8cab0aa9`.
- **Unknowns:** whether native file tools are meant to be off for bridge runs (then the
  model should not be offered them, or its guidance should say to use `file_search`) or
  meant to work inside an allowed directory (then the bridge's permission config is wrong).
- **Code locations:** the bridge client's permission config for OpenCode runs; search the
  bridge module for `external_directory`.
- **Proposed fix:** decide which; either remove native file tools from bridge runs'
  tool list, or allow them read-only inside the session workspace and `/code`.
- **Acceptance:** a bridge run asked to grep a source string either succeeds with native
  `grep` or is never offered it; no "cannot ask the user for permission" refusal.
- **Release lane:** code or bridge config.
- **Pitfalls:** do not widen native tools beyond read-only and the allowed roots.

## 2. Parallel `file_edit` calls on one broker task fail on a stale digest

- **Status:** done: the base skill (release `cb3cec53`) says writes to the same broker
  task are never independent; the stale-digest refusal (`build-service/host.py` ~6559)
  already names the current digest. The `recover` hint (`build-service/scheduler.py` ~79)
  already says `take_over` needs no revision or epoch.
- **Category:** workflow friction, guidance gap
- **Symptom:** two `file_edit` calls sent in one step to the same broker task both carried
  the same `expected_inputs_sha256`; the first applied, the second was refused as stale and
  had to be resent with the new digest (agent's account, turns 71 and 117).
- **Root cause:** by design every write changes the digest; the `file_edit` skill already
  says "send task writes one at a time". But the base skill says "Send independent tool
  calls together in one step", and the agent treated two edits as independent.
- **Proposed fix:** (a) base skill: add "except writes to the same broker task, which go one
  at a time or as one `edits` call"; (b) the stale-digest refusal names the new digest and
  says "resend with this digest, or batch edits to one file with `edits`". Alternative: the
  broker applies a stale write when it touches different files than the write that moved
  the digest (rebase), which removes the race.
- **Acceptance:** guidance updated; a test sends two edits to different files with one
  digest and gets either both applied (rebase) or a refusal naming the current digest.
- **Release lane:** live guidance; rebase option is code (broker).

## 3. Small slips, assessed

Recorded for completeness; each refusal already named the fix, so no change is proposed
unless they recur:

- `file_edit` called with no `old_text`/`new_text` (turn 26): refusal "requires an existing
  file and nonempty old_text plus new_text" was clear.
- Reused `request_id` across different edits: agent error.
- Assumed `docs/improvements/index.md` exists: the index is `docs/improvements/README.md`
  (and `docs/index.md` for all docs); agent error.
- `build_work recover` without `expected_revision`/`expected_epoch` (r17, turn 123): the
  refusal named both values. The agent's draft wanted it to also suggest `take_over` for an
  orphaned task; worth one hint line if it recurs.
- Private-draft `file_search` with `regex` (r19, turn 152): the refusal says only published
  source takes regex; clear.

## 4. Broker friction found while writing these specs (session 3a2ceb73)

- **Status:** 4a done (release `f5079b66`: the `begin` refusal names `broker_id: "new"`);
  4b (claims_granted notice) open
- **Category:** workflow friction (broker refusals and notices)
- **a. `begin` refusal names no working call.** With task `session-review-reading-spec`
  selected, `build_work begin` with a new label and summary was refused with "Broker work
  summary changed; select new work explicitly". The working call was the same `begin`
  plus `broker_id: "new"`. Fix: the refusal says exactly that.
- **b. "claims_granted" notice while the queued file was still blocked.** The claim wait for
  `session-review-reading-spec` ended `claims_granted` and said the queued
  `docs/improvements/README.md` edit was not applied (stale digest). Re-sending the edit
  with the named digest was then refused again as an ownership conflict: README was still
  held by `bw-review-digest` (and `held-write-watch` queued). So the notice reported a grant
  for a file the task did not hold. Unknown: whether the grant covered only the task's other
  files. Fix: the notice lists which requested paths were granted and which are still
  blocked, and does not say granted while a queued path is blocked.
- **Acceptance:** a test with two tasks contending for one file: the second task's notice
  names the still-blocked path; a `begin` refusal with other work selected names
  `broker_id: "new"`.
- **Release lane:** broker (`build-service/host.py`) plus `tests/test_*.py`.

## 5. A failed release could not be diagnosed with the tools offered (session 3a2ceb73)

- **Status:** open
- **Category:** workflow friction, build reliability
- **Story (task `not-run-resume-text`, a two-line wording change in `run.rs` and `parked.rs`):**
  release job `59c501a8` failed on an unrelated test,
  `api::chat_sessions::session_list_page_tests::session_list_pages_in_main_chat_pin_activity_order`
  (panic in `crates/modules/chat/host/api/sessions.rs` near line 1255; message cut to "t.").
- **a. Notice said "the task stays open"; the task was closed (r13).** The follow-up
  `check` was refused "Open isolated task required"; `status` showed `status: closed` with
  guidance "reopen or abandon the task before another release". Fix: a failed-release notice
  states the real task state and names `build_work reopen` when it is closed; the refusal
  names `reopen` too.
- **b. The repeat guard held the retry of a refused call (r14).** After `reopen`, the same
  `check` was held as a possible duplicate "with an unknown outcome", although the first call
  was refused before anything ran. Fix: a call refused at validation (`missing_argument`,
  `invalid_arguments`, no job created) does not count as a possible duplicate.
- **c. Filtered `check=test` matched no test (r15).** Job `d6ff6f8e` failed "The test filter
  matched no Rust test" for the exact name the release reported. Verified: releases run
  `cargo test --workspace` (`build-service/executor.py`, `test_selection` near line 2146),
  but the filtered check runs `cargo test --locked --offline <filter>` without `--workspace`
  (`check` near line 1565). Assumed (not verified): that scope difference is why the test was
  not found. Fix: the filtered check uses `--workspace`, matching the release; the
  no-match message lists the packages it ran.
- **d. Unrelated test failure blocked an unrelated change (r12).** Unknown whether the test is
  flaky under full-suite load or was broken in the base; published `sessions.rs` changed size
  (68979 to 70486 bytes) between reads, so another session may have fixed it. The failure
  message was cut to "t.", which hid the assertion. Fix: keep the full panic message (both
  sides of a failed `assert_eq!`) in `failure_line`.
- **e. Oversized results (r16, r17).** `build_work status` with a `job_id` returned 8445
  bytes (limit 8192) to answer "what failed"; `file_search` clipped a long matching line before
  the matched text. Fix: job status defaults to a summary (status, failure_line,
  failing_tests, log tail), with the existing `detail` sections for the rest; `file_search`
  shows the window around the match on long lines.
- **Acceptance:** broker tests: a failed release's notice names `reopen` when closed; a
  filtered check finds a test in a non-root workspace crate; engine test: a refused call
  is not held by the repeat guard.
- **Release lane:** broker (`build-service/host.py`, `executor.py`) plus `tests/test_*.py`;
  the repeat guard is engine Rust.

## 6. Resolving a docs promotion conflict (session 3a2ceb73)

- **Status:** 6d partly done (release `4a933ec5`: a closed task whose adopted release kept
  a checkout conflict can be abandoned to free its claims); 6a-c open. Still seen
  2026-12-12: task `session-review-specs-redo` could not finish (`synchronize` returned the
  same report, `host.py` ~8935; `proceed` repeats the conflicted promotion) and was
  abandoned for `session-review-specs-current`.
- **Category:** workflow friction, token cost
- **a. Conflict report has no diff (r20).** `finish` on `session-review-reading-spec` answered
  `needs_decision`, then `needs_synchronization`, naming only `docs/improvements/README.md`
  (`promotion_conflict: true`). Choosing `synchronize` changed nothing; the working path was
  to page the draft and the live file (4 reads) and edit the draft to hold live plus the
  change. Fix: the conflict reply carries a bounded draft-vs-live diff of each conflicting
  file, and says that `synchronize` means "edit the draft to hold live plus your change".
- **b. Reread detector counts different sources (r19).** Reading the same range of the draft
  (`broker_id`) and of published source was flagged "same range reread". Fix: key the
  detector on source (draft task or published) as well as path and range.
- **c. `build_work` skill is 19 KB (r18).** Loading it to learn the sync decision returned
  19786 bytes. Fix: move rarely used sections (production releases, dependency bases,
  reconcile, ownership cleanup) into `tool.json` hints or a selectable skill.
- **Release lane:** broker (`build-service/host.py`) and the reports detector (engine); the
  skill split is a live file.

## 7. More tool friction from session 3a2ceb73 (2026-12-12)

- **Status:** open
- **Category:** workflow friction
- **7a. Empty `file_search` gives no lead (Improvement Report r30).** Three searches in a
  row in `build-service` (`sync_decision == "proceed"`, `sync_decision == "synchronize"`
  and a third variant) came back empty with no hint; the code used other quoting. Fix: an
  empty literal search names near matches (same words, other quoting or spacing) or
  suggests `find`. Acceptance: a test where a quoted literal misses and the result lists
  the near match.
- **7b. Published `file_read` of a missing file names only the basename (r32).**
  `file_read` `docs/improvements/agent-follow-through.md` without `broker_id` returned
  `[Errno 2] No such file or directory: 'agent-follow-through.md'` while the broker task
  base had the file. Fix: the error names the full path and which source it read
  (published or a task draft) and suggests `broker_id` when an open task of the caller has
  the file. Acceptance: a test for that message.
- **7c. False "no longer fits" board notes.** While `session-review-specs-current` was
  queued, the broker posted two notes (`872b7ffcc123`, `957914fcafc9`) saying release
  `f5079b66` changed `docs/improvements/draft-is-not-completion.md` "in or next to the
  patched lines", and asked for a corrected patch. The published file was byte-identical
  to the base the patch was made on (47 lines, sha `a5a50bd6…`), and `f5079b66` changed
  broker files only. The resent patch got the same note; when the claim was granted the
  broker applied the queued patch unchanged. Fix: compute fit against the file's content
  hash, not the list of releases since the base, and name the changed lines in the note.
  Acceptance: a broker test where an unrelated release lands while a patch is queued and
  no note is posted. Lane: broker (`build-service/`, python_test).

## 8. Host Admin requests with an unknown outcome and no notice (session 3a2ceb73)

- **Status:** open
- **Category:** bug, workflow friction
- **Symptom (2026-12-12):** three `host_admin` `request` `file_write` calls (paths under
  `/home/ar/webagent-dev3/code/docs/improvements/`, 4-13 KB of content) each returned
  `error_kind: outcome_unknown` with no request id. The user approved three requests on the
  Host Admin page, but no background notice reached the chat, although the `host_admin`
  skill says "a background notice wakes this chat when it is decided and finished". A
  later read-only `status` call did get its notice. The files were still missing
  afterwards. The user had to ask "do you not get notices automatically when they get
  approved".
- **Likely cause (not verified):** `HostHelper.check` in `build-service/host_helper.py`
  (~line 195) refuses any path outside the host profile's `editable` list, which defaults
  to `/etc/webagent/*`, so the writes were probably refused or failed. The agent could not
  confirm it: with no request id, `host_admin` `check` cannot be used, and the action
  ledger holds no `host_admin` entries.
- **Unknowns:** whether the requests were filed, and with what final state (the Host Admin
  page shows it); where `outcome_unknown` came from (tool timeout or helper error).
- **Proposed fix:**
  - a. Record the request id (or a client request key) before the helper call, so an
    uncertain result still names it, and list `host_admin` requests in the action ledger.
  - b. Tie the decided and finished notices to the session when the request is filed, not
    to the tool call's return, so an uncertain call still gets them.
  - c. Check the `editable` paths when the request is filed and refuse at once with the
    allowed list; the `host_admin` skill says the source checkout is not editable by
    default.
- **Acceptance:** a test where the tool call times out after filing still returns or
  records the request id and delivers the finished notice; a `file_write` outside
  `editable` is refused at filing with the list.
- **Code locations:** `build-service/host_helper.py` `check` (~180-223); the `host_admin`
  tool in the Host Admin ability; the background notice delivery for host requests.
- **Release lane:** engine (Host Admin tool) plus broker helper (`tests/test_*.py`).

## 9. A failed release closeout held 16 claims for hours (session 3a2ceb73)

- **Status:** 9a-9d done (broker releases below, each installed with `broker_install`
  first); 9e owned by the user/operator (said 2026-12-12 "I'll take care of the pruning
  issue"); 9f open. The stuck task was freed by an administrator `abandon` with a reason
  (operator broker `9b72489`, job `2fd980ee`), recorded as `closeout_waived`.
- **Category:** bug, build reliability
- **Story:** release `6b74a7f6` of task `docs-improvements-checkout-sync` deployed, and the
  docs were committed in `98f70b73`, but its closeout failed: the commit named
  `docs/improvements/session-review-reading.md`, which the release deleted (moved to
  `archive/`) and git never tracked. The task closed with all 16 claims
  `releasable: false`, and `widget-roadmap` queued behind it on
  `docs/improvements/README.md` and `docs/index.md`.
- **a. Commit pathspec for a deleted untracked file.** `commit_release` (`host.py`) passed
  the path to git. Fixed in `61ec2ed6`: paths neither tracked nor present are dropped.
- **b. Verification refused the released deletion.** `verified()` (`scheduler.py`) raised
  "Release path absent from selected commit". Fixed in `35081ce3` (accept a deletion the
  base held and git never tracked; a retry with nothing to commit verifies the last commit
  that touched the released paths) and `d38c470f` (any deletion git never tracked).
- **c. Every retry replayed the first refusal.** `_rebuild_closeout` sent `release_claims`
  with the fixed `request_id` `rebuild-close-<job_id>`; `Scheduler.handle` (~800) found the
  rejected journal record with the same digest and re-raised its stored error, so `verified()`
  never ran again and fixes b were never exercised. Found by an operator session. Fixed in
  `bc71db58`: a per-job `closeout_runs` counter makes each run's request id fresh.
  Lesson: three fixes were built on guesses before anyone checked that the retry reached
  the changed code.
- **d. The refusal named no path or rule.** Fixed in `72444f9b`: each refusal names the
  path, the commit and the rule.
- **e. Release artifacts pruned while the closeout was still failing.** With c fixed, the
  closeout failed `[Errno 2]` on `build-jobs/6b74a7f6-…/candidate.tar`; `preflight` on the
  task fails the same way on `base.tar`. No retry can succeed without those bytes. Fix:
  artifact pruning skips a job whose task's closeout failed or still holds claims.
- **f. Answered automatic notes come back.** Each time this session resolved
  `widget-roadmap`'s automatic queued note on its board (`56fa2331c5e7`, `9e826cb449e5`,
  `a82e598ef966`, `d5aca39af05e`, `7c8132b4be10`, `78a8369f291e`, `ad04c9378dd2`,
  `15f8cd6e367e`, `f7bc7c6584d3`), the broker posted a new copy and woke the chat. Fix:
  post the automatic note once per blocker and claim set; a resolve suppresses it until
  that set changes.
- **Acceptance:** broker tests: a closeout retry after a fix reruns verification (done,
  `test_abandon_reruns_a_closeout_the_scheduler_refused_instead_of_replaying_it`); pruning
  keeps a closeout-failed job's artifacts; a resolved automatic note is not re-posted.
- **Release lane:** broker (`build-service/`), `python_test`, `broker_install`, then `finish`.

Back to the [improvement specs](README.md).
