---
status: living
covers: build-service/audit.py, abilities/Administrator/prebuild_audit/**, abilities/Administrator/docs_audit/**, crates/modules/configuration/src/build_audit.rs, config/system/build-audit.json, config/system/build-audit.settings.json
summary: Broker-owned build audit pipeline — versioned intent, frontier pre/post auditors, test reviews, audit cards, tier rules, parked releases and the one park_after_minutes limit, feedback, shadow controls, post-build verdict delivery to the builder, send-backs and dispute results delivered to the builder chat, and the performance tracker; a stage with no auditor assigned (None) is skipped and recorded as skipped; the audit judges the requests the task list cites, later chat messages re-judge ask cards, ask cards carry the auditor's own question and choices, the audit judges a fingerprint of the task's own change, the third send-back asks the user, and a builder may dispute numbered findings of a send-back
---

# Build audit pipeline

The broker owns the audit record and this repository owns its rules. A builder session
talks only to the user; auditors read and judge, never edit source or builder prompts.
Every verdict names a criterion in a frozen, versioned intent record.

## Status

| Phase | Scope | Status |
| --- | --- | --- |
| 1 | Broker audit state machine, audit-card records, deterministic starting tier | Current |
| 2 | `postbuild_audit` ability | Removed (R7) |
| 3 | Intent record snapshot, freeze and amendment versions | Current |
| 4 | Pre-build auditor, optimistic build and pre-deploy stop gate | Current |
| 5 | Tier decision log, grouped Issue feedback and accuracy tracking | Current |
| 6 | Second auditor for the high tier | Removed (R7); old rows stay readable |
| 7 | Shadow deterministic controls | Current |
| 8 | Broker wiring: auditor assignments, live hooks, audit cards, feedback, verdict delivery, tests review and performance tracker | Current |

## Revise verdicts, repeat audits and ask cards

The audited inputs are the fingerprint of the task's own change (`change_fingerprint` in `build-service/audit.py`, worked out by `Broker._change_of` from `_change_files`): per changed file its path, kind, executable bit and changed blocks with three lines around them, without line numbers (file hashes when a side is not text). A changed block whose old text occurs more than once in the file also names which occurrence it is (`_hunk_rows`), so the same edit moved to another identical block (repeated JSON entries, match arms) is a new change, while a rebase that only shifts lines is not. Other releases do not change it, and `docs/index.md` and inspection snapshots never count. Finishing a changed draft closes the questions about the old one ("closed: the change was finished again, and an auditor judges the new version"), and a pre-build auditor judges the new version.

When a pre-build auditor answers revise, the broker stores the fingerprint that verdict judged in the audit's revise inputs column (`AuditStore._revise_key`, written by `AuditStore.record_verdict`). Only a changed task counts as a change: recording evidence does not (values stored before 12-24 carry an evidence count after `#`, which is cut off when comparing). A release that arrives with that same fingerprint while the audit is still revising is refused by `AuditStore.bind_inputs` with the text T6 (`AuditStore.unchanged_refusal`): "No changes since the send-back. Fix what the findings name, or dispute a finding you can prove wrong: HOW. Then finish again." While a dispute is checked it says until when and to wait; after a dispute it leaves out the dispute. No auditor is launched for it. A changed task reruns the pre-build auditor, whose opening message carries the recorded evidence; if that rerun also answers revise, the newer fingerprint replaces the stored one.

The revise gate's reason (`AuditStore.deploy_gate`, copied onto the failed job by `_audit_deploy_allowed`) is the builder's text (`AuditStore.builder_text`, see "Disputes"): the numbered findings that hold the release, then the follow-ups that do not, then how to dispute a finding and how to finish again. It always starts with "pre-build audit asked for changes", so the app shows it whole.

When an auditor's run fails or is cancelled, the app reports it within seconds (`report_failed_auditor` in `audit_watch.rs`, broker action `launch_failed`) and files an issue. The broker starts that auditor again after 1 and then 5 minutes (`AUDITOR_RETRY_DELAYS`). All runs share the 15 minutes that started at the finish. After two retries, when the next one would start too late, or when the auditor could not start at all, the time-limit policy applies: the release goes on marked "not audited" with the reason, except a high-tier one, which asks the user. `buildctl audit TASK --rerun` starts it once more, at most 2 times per stage of a release and never after a verdict. A builder in the app does the same with "Run the auditor again" on the chat's Broker card, which shows it while the chat holds the open question about the missing verdict and the audit still waits (`audit_rerun.rs`, `POST /api/v3/sessions/{sid}/build-tasks/{task_id}/audit-rerun`, broker action `rerun`). The broker accepts only the signed-in builder's own task in that chat; a refusal is shown in its own words, and a new run closes the question in the chat. A run that completes without a verdict is left to the normal time limit.

At most 3 blocking auditors run at once (`BLOCKING_AUDITORS`); only pre-build and dispute auditors take a place (`BLOCKING_ROLES`), so late, report-only and register launches never hold one back. One that found no free place in time counts as no verdict, but not towards the off switch: only when a poll held it back because every place was taken (`held_at`) and it was never handed out after that (`offered_at`), or was first handed out only in the last `HELD_GRACE_SECONDS` (120) before its deadline. Every poll either hands out or holds back each due launch, so this means the last poll there was held it back; a gap in polls afterwards (a broker restart or install) changes nothing. A launch held once before the app stopped working therefore counts as no free auditor; releases that finish after that are never held, so they count and start the pause. A launch handed out and never acknowledged, or never handed out while places were free or the app did not poll, is an ordinary no-verdict of its agent ("the auditor could not be started") and counts towards the off switch. When an auditor answers again, high-tier audits that only wait because theirs gave no verdict run again by themselves, one at a time, at most `AUDIT_RERUNS` times each.

A `revise` needs a finding that is not met, partly met or unclear, with a required change (both auditor runners check it). In a pre-build verdict each required change also names its `harm`: `broken behaviour`, `security`, `data loss`, `failed build` or `none`. With a harm it names its `confidence`, `proven` or `suspected`. When no change has a proven harm, `AuditStore.record_verdict` records a pass and the changes are follow-ups, shown in the gate's reason and once on an operator's board after the release (`AuditStore.pass_note`). A change without `harm` or `confidence` counts as proven harm. A fault that no request covers is a finding under the criterion `other` (`OTHER_FAULT`): it holds a release by the same rule, never carries a question for the user and does not count as a fix round.

A release sent back keeps its queue place. The broker ends a queued release as soon as its audit asks for a change (`_audit_mark_passed`, `ended_by_audit` on the job), and the task's next finish within 4 hours takes over the old place (`_audit_kept_place`), until 8 hours after the release first queued. A release its builder cancelled, or whose own build failed, starts at the back.

A repeat audit is short: its brief (`auditor_message`, "Second look") lists what was asked for and the files changed since the judged version (`audit_judged` on the task); the `prebuild` mode tells the auditor to raise nothing new about unchanged parts unless it is proven harm. An auditor's first `pass` is sent back once with a request to check its evidence (`_audit_confirm_pass`), and until the release goes live the newest auditor may take its pass back.

**Off switch.** When 3 pre-build audits end without a verdict within an hour (auditors that could not be started count too; only launches the limit of 3 kept back do not, see above), or 3 releases still wait past their first auditor's deadline (`AuditStore.check_pause`, `overdue`), pre-build audits stop holding releases for an hour and then start again by themselves. Releases go out marked "not audited" meanwhile. High-tier changes, open questions and recorded revise verdicts still hold. The Builds page's Steward card shows "Build auditors paused".

**Broker installs** are judged before they go live: `lifecycle.py trial` asks `buildctl audit TASK --install-gate` (`_audit_install_gate`) before anything stops. An undecided audit makes the install wait outside the install queue, a revise or stop verdict refuses it, and only a broker that is down lets it go on unjudged, with a line on the board.

An auditor can read the task it audits while it works: the `v3_build_audit` action `task_view` (`audit_request` in `build-service/host.py`) takes only the auditor's session id, finds that session's own launch (`launch_for_session`) and returns that one task's last 8 jobs (id, operation, check, status, phase, inputs, reason), its current draft diff and the recorded evidence. With an optional `path` (one changed file) the diff is that file's whole patch, capped at `AUDIT_FULL_DIFF_BYTES` (60000 characters), so the auditor can read a file the brief trimmed. The files are read and compared without the broker lock; when the draft cannot be read, the reply says so in `unreadable` instead of showing an empty diff. Any session without an auditor launch is refused. The pre-build auditor reaches it through the `prebuild_audit_task_view` tool, whose only argument is that optional `path`: `src/ability_plugins.rs` (`task_view_request`) sends the caller's authenticated session id and the path, never a model-supplied session, so an auditor can never name another session.

Every auditor call to the broker (`call_broker` in `src/ability_plugins.rs`, used by the verdict tools and the task view) waits at most 60 seconds; past that the tool fails with `error_kind` `broker_timeout` and a refusal saying nothing was recorded and to call once more, then report the timeout.

The builder's failure notice (`ended_line` in `crates/modules/engine/src/runtime/build_tasks.rs`) cuts a failure reason to 300 characters, except a reason starting "pre-build audit asked for changes", which keeps up to 8000 so every finding reaches the builder.

An `ask` verdict opens one card (batch `ask`) per criterion the auditor marked unclear or flagged as needing the user (`AuditStore._open_ask_cards`); when none is flagged, the first criterion gets the card. When the finding carries the auditor's `question` (1-200 characters) and 2-3 `choices` (1-80 characters each; checked by both auditor runners and the broker), the card shows that question unchanged with those choices plus "Something else…". Without them the card falls back to the generic choices (Proceed on best guess / Revise / Stop this change) and the finding's evidence or required change, cut at a word boundary to 200 characters with "…" (`_clip`). Answering "Proceed on best guess" or "Stop this change" proceeds or stops the audit; any other answer is stored as a later message ("Answer to the auditor's question …") and the auditor is launched again. Any new verdict closes the audit's open ask cards automatically.

The requests the auditor judges (`select_requests` in `build-service/audit.py`, called when the intent is snapshotted in `build-service/host.py`) are the finish call's `requests` if given (source `finish`); otherwise the labels cited by the task list's open sections (or the last section when none is open) and their non-cancelled steps (source `task_list`); only when nothing is cited, the newest user message (source `newest`). The source is stored in the audit's `request_source` column and named in the auditor's opening message; the remaining recent messages are listed as other requests.

### Decisions already made

A builder can send up to 12 decisions with a release (`release_decisions` in `build-service/host.py`; 1-1000 characters each): an in-app agent as finish's `decisions` (or on a check with `then_release`), a local operator with `buildctl audit TASK --decision TEXT` before finish. They are kept on the task, and a later finish or command replaces them, also after the intent froze, because they never become criteria. Every auditor's brief, the report-only one included, lists them under "Decisions already made (written by the builder)" and says that they explain a choice but never excuse lost data, a security hole or a break of the user's request. Which decisions to send, and how to word them, is in the `codebase_admin` skill.

While an audit is open, the app's audit watcher (`forward_later_messages` in `crates/modules/administration/host/api/audit_watch.rs`) sends the 20 newest user messages of the builder chat (listed by the broker `pending` page's `open_audits`) to the broker action `later_messages`. `AuditStore.add_later_messages` keeps those sent after intent version 1 froze, without repeats, in `later_messages` (last 20); they never rewrite the frozen intent. The auditor sees them under "Later user messages". When an ask card is open and the audit is awaiting the user, the auditor for that stage is launched again to re-judge. `AuditStore._recover_asks`, run from `AuditStore.sweep_timeouts`, gives any audit left awaiting the user with no open card the cards its latest ask verdict needed.

Each harmful wanted change of a pre-build send-back gets a number of its audit (`audit_findings`, permanent id `AUDIT_ID#NUMBER`); follow-ups get none. The third send-back of one release (`SEND_BACKS_BEFORE_USER`; corrections by the same auditor count once) asks the user, whatever the finding, with one `finding` card: "This change was sent back K times. Still open: finding N: CLAIM; … What should happen?" (at most five findings, 600 characters). "Proceed anyway" lets those findings go live and records a user override; "Fix it first" sends the release back for them; "Stop this change" stops it and closes the other open questions of that release. Text alone does not answer it, and an auditor cannot change a send-back the user was asked about. The older fix-round-limit card applies to post-build and second auditors only: it asks "The builder tried to fix this N times and the auditor still finds it unmet. Continue anyway, or stop this change?" The auditor-timeout card "The auditor did not reply in time, so nobody has checked this change against your request. Continue without that check, or stop this change?"; their choices are "Proceed on best guess" and "Stop this change".

For the pre-build role and the late audit (role `postbuild`) this message holds only facts: how to judge is the agent's mode (`docs/build-audit-modes.md`), what counts as evidence the `prebuild_audit` skill. Only the second auditor is still started without a mode, so its instructions still open its message. The opening message for an auditor (`auditor_message` in `build-service/audit.py`) lists the frozen intent record criteria, the changed paths, the builder's verification evidence (pre-build too), the diff summary and the builder's task list (section titles and status) before the raw user request. Every changed path is listed (no count cap), and the diff summary comes after the paths, evidence and task list. The diff is built by `bounded_diff` (`build-service/audit.py`, called from `_audit_diff` in `build-service/host.py`): every changed file gets an even share of `AUDIT_DIFF_BYTES` (24000 characters, at least 300 each), and a file cut short ends with a `... trimmed: N more diff lines of <path>` line telling the auditor to call `prebuild_audit_task_view` with that path. Each raw request message is capped at 1500 characters and the brief is cut to fit one message as described under "How critical the pre-build audit is", so criteria, paths and evidence always arrive whole.

The `prebuild_audit` skill accepts a code change whose doc went out in an earlier release or will follow in a task the evidence names instead of calling it a split, treat `docs/index.md` as broker-generated, and count a completed check job as evidence. An audit with no criteria is refused with "No user request to freeze as build audit criteria, so the audit was not started."

## Parked releases

A built release whose pre-build audit has not decided when it reaches the deploy step parks instead of holding its build slot (`_audit_deploy_allowed(park=True)` and `_park_job` in `build-service/host.py`). It gets status `parked`, phase `parked_for_audit`, keeps its built images and its task's claims, and frees the slot for other queued work. Merged batches and hot UI releases cannot park: a hot release stays queued until the verdict (`_audit_queue_wait`), and one that starts undecided waits in place until `park_after_minutes` after its finish. The auditor starts at finish (`_audit_begin`), so a queued release usually has its verdict before its turn, and a passed one may join a merged build.

`_resume_parked`, run from `_start_next` and every `PARK_WATCH_SECONDS` (15 s) by a broker thread that `_watch_parked` starts only while a release is parked, restarts a parked release once the audit gate is no longer `hold`. `RESUME_POSITION` (`"next"` by default) puts it ahead of other queued work; `"end"` starts it only after them. A resumed release skips the build and the audit start. Before it deploys, `_rebase_resumed` compares its base with the live release: on unmoved source it deploys as built; otherwise `_rebase_after_ui` rebases it onto current source, and when that changes its inputs the pre-build auditor is launched again on them and the release parks until it decides; a rebase that would change compiled inputs drops the parked build (`rebuild_on_resume`) and the release rebuilds on current source. A parked release with a question for the user returns to the queue at once and builds again after the answer. A sent-back release resumes without a new audit, and its gate ends it with its findings. A rebased resume compares the task's own files, live files included, so only a rebase that changes the task's own change runs the auditor again. Parked releases survive a broker restart.

`scheduler.park_after_minutes` (5–60, default 15, in `build-service/scheduler-defaults.json`) is the broker's one waiting limit: it is how long a release may stay parked, how long a release that cannot park waits for the audit, every tier's auditor timeout (`AUDITOR_TIMEOUT_SECONDS`, set by `_audit_enqueue_launch` before each launch; card timeouts follow it), and how long an ordinary failed release keeps its claims (`Scheduler.failure_grace`). A config that sets `failure_grace_seconds` loads, and the value is ignored.

A release parked for a question to the user does not fail at its deadline: it returns to its place in the queue, waits there without a time limit (`_audit_queue_wait`), and builds again after the answer. Any other release still parked at its deadline fails as "Parked release expired, not deployed" (`park_expired`): its build stays on disk, `Scheduler.settle` frees its claims at once, and the failure reason reaches the builder through the usual failed-release notice and the job's status on the Builds page. The broker request `v3_build_extend_park` (`_extend_park`, owner or administrator) adds `PARK_EXTENSION_SECONDS` (5 min) to the deadline, up to `PARK_MAX_SECONDS` (60 min) after parking. A parked release can be cancelled like a queued one. The Builds page shows a parked release as a yellow chip in its own lane, with a card (`web/admin/pages/builds/parked.js`). It reads the dashboard's `parked` list (`_parked_views`), counts each down to its deadline against the broker's clock (`now`), and offers +5 min through `POST /api/v3/admin/builds/{job_id}/extend-park` until the 60-minute limit.

### Unattended and Permanently parked tasks

When an app-owned task loses its heartbeat, the broker posts a note on its board and the app reports what became of the builder chat when it delivers it (`follow_board` and `inactive_outcome` in `crates/modules/engine/src/runtime/recovery.rs`; outcomes in `Board.REPLIES`, `build-service/board_host.py`). `Scheduler.release_orphan_claims` acts on that outcome:

- `deleted`, `archived` or `gone` (the chat no longer exists): the task becomes **Permanently parked** at once.
- `stopped` or `inactive`: the task becomes **unattended** once `park_after_minutes` has passed since delivery.
- `delivered`: only claims another task waits for are freed, 5 minutes after delivery.

None of these apply while the task, or its owning session, has an approval card open (its newest `approval_opened` steward event is newer than its newest `approval_decided`, and under four hours old): a chat waiting on the user, often for the task's own finish, is not orphaned (`Scheduler.approval_open`).

Both states free every claim the task holds and keep its files and build; the state is stored as `builder_state` on the task and cleared when the task is recovered, taken over or reopened. A task with a parked release keeps its claims until that release's own deadline decides it. Not detected yet: a chat whose last run failed with a provider error, one waiting on an approval while its user is away, or one that ended without acting (all report `delivered`). Showing these states with Reopen and Abandon on the Builds page: Not built. Tests: `tests/test_builder_state.py`.

Tests: `tests/test_build_audit_wiring.py` `DeployHoldTests` (parking, resume, rebase on resume, expiry, freed claims, +5 min, one auditor timeout).

## Unassigned stages

Which stages are off today and what was measured: `docs/switched-off-build-features.md`, "Build auditors".

Each audit stage (`prebuild`, `postbuild`, `second`, `docs`; `AUDIT_STAGES` in `build-service/audit.py`) runs only while an auditor is assigned to it in the live config `config/system/build-audit.json`; choosing **Off** under Auditors on the Builds page turns the build audit off. No page offers the post-build and second roles any more. There is no separate on/off switch (the validator in `crates/modules/configuration/src/build_audit.rs` rejects the removed `enabled` key). The broker derives the stages with `stage_switches` from `assignments` (`Broker._audit_stages` in `build-service/host.py`) at each audit step, so a change applies to the next release without a broker restart. `assignments` returns nothing only when all four roles are empty; `_audit_applies` audits a build only while at least one of pre-build, post-build or second is assigned, so a docs-only setting keeps docs reviews but audits no build.

An unassigned stage launches no auditor and leaves no verdict row, job mark or worker message: `AuditStore.skip_stage` only sets `prebuild_verdict`/`postbuild_verdict` to `skipped` so the deploy gate moves on. Pre-build is passed over in `_audit_deploy_allowed` (the release deploys without waiting); post-build and second in `_audit_advance`, docs in `_docs_release_launch`. The builder is asked for verification evidence (`_audit_evidence_next`) only while a post-build auditor is assigned, and the `build_work` guidance carries no audit text. Verdicts reach the builder chat (`deliver_verdict` in `crates/modules/administration/host/api/audit_watch.rs`) only when they need action (revise, ask, stop); a pass or skipped verdict starts no worker run. A pass is posted for the user instead (`post_audit_pass` in `crates/store-host/src/session.rs`): one `notice` row with content `{kind: "audit", text}` (`pass_text`), which model chat pages exclude like every notice and the chat page draws as a "From the build auditor" card (`audit_notice` in `web/chat/messages/row-kinds.js`, `notice-rows.js`). The same transaction sets the session flag to `complete` (source system, note "Build audit passed") only when the current flag is none, complete, unverified, incomplete or unflagged; needs input, waiting, failed, error and stopped stay. The post-build auditor's skill tells it a pass summary is written for the user. Tests: `tests/test_build_audit_switches.py`, `tests/test_build_audit_wiring.py`, `audit_watch.rs` `only_a_verdict_that_needs_action_reaches_the_builder` and `a_pass_reads_as_a_finished_review_for_the_user`, `src/storage/moved_tests/session.rs` `an_audit_pass_posts_one_notice_and_completes_only_a_settled_flag`, `web/chat/messages/row-kinds.test.mjs`, `web/admin/pages/builds/builds.browser.test.mjs`.

## Late audit

A release that goes live without a pre-build verdict is audited afterwards (`AuditStore.unaudited`: its newest pre-build verdict timed out, because the auditor crashed, was too slow, never started, audits were paused, or the user let a high-tier release go). It never holds, reverts, moves or sends back anything.

- **When.** `_audit_released` asks `_late_audit_launch` for the brief and `mark_deployed(late=…)` stores the audit as `postbuilding` with `late_audit` `waiting` and one pending `postbuild` launch. The first try comes an hour after the release (`LATE_TRY_SECONDS`), or at once when any real pre-build verdict shows that audits work again (`late_due_now`); then hourly, each try a new launch row (the app keys the chat by launch id), until 24 hours after the release (`LATE_AUDIT_SECONDS`), when it becomes `never`. A crashed or slow try waits for the next one (`_late_next`); the short retries do not apply. A release whose pre-build stage is unassigned, or that has no pre-build verdict at all, gets none.
- **Who.** The current pre-build auditor in its `postbuild` mode, with the same requests, decisions, later messages and settled findings, every changed path of the release, and the section "This release is already live" (`LATE_SECTION`). One late audit runs at a time, beside the three blocking auditors, and takes none of their places (`_late_audit_handout`, action `pending`); it never stops the automatic reruns (`open_launch_count`). A release whose draft is gone (no `baseline.tar`) is never audited; the artifact pruner keeps the draft while a late audit waits or runs, at most 26 hours. The brief reads the draft and its diff, so it is written in a short thread outside the broker lock (`_late_audit_brief`; every read of the audit store happens under the lock first); until then the launch holds a placeholder and is not handed out. A brief that fails ends the late audit as `never`; a placeholder older than 10 minutes (`LATE_BRIEF_STALE_SECONDS`, a broker restart or a lost thread) is written again once, then the late audit ends as `never`. A task the broker no longer knows, or whose draft is gone, ends as `never` at once (the broker's task table keeps closed tasks, so in practice only the draft can go).
- **Verdicts.** Only `pass` or `revise`; `ask` and `stop` are refused with "Not recorded: a late audit answers only pass or revise; nobody is waiting for it." Either ends it: `faults` when a finding is unmet, harmful and `proven`, else `passed` (a pass may hold `unclear` findings; the pages say "no proven fault", never "passed"). No card, send-back, fix round or message to the builder or the operator board.
- **Faults.** Each proven fault gets the audit's next finding number and becomes one bug entry in the issue tracker (`pending_feedback`, signature `late-audit:AUDIT#N`, priority high for security or data loss), filed once (`feedback_filed` with `AUDIT#N`). A builder who disagrees closes the entry as not a fault and names the code line or request that proves it. Administrators see the Steward problem "Late audit found a fault in a live release" (`late_audit_fault`, `_late_audit_incidents`) for 7 days or until cleared; it starts no Steward run.
- **The five words** on the release job (`late_audit`, copied by `_late_audit_sync`): `waiting`, `running`, `passed`, `faults`, `never`. A new release of the same task sets a waiting or running one to `never`. Report-only audits get none.
- **Known gap.** An install let through because the broker could not be reached has no pre-build verdict row, so it is not audited late and not listed.

Tests: `tests/test_build_audit_wiring.py` (`LateAuditTests`), `tests/test_artifact_prune.py` (`LateAuditDraftTests`), `tests/test_builds_dashboard.py`.

## Disputes

A builder whose release the pre-build auditor sent back may contest one or more of its numbered findings, with a reason and proof, once per send-back. A local session runs `buildctl.py audit TASK --dispute N "reason and proof"` (repeatable, all in one call; action `operator_dispute`). An in-app builder uses `build_release action=dispute`; the broker accepts `build_work action=dispute` only for the caller's own task in its own chat (`_audit_dispute_request`). Nothing beyond the build tool's own permission is needed.

- **Refusals** (`AuditStore.check_dispute`, D0-D12) say what to do instead: a question waits for the user, a dispute is still being checked (until when), an auditor judges a changed version, the send-back was already disputed, nothing is sent back, the finding does not exist, is from an earlier send-back, is settled or the user chose "Fix it first", or the draft changed since the audit or cannot be read.
- **The check.** The first dispute opens one launch with role and mode `dispute` (`open_dispute`) on the pre-build auditor's agent. Its message (`dispute_message`) holds facts only: each contested finding with its evidence, required change and the builder's answer, never the first auditor's confidence; the user's requests; the decisions made before the send-back; the changed paths and the diff. All quoted text sits behind bars. How to judge is the agent's `dispute` mode. It records its answer with `prebuild_audit_dispute_result`, broker action `dispute_result`.
- **The four results.** `stands` keeps the finding. `withdrawn` needs a quote from `request`, `decision` or one file of the draft, which the broker checks (`_audit_quote_found`; only line ends are normalised; at least 8 characters that are not spaces or line ends, `QUOTE_MIN_CHARS`), and the draft's fingerprint is read again after the quoted files, so a draft changed meanwhile ends the check; a decision never withdraws a `security` or `data loss` finding. `unproven` makes it a follow-up, except for `security` and `data loss`, which go to the user. `user decides` asks the user its question. The broker then settles the send-back (`_settle_send_back`): a question waits for the user, a finding that still blocks sends the release back, else it passes. The auditor's own verdict stays `revise`.
- **15 minutes.** The check must answer within `park_after_minutes`. A check that gives no answer in time, cannot start or fails after its retries leaves the findings standing (`settle_dispute`); a dispute never uses the time-limit policy, never asks a "could not run" question and never moves or lengthens a waiting release.
- **Contested again.** Contesting a finding that already stood opens a question for the user (`ask_about_findings`), with the three choices "Proceed anyway", "Fix it first" and "Stop this change".
- **A changed draft** ends a running check (`end_dispute`, `bind_inputs`): the findings stand and an auditor judges the new version. **Off** (no pre-build auditor) ends it and frees the release. **A pause** never releases a sent-back change, disputed or not.
- **Settled earlier.** The next pre-build auditor's message lists the findings of this audit that were withdrawn (while their quote is still there), allowed by the user or unproven, so it does not raise them again.
- **Telling the builder.** Each send-back, dispute result and answer about a finding becomes one builder text (`builder_text`, T1-T5): an in-app builder gets it in its chat (`builder_notes`, section 8.4b), a local task on its blocker board. `--wait` exits 5 when the audit no longer holds the release: finish again unchanged.

The Performance page shows the disputes by result under Blocking audits.

## Local operator releases

Releases by local operators (Claude Code, Codex, OpenCode, owner `t480`) are audited like in-app ones.
They have no app chat, so the operator uses `buildctl audit TASK` instead: `--request` records the
user's own words before finish (request source `operator`; without it the task summary is judged,
source `summary`), questions and failing post-build verdicts are posted once on the task's blocker board
(`_audit_note_operator`), `--answer` sends the user's answer, `--evidence` starts the post-build
auditor and `--wait` returns when someone must act. The app is never offered an operator's cards,
verdicts or later messages. A broker-only release is never held: its
pre-build audit ran before the install went live. After a send-back, `--dispute N "reason and proof"` contests
findings (see "Disputes"), and `--wait` exits 5 when the audit no longer holds the release: change nothing and finish
again. Steps and exit codes: `build-service/README.md` "Audits of local operator releases".

Tests: `tests/test_build_audit_wiring.py` (`OperatorAuditTests`).

## Roles

- **Builder**: the user's session agent. It snapshots the raw request and task list and
  submits verification evidence. After a pre-build revise its failed release names the
  auditor's findings and required changes; otherwise it sees the outcome, the amended
  intent record and the criteria being held.
- **Pre-build auditor**: a separate agent with the `prebuild_audit` ability on a frontier
  model. It validates the frozen intent against the user's raw request; the raw request
  wins.
- **Late audit** (role `postbuild`): the Build Auditor in its `postbuild` mode, only for a release no pre-build
  verdict judged (see "Late audit"). The evidence-driven post-build stage and the second auditor were removed in
  R7: a release with a pre-build verdict completes when it deploys (`postbuild_verdict` `skipped`). At startup
  `AuditStore._close_retired` closes audits left in `deployed`, `postbuilding` or `second_review`, or waiting on an
  old `post`/`second` verdict, as `supersede` does ("closed: the post-build stage was removed"); verdict rows stay.
- **Broker**: owns state, timing, gates, card delivery, feedback and shadow agreement.
  The broker orchestrates and never calls a model itself.

The two audit abilities stay separate. Auditor tools are read/run only, enforced by the
ability permission profile; auditors have no file-write or host-write tools.

## Intent record

The broker snapshots the user's raw messages and the builder task list (including each
task's verification steps). Version 1's criteria come only from the user's messages, one
per message (`intent_criteria`); task-list sections and operator steering never become
criteria (`intent_record` in `crates/modules/administration/host/src/tools.rs` leaves out
role user rows with a `message_kind` of operator, agent_message, which includes background
notices, or after_stop, and page events, and messages of the build audit itself (`AUDITOR_NOTE`)), and a release with no user message is refused rather than audited.
**Request naming.** `build_work finish` takes `requests`, the task-list labels (`u7`, 1-16)
of the user messages this task delivers, and an optional `part` (at most 200 characters)
naming its stage of a staged plan, for example "R2 of 3: the expiry notice". The broker
accepts both fields at every layer a finish passes (`v3_build_work` and `unified_build`). The criteria
are exactly the cited messages (`cited_messages`, criterion ids `request-u7`) plus a `part`
criterion when a part is given. A label that is not one of this chat's user messages
(operator, agent_message and after_stop messages carry no label) refuses finish with a clear
message. The uncited user messages since the chat's last released task reach the auditor
under "Other recent requests, not claimed by this task": it may flag one that looks
forgotten as a finding, never as a failure by itself. The cited labels, part and those other
requests are stored in the `audits` table of `audit.sqlite` (`cited_requests`, `part`,
`other_requests`). Without citations (older clients) the criteria are the messages sent
after the same chat's last released task closed (status closed with a completed release
job, `Broker._last_released_task`); abandoned or failed tasks do not move that point, and a
chat with no released task uses every message (`messages_since` in
`build-service/audit.py`). Each raw message's send time is its `at` field, in seconds or
milliseconds, which `intent_record` copies from the chat row's `created_at`; a message
without one is kept. The app attaches each counted message's `label` and message `id`
(`intent_record` in `crates/modules/administration/host/src/tools.rs`), so cited labels
work end to end. The
pre-build auditor validates that record against the raw request. Version 1 is frozen
before build admission. Later versions are amendments:

- Found / why / 1–3 alternatives.
- How-only change: the pre-build auditor approves and versions advance (`v2`, ...).
- What-changes: an audit card goes to the user.
- Dropping a requirement to dodge difficulty: rejected.
- Every version stores its approver and reason. The broker stores the record beside the
  task receipt.

## Starting tier

Deterministic path rules choose the starting tier in the broker reservation scope:

- **low**: documentation, copy and styling paths.
- **high**: permissions, tool scopes, role gates, payments and data-deletion paths, and
  broker authority code.
- **normal**: every other path.

A change touching any high path starts high, even when it also touches low paths. Every
decision records its reasons and files. The pre-build auditor may raise the tier and must
give a reason; lowering is refused.

## Pipeline and verdicts

Build work starts only after intent v1 is frozen. The pre-build auditor runs alongside
the optimistic build. No deploy or promotion stage may run before a pre-build `pass`.
Stopping the job before deploy cancels it; when the verdict is `revise` the in-flight
compile may finish and be reused.

Pre-build and post-build verdicts are `pass`, `revise`, `ask` or `stop`. Every finding
has the form `{criterion, verdict, evidence, required_change, user_input_needed, tests}` (pre-build
adds `harm`), where
the criterion verdict is `met`, `partly`, `not met`, `unclear` or `out of scope`. A finding
whose criterion is not in the frozen intent version is refused. `tests` is the auditor's
review of the tests behind the criterion (section 8.6).

The pre-build verdict holds only for the inputs it judged: the broker stores the change
fingerprint (`change_fingerprint`) when the build starts, and a later release job with a different one (a reopened
and changed task) sends a passed audit back to `revising` and the pre-build auditor runs
again on the final revision. A rebase onto other releases' changes at deploy time leaves
the builder's own diff unchanged; for a release that was not parked it does not re-audit,
and a same-lines conflict fails the job. A resumed parked release whose rebase changes its
inputs goes back to the pre-build auditor (see "Parked releases").

The pre-build stage asks
the user at the third send-back instead (see "Revise verdicts, repeat audits and ask cards"). A builder may
dispute numbered findings of a pre-build send-back once (see "Disputes").

Auditor timeouts: low and normal tier releases go on, recorded as an unclear criterion and
marked "not audited"; the high tier holds for the user.

## Audit cards

An audit card is a distinct card type in the builder chat, visibly from the auditor
and tied to one criterion, with one to four choices plus free text. The app watcher
(`crates/modules/administration/host/api/audit_watch.rs`) polls the broker every five
seconds and writes each open card once into its builder session as an `audit_card`
component; the open chat receives the raised `component_revision` on its session
stream and reloads its snapshot. The card's answer travels back through the broker:
the app checks the choice is one of the displayed options (or free text of at most
2000 characters), sends `answer_card` as the signed-in user, and settles the card
without posting a chat message. The builder sees only the outcome (amended intent or
proceed) and which criteria are held, never the question wording.

Stage cards decide how to continue after the fix-round limit: `Proceed on best guess`
moves the audit to `prebuild_passed` (pre-build) or `complete` (post-build) once no
other card is open, and `Stop this change` stops it. Amendment cards approve or reject
a change to the frozen intent. While any card is open the deploy gate holds
deployment. Only the no-verdict question and an auditor's own question answer themselves; a question about
a finding never does, nor an ask beside a proven harmful finding. If the user does not answer, the low tier expires the card after its
timeout (`park_after_minutes`, 15 minutes by default): a stage card proceeds on its best guess with the gap recorded
on the audit (`gaps` in the snapshot), and an amendment card rejects the change and
keeps the frozen intent; normal and high keep holding. Silence on `pass` sends
nothing.

The broker records the card's question, choices, stage, criterion and answer durably. The
builder-facing snapshot omits auditor text.

## Verification and feedback

The builder runs each task's verification steps. Evidence (`build_work evidence`, `buildctl audit --evidence`)
is still accepted for a sent-back release; nothing after release waits for it any more (R7).

Every finding gets a root cause: unclear intent, missing guidance, missing or weak tool,
model limitation, or auditor false positive. The broker files one grouped Issue per
cause and area with the `audit-feedback` label and adds occurrences instead of new
entries. Accuracy tracking records user overrides and bugs found after a `pass`.

## Shadow deterministic controls

Path and module rules, permission-code detectors, coverage gates and diff-size limits
run in shadow: the auditor decides, and the broker records whether each control agreed.
Shadow results never block or speed a release.

## Phase 1 implementation

`build-service/audit.py` owns the durable SQLite state and the phase 1 rules:

- `starting_tier(paths)` returns the deterministic starting tier, reasons and files.
- `AuditStore` persists audits, versioned intent criteria, verdicts, cards and tier
  decisions. `create_audit` starts in `intent_draft`; `snapshot_intent` and
  `freeze_intent` create version 1 with an approver and reason; `start_build` admits a
  frozen record; `record_verdict` validates findings against the frozen criteria, applies
  the three-round limit and opens cards; `before_deploy` refuses a deployment until the
  pre-build verdict is `pass`; `raise_tier` accepts only an upward move.
- Audit cards are stored with a session id, criterion, stage, one to four choices, free
  text answers, a batch key and an open/answered status. `snapshot()` exposes only the
  outcome and held criteria to the builder.

Tests: `tests/test_build_audit.py`.

## Phase 2 implementation

**Removed (R7, 12-24).** The `postbuild_audit` package and its `postbuild_audit_verdict` tool were deleted; old post-build verdicts stay readable. History:

The post-build auditor is a separate agent bound with the `postbuild_audit` ability
in the Administrator group (`abilities/Administrator/postbuild_audit/`, manifest
`owner_tier: ["administrator"]`). The package is an isolated protocol 1 Python
runtime with one tool, `postbuild_audit_verdict`, which validates and normalizes a
post-build verdict against the frozen criteria it receives: every finding names a
frozen criterion, `pass` may not include a `not met` finding, and `revise` needs a
`not met` finding with a required change. The broker persists the verdict; the
package has no application or broker access and is granted no write tools.

`build-service/audit.py` adds the post-build half of the audit lifecycle:

- `auditor_spec(role, model, family)` describes the separate auditor agent, its
  read-only tools (`postbuild_audit_verdict`) and the instruction that it never edits
  source, tests, prompts or files and never relays card wording.
- `register_auditor(audit_id, role, agent_id, ability, model, family)` binds the
  auditor role to one agent and model; the ability must match the role.
- `submit_evidence(audit_id, criterion, evidence, checks)` stores the builder's
  verification evidence for a frozen criterion once build work has started.
- `start_postbuild` was removed in R7.
- `snapshot()` includes the registered auditors and builder evidence.

Tests: `tests/test_build_audit.py` (`PostBuildTests`; `PostbuildAbilityPackageTests` went
with the package in R7).

## Phase 3 implementation

The intent record is versioned in `intent_versions`: every version stores its criteria,
approver, reason and timestamp, and the audit points at the current version. The
builder files a change request with `request_amendment(audit_id, found, why,
alternatives, criteria)`: `found` and `why` are required text, `alternatives` is one
to three non-empty strings, and the proposed criteria are validated like frozen
criteria.

`decide_amendment(amendment_id, decision, approver, reason, criteria)` records the
decision with its approver and reason:

- `approve` is the pre-build auditor's how-only path. It refuses any proposal that
  changes or adds a criterion ("what-changes amendments need the user's decision")
  and otherwise writes the next intent version (`v2`, ...).
- `user_card` is the what-changes path: it opens a pre-stage audit card tied to the
  first frozen criterion with the choices `Approve change` and `Reject change`.
  Answering the card with `Approve change` writes the next intent version with the
  user as approver; `Reject change` (or any other answer) rejects the request and
  leaves the frozen version in place.
- `reject` records an auditor or broker rejection; dropping a requirement to dodge
  difficulty is rejected here.

`intent_versions(audit_id)` lists all versions, `amendments(audit_id)` lists change
requests, and `snapshot()` exposes both beside the audit record the broker stores with
the task receipt.

Tests: `tests/test_build_audit.py` (`AmendmentTests`).

## Phase 4 implementation

The pre-build role uses the separate `prebuild_audit` ability
in the Administrator group (`abilities/Administrator/prebuild_audit`, manifest
`owner_tier: ["administrator"]`, isolated protocol-1 Python package) with the single
tool `prebuild_audit_verdict`. `auditor_spec("prebuild", model, family)` returns the
Pre-build Auditor agent profile and read-only tool list; its `instructions` are empty, because the agent's
`prebuild` mode holds them. `register_auditor` accepts `prebuild` only with the `prebuild_audit` ability.

`record_timeout(audit_id, stage, auditor)` applies the auditor timeout policy: a
low- or normal-tier audit passes with an unclear finding, and its gate reason says "not
audited"; the high tier holds in `awaiting_user`.

`deploy_gate(audit_id)` is the broker's pre-deployment decision:

- `prebuild_passed`: `allow` (`deploy: true`).
- `stopped`: `cancel` (`cancel_job: true`), so the broker cancels the job before
  deployment.
- `revising`: `revise`, no deploy and no cancel; the compile finishes and is reused.
- `awaiting_user` / `prebuild_hold`: `hold`.
- every other state (before a pre-build verdict): `hold`.

`before_deploy` still refuses every state except `prebuild_passed`, and
`deployment_allowed` is unchanged. The optimistic build starts from `start_build`
once intent is frozen while the pre-build auditor runs alongside.

Tests: `tests/test_build_audit.py` (`PrebuildTests`,
`PrebuildAbilityPackageTests`).

## Phase 5 implementation

`tier_log(audit_id)` lists every tier decision for an audit: the deterministic
starting tier and any raise by the pre-build auditor, each with its reasons and
files. The builder-visible snapshot includes `tier_decisions`.

Audit feedback groups findings by root cause and area:

- `FEEDBACK_CAUSES`: `unclear intent`, `missing guidance`, `missing or weak tool`,
  `model limitation`, `auditor false positive`.
- `FEEDBACK_LABEL` is `audit-feedback`.
- `record_audit_feedback(audit_id, criterion, cause, area, note)` validates the
  criterion against the frozen intent version and returns the broker payload. The
  first occurrence of a cause and area creates one feedback record with an
  `issue_request` for `issue_write` (`action: submit`, `kind: improvement`,
  `feature` = the area) and top-level `labels: ["audit-feedback"]`. Later
  occurrences on the same cause and area add an occurrence row and return
  `action: occurrence` with the linked tracker entry.
- `link_feedback(feedback_id, issue_entry)` records the issue tracker entry
  number returned by `issue_write`; until then the record stays `open`.
- `feedback()` lists every grouped record and `feedback_occurrences(feedback_id)`
  lists its occurrences, each naming the audit, criterion and note.

Accuracy tracking: `record_accuracy(audit_id, kind, note, criterion=None)`
records a `user_override` or a `bug_after_pass` event (the criterion, when given,
must be in the frozen intent version). `accuracy(audit_id)` lists events and
`accuracy_stats()` returns `verdicts`, `passes`, `user_overrides`,
`bugs_after_pass` and `pass_accuracy` (passes without a recorded bug, over
passes; `null` when there is no pass). The builder-visible snapshot includes the
audit's accuracy events.

Tests: `tests/test_build_audit.py` (`FeedbackTests`, `TierLogTests`).

## Phase 6 implementation

**Removed (R7, 12-24).** Kept as history: `plan_second_auditor`, `SECOND_AUDITOR_INSTRUCTIONS` and the `second` role are gone;
`snapshot` keeps `second_verdict` and `second_auditor_plan`, and `metrics` still counts old `second` rows.

The high tier adds a second auditor role that reuses the separate
`postbuild_audit` ability and its `postbuild_audit_verdict` tool. The role
registers only as `second` with the `postbuild_audit` ability;
`auditor_spec("second", model, family)` returns the Second Auditor agent
profile, prompt and read-only tool list (`write_tools: []`, `read_only: true`).
The prompt makes the second auditor a black-box checker of the running
deployed result: it judges what a user would observe, not the diff, and never
relays card wording.

`plan_second_auditor(audit_id, candidates)` picks the second auditor model for
a high-tier audit. Each candidate is `{model, family}`. The planner prefers a
family different from the primary auditor registered for the audit
(`postbuild`, falling back to `prebuild`). When every connected candidate is in
the primary family it falls back to a candidate with a different model in the
same family, sets `same_family: true` and records a warning naming both the
single family and the fallback model. It refuses non-high tiers ("the second
auditor is required only for the high tier") and validates candidates.
`second_auditor_plan(audit_id)` returns the latest plan and the
builder-visible snapshot exposes it as `second_auditor_plan`.

High-tier post-build audit is gated on the second auditor:
`start_postbuild` refuses until the `second` auditor is registered
("register the second auditor for the high tier before starting post-build
audit"). On the high tier a post-build `pass` moves the audit to
`second_review` instead of `complete`; a `second`-stage verdict is valid only in
that state. A second-auditor `pass` completes the audit, `revise`, `ask` and
`stop` follow the ordinary verdict states, `record_timeout` applies the same
tier timeout policy, and maximum-fix-round cards from the second stage use the
`post` card stage. The snapshot exposes `second_verdict`. Normal and low tiers
complete on a post-build pass without a second auditor.

Tests: `tests/test_build_audit.py` (`SecondAuditorTests`).

## Phase 7 implementation

Shadow deterministic controls run alongside the auditor and never block or speed a
release. `audit.py` defines `SHADOW_CONTROLS` (`path_rules`, `permission_detectors`,
`coverage_gate`, `diff_size_limit`), the thresholds `SHADOW_DIFF_LIMIT` (400 changed
lines) and `SHADOW_COVERAGE_MIN` (0.6), and `PERMISSION_PATTERNS`.

`evaluate_shadow_controls(paths, change)` evaluates a change descriptor and reports,
for each control, whether it would flag the change and why:

- `path_rules` flags any change whose paths start at the high tier under the
  deterministic path and module rules (`starting_tier`).
- `permission_detectors` flags diff text that matches permission-code patterns such
  as `is_admin`, `can_manage`, `has_permission`, `check_access`, `require_auth`,
  `Permission::` or role checks.
- `coverage_gate` flags a coverage below 0.6 or a missing coverage report.
- `diff_size_limit` flags more than 400 changed lines or a missing diff size.

`record_shadow(audit_id, change, auditor_verdict)` evaluates the controls and records
one row per control in the `shadow_controls` table: the control, whether it triggered,
its detail, the auditor's verdict, whether the control agreed with the auditor
(agreement means the control would have flagged exactly when the auditor's verdict was
`revise`, `ask` or `stop`) and the time. The change defaults `paths` to the audit's
recorded tier files and accepts `diff_text`, `diff_lines` and `coverage`. The method
returns the recorded rows with `agreed` and `total` counts. Shadow records never change
audit state and never gate deployment: `deployment_allowed`, `before_deploy` and
`deploy_gate` ignore them. `shadow_controls(audit_id)` lists the records and the
builder-visible snapshot includes them as `shadow_controls`.

Tests: `tests/test_build_audit.py` (`ShadowControlTests`).

## Phase 8 implementation

### 8.1 Auditor assignments — Current

The live setting `config/system/build-audit.json` holds the assigned agent id for each
of the four auditor roles: `prebuild`, `postbuild`, `second` and `docs`. An empty string
means that role is unassigned and its stage is skipped ("Unassigned stages"); with no
pre-build, post-build or second auditor assigned the audit pipeline is off and builds
run unaudited. The docs role only drives docs reviewer launches (see
"Docs reviewer launches"). Two optional keys hold no release: `report` (the report-only
auditor) and `steward` (Broker Steward); a third, `auditor`, is the agent the Builds page
remembers for the Build Auditor, and nothing runs from it. `config/system/build-audit.settings.json`
has a descriptor for `docs` only (`build_audit.docs`, type `agent_id`); the other keys are
excluded with a reason, so All Settings and the configuration composer cannot turn Blocking on. The file saves through the admin configuration API
(`GET/PUT /api/v3/admin/configuration/build_audit`) with a digest fence; its validator
is `crates/modules/configuration/src/build_audit.rs`.

Administrator → Builds has a collapsed **Auditors** section. Its heading shows how many of its
three entries are on and the saved choice for build audits, and "Unsaved changes" until Save.
It holds the **Build Auditor** (one agent) with **Off**, **Report only** and **Blocking**, the
Docs auditor and the Broker Steward. Off empties `prebuild` and `report`; Report only sets
`report`; Blocking sets `prebuild`. Each keeps the agent in `auditor`, which nothing runs from.
The page always saves `postbuild` and `second` empty. A file with both `prebuild` and `report`
shows as Blocking. The agent shown is the active key's; `auditor` is shown only while Off. An
agent without the ability its entry needs gets a warning that does not block saving. All entries
are saved together with a digest check (`web/admin/pages/builds/auditor-setting.js`). The app watcher records the model the auditor chat actually runs on: the
roster's model for the new chat's execution mode, resolved as message admission resolves
it (`audit_watch.rs` `auditor_model`). Browser coverage lives in
`web/admin/pages/builds/builds.browser.test.mjs` (desktop and phone widths, dark and
light themes).

### 8.2 Broker hooks — Current

The broker reads `config/system/build-audit.json` for the `prebuild` and `docs` assignments
(`audit.assignments`, `AUDIT_STAGES`; since R7 a filled `postbuild` or `second` key is ignored and starts nothing);
when no pre-build auditor is assigned the pipeline is off and builds run unaudited. `build_work begin` creates the audit record for the task and
sets the deterministic starting tier from the task paths, recomputed as paths change
until the intent is frozen. `build_work finish` snapshots the raw user messages and
task list supplied by the server (never model-typed text) and freezes intent version 1
before build admission; the audit database lives in the broker work directory.

Auditor launches go through a launch queue in that database. Each launch names its `mode` (`LAUNCH_MODES`; `prebuild` for the pre-build auditor, none for the others), which the app switches the auditor chat to. A small app watcher
(`crates/modules/administration/host/api/audit_watch.rs`) polls the broker every five
seconds through `v3_build_audit`, opens a session with the assigned agent, sends the
auditor message built by `audit.auditor_message` (role, raw request, frozen criteria,
changed paths, any evidence and note) and acknowledges the launch with the session id,
model id and model family. Before that message the watcher puts the chat in the launch's
`mode` (`enter_mode`); a launch without one keeps the agent's default mode. The modes and
their texts are in `docs/build-audit-modes.md`. A launch that cannot start gets no message
and is reported with the broker action `launch_failed`: at once when the agent lacks the
mode, and after a minute when the agent keeps refusing the chat (`REFUSED_FOR`), because a
busy database gives the same refusal for a moment. Every other error (creating the chat,
entering the mode, sending the message) is tried again at the next poll and reported once it
kept failing for two minutes (`LATER_FOR`), with the failing step and its status but not the
error's text. A failed poll (the broker unreachable) tries no launch, so it clears both clocks
(`forget_streaks_after`). When the report itself fails, the next one comes two minutes later. A 409 (chat limit, changed revision) clears that clock and is never reported; a
started chat, or a launch the broker no longer lists, clears it too. `build_work` has an `evidence` action so the builder
submits verification evidence per frozen criterion after deployment. `deploy_gate`
holds deployment until the pre-build verdict is `pass`, lets `revise` reuse the running
compile and cancels the job on `stop`. After deployment the post-build auditor is
launched; the high tier adds the second auditor with a different model family when
available. Auditor sessions run read/run only. Successful `prebuild_audit_verdict` and
`prebuild_audit_dispute_result` tool results are forwarded to the broker by
`src/ability_plugins.rs`, which records the verdict, finishes the launch and records
the shadow controls. Launches time out by tier policy: `low` and `normal`
go on unaudited, `high` holds for the user.

Tests: `tests/test_build_audit_wiring.py` (assignments, intent criteria, auditor
message, launch queue, deploy gate and the host `v3_build_audit` actions).

### 8.3 Audit cards — Current

The `v3_build_audit` broker action `pending` also returns every open card with its
owner, and `answer_card` records the owning builder's (or an administrator's) answer
and advances the audit. The app watcher delivers each card once into its builder
session as an `audit_card` chat component; the open chat receives the raised
`component_revision` on its session stream and reloads the snapshot. The card stays
read-only after the answer. When the audit snapshot's `launch_sessions` already holds the
raising stage's auditor chat, the card data carries its `auditor_session_id` and the chat
draws an "Open auditor chat" link (`web/chat/panels/auditor-link.js`); the id is looked up
once, when the card is delivered. The builder receives only the outcome as a note with its
next message and sees held criteria in the snapshot, never the auditor's wording.

A card or open audit whose owner has no app account (for example a task opened by the local
operator, owner `t480`) cannot be delivered. The watcher checks the owner with
`account_exists` first (`owner_app` in `audit_watch.rs`): when the account is gone it gives the
delivery up, writing `audit_delivery_given_up:card:<id>` or `audit_delivery_given_up:audit:<id>`
with the owner and reason into the administrator's store and logging "Build audit delivery
given up" once; later polls skip it silently. A failed lookup (database busy, store not ready)
is never taken as gone and is retried on the next poll, and nothing is ever delivered to
another account. The card stays open on the broker. Tests: `audit_watch.rs` `owner_tests`.

The watcher also settles cards the broker closed by itself: each card in `closed_cards` of the
`pending` page is marked answered in the builder's chat with the broker's note
(`settle_closed_card`). An answer already given stays, and a missing list means none. Tests:
`audit_watch.rs` `mode_tests`.

The link opens `/app?session_id=<auditor chat>`. An auditor chat is created with its
builder chat (`audit_builder_session_id`) and audit (`audit_id`) on its session record, so
the session tree nests it under the builder chat. The owner-only route
`GET /api/v3/sessions/{id}/audit-launches` (signed-in app only; embedded chats are refused)
returns each auditor's role, chat, status and, once finished, the verdict word, read from
the audit snapshot only when the snapshot's session is the requested builder chat; findings
and auditor wording are never returned. The chat draws these rows in the progress band
(`web/chat/panels/audit-launch-rows.js`) and rereads them every 30 seconds while an auditor
runs.

Tests: `tests/test_build_audit.py` (card delivery state, proceed/stop, low-tier
silence and gap, normal-tier hold), `tests/test_build_audit_wiring.py` (`pending` cards
and `answer_card` ownership), `crates/modules/administration/host/api/audit_watch.rs`
(card spec and id rules) and `crates/modules/chat/host/api/panel_answer.rs` (answer
validation). The chat draws the card in `web/chat/panels/panels.js` with no Dismiss button;
the server refuses to dismiss an audit card. A card about a finding (`batch` `finding`) names
its finding numbers ("From the build auditor · finding 3"), offers Proceed anyway, Fix it first
and Stop this change with an optional comment, and has no free-text row, because the broker
refuses text without a choice. Other cards keep their choices and a "Something else…" row.
Tests: `web/chat/panels/audit-card.browser.test.mjs`.

### 8.4 Feedback filing — Current

Each verdict finding may carry `cause` (one of `FEEDBACK_CAUSES`) and `area` (1-120
characters); the verdict tool (`prebuild_audit_verdict`) and
the broker check them. After recording a verdict the broker groups every finding with a
cause that is not `met` (`record_verdict_feedback`). `pending` returns the feedback still
to file (`pending_feedback`): one `submit` per unlinked record, from its first
occurrence, and one `occurrence` per later occurrence once the record has its Issue;
each request carries the error signature `audit-feedback:<cause>:<area>`. The app
watcher files them in the Issues tracker as the watching administrator and reports the
entry with `feedback_filed`, which links the record (`link_feedback`) on its first
filing and marks the occurrence delivered (table `feedback_deliveries`). A filing that
fails stays pending and is retried on the next poll.

Tests: `tests/test_build_audit.py` (`FeedbackTests`), `tests/test_build_audit_wiring.py`
(`pending` feedback and `feedback_filed`).

### 8.4a Post-build verdict delivery — Removed (R7)

**Removed (R7, 12-24).** `pending_verdicts` is gone; `pending` answers `"verdicts": []` for an older app, and `verdict_delivered` now
confirms only `builder_notes` (`pre`, `dispute` and `card-` ids; a `post` or `second` row is refused). History:

Pre-build verdicts reach the builder through its build job; post-build and second-auditor
verdicts land after that job finished. `pending` therefore also returns `verdicts`
(`pending_verdicts`): every `post` or `second` verdict not yet in table
`verdict_deliveries`, with its id, audit id, stage, verdict, audit state, builder
`session_id`, the owner's `user_id` (from the task's work item) and a short `summary` of
the findings that are not `met`. The app watcher (`audit_watch.rs` `deliver_verdict`)
sends one message into the builder chat as its owner, with client message id
`audit-verdict-<verdict id>` so a retry never posts twice. The message starts with
"[From the build auditor, not the user." so neither the builder nor the user reads it as
a user message (`verdict_note`); it names the verdict and, for
`revise`, `ask` or `stop`, what to do next; it then calls the administrator action
`verdict_delivered`, which marks the verdict delivered (repeats are no-ops). A delivery
that fails stays pending and is retried on the next poll.

`pending` also returns `builder_notes` (`_audit_builder_notes`): for each in-app audit, the newest undelivered
pre-build send-back or dispute result (id `ver-…`) or user answer about a finding (id `card-…`), with the builder text
to post. Older ones are marked delivered without being sent. The app confirms each with `verdict_delivered`; for a
`card-…` id the broker remembers it as a notice, since `verdict_deliveries` refers to verdicts. A local task's notes go
to its blocker board instead.

Tests: `tests/test_build_audit_wiring.py` (`pending` verdicts and `verdict_delivered`),
`audit_watch.rs` (`a_post_build_verdict_note_names_the_verdict_and_next_step`).

### 8.4b Send-backs and dispute results in the builder chat — Current

The broker's `pending` page lists `builder_notes`: one entry for a send-back or a dispute
result (id `ver-…`) and for an answered question about a finding (id `card-…`), each with its
complete text. The app watcher (`deliver_builder_note` in `audit_watch.rs`) sends it into the
builder chat as its owner, marked `[From the build auditor, not the user.` (`AUDITOR_NOTE` in
`crates/modules/chat/src/lib.rs`), with message id `audit-note-<id>`, then acknowledges it with
`verdict_delivered`. The same id never posts twice; a text over 15,000 characters is cut with a
pointer to the release job. A deleted or closed chat is acknowledged without a message, so a
chat reopened later never gets that note. Such a
message never counts as a user request in the task list (`record_task_request`) nor in the
frozen intent or later messages (`intent_record`). Neither does a message the user types that starts with the
same mark; only the chat's owner can do that to their own chat. Local tasks never appear in the list; their
texts go to the blocker board. The answer's `next` text is for local sessions; the app does not
send it. Tests: `audit_watch.rs` `note_tests` and `tests`, `src/storage/task_list_tests.rs`.

### 8.5 Release behaviour while audited

- The auditor brief carries a bounded unified diff of the task, with checkout paths
  (no `v3/` prefix), because an auditor cannot open the builder's unreleased copy.
- The deploy gate waits for the verdict instead of failing the job. A built release
  parks while it waits, and a release that cannot park polls every 10 seconds
  (`AUDIT_HOLD_POLL_SECONDS`) with a "Waiting for the build audit" progress note; both give
  up after `park_after_minutes` or on cancel (see Parked releases). A high-tier
  timeout opens a stage card with "Proceed on best guess" and "Stop this change".
- Releases by the local operators (`LOCAL_OPERATORS`) are audited (see Local operator releases).
- A completed audited release's `next_step` names each frozen criterion still missing
  builder evidence and the `build_work action=evidence` call, since the post-build
  auditor starts only once every criterion has evidence.
- A failed job whose phase history never reached a live install step
  (`installing_prepared_assets`, `switching_ui`, `stopping_loop`; `EFFECT_PHASES` in
  `build-service/scheduler.py`) is not a live effect, so a task held by the deploy gate can
  be abandoned at once.

### 8.6 Tests review — Current

Every finding from either auditor carries `tests: {coverage, missing_cases}`. Coverage is
`adequate` (a test fails if the criterion breaks), `weak` (tests would miss a likely
break), `missing` (behaviour changed and nothing tests it) or `not needed` (prose,
configuration or other changes no test can check). `weak` and `missing` list each test
case to add, one line each, at most eight. Both `runner.py` files and the verdict tools'
`tool.json` definitions require the field; the broker accepts findings without it and counts them as not reviewed.

The pre-build auditor makes a code change with `missing` tests `not met`, naming the tests
in `required_change`, so the builder writes them in a fix round before deployment. The
post-build auditor checks that the asked-for tests were added and test the criterion
rather than the code as written. Auditors never write tests.

Tests: `tests/test_build_audit_tests_review.py`, `tests/test_build_audit.py`
(`TrackerTests.test_weak_tests_must_name_cases`).

### 8.7 Performance tracker — Current

App → Performance tracker (`web/admin/pages/performance/`, route `#/admin/performance`)
shows how builder agents and auditors perform over the last 7, 30, 90 or 365 days.

Every number is counted by `AuditStore.metrics(window_days)` from the audit store
(broker action `v3_build_audit metrics`, administrators only); none is model-written, and
the snapshot's `digest` is the same for the same records:

- Totals: audits by state and tier, audit cards (open), user overrides, bugs after a
  pass, and criteria the builder fixed (found not met, later met).
- Problems: not-met and partly-met findings split by root cause into fixable (unclear
  intent, missing guidance, missing or weak tool), model limitation, auditor false
  positive and unclassified, plus counts per area.
- Tests: findings by coverage and the number of test cases asked for.
- Auditors, per role and model: verdicts by kind, timeouts, median seconds from launch to
  verdict, findings by verdict and tests, and criteria the pre-build auditor called met
  that a later stage found not met.
- Builders, per builder chat: audits, complete, stopped, problems, fix rounds, tests
  missing, cards and evidence given. The app adds each chat's agent and model
  (`crates/modules/administration/host/api/performance.rs`).
- Report-only results (`report_only`): the totals of the report-only auditor for the same
  window. It lists only outcomes that occurred, so a missing outcome inside it is 0.
- Blocking audits (`pipeline`): releases, send-backs, findings that held, pauses, disputes by
  result, and three waits (release waiting only for its audit, audit waiting for a free
  auditor, finish to verdict). The time a release waited only for its audit may include a
  short wait for another release. Below the waits, the row "Late audits" (`pipeline.late`)
  counts releases that went live without a pre-build verdict: Waiting, Running, No proven fault,
  Proven faults and Never audited; without `late` it reads "not measured".
  While build audits are Off or on Report only, one line under the heading says nothing is being held now (the
  setting from `GET /api/v3/admin/configuration/build_audit`, `readAuditor`; without an answer there is no line).
- The Builds page shows a release's `late_audit` as one line under its "Changes:" line
  (`lateAudit` in `web/admin/pages/builds/release-state.js`), read from the task's newest release job only, so a
  continued task never shows its older release's result; "never audited" and "faults found
  after release" also turn its Recent chip to the warning tone and join its spoken name.
- A missing `report_only` or `pipeline`, or a missing field in `pipeline`, reads "Not
  measured", never 0.
- The 50 most recent audits.
- Scout: the one section not counted by the broker. The app adds `scout` from its own
  `scout_events` table (see [scout.md](scout.md), "Measurements"); it is not in the
  snapshot's `digest` or the written summary.

The written summary: **Write summary** (`POST /api/v3/admin/performance/summary`) starts a
chat with the second auditor agent (else the post-build, else the pre-build auditor, else the
report-only auditor, which only the setting file names) whose
one message carries the metrics and asks for a plain summary that uses only those numbers
and ends with at most three changes to make. The chat is keyed by the metrics digest, so
unchanged numbers reuse it. The report-only totals are left out of its text, because the
digest does not cover them. The broker records it (`summary_record`, table
`tracker_summaries`) and the page shows its latest reply.

The snapshot also holds `pipeline` inside the digest: send-backs, blocking findings, disputes by result
(and "no answer"), `wait_seconds` (time a release waited only for its auditor; it may include a short wait for another
release), slot waits, finish-to-verdict seconds, releases, releases not audited, pauses and late audits. The
`metrics` action adds `report_only`, the report-only auditor's totals, outside the digest.

Tests: `tests/test_build_audit.py` (`TrackerTests`, `DisputeTests`), `performance.rs` unit tests.

## End-to-end demo audit

`tests/test_build_audit_demo.py` runs one complete audit of a trivial docs change
(fixing a typo in this document) through the pipeline:

- The audit starts at the deterministic `low` tier with paths `docs/build-audit.md`,
  snapshots the raw user request and builder task list, and freezes intent version 1
  with the single criterion `typo-fixed`.
- The `prebuild` auditor is registered with the read-only `prebuild_audit` ability.
  Its verdict is produced by the real isolated `abilities/Administrator/prebuild_audit/runner.py`
  and recorded through `record_verdict`; the audit reaches `prebuild_passed` and
  `deploy_gate` returns `allow`.
- `mark_deployed` completes the audit at once (R7: no post-build stage).
- Shadow deterministic controls are then recorded for the change: all four controls
  stay untriggered and agree with the `pass` verdict.

## Docs reviewer launches

The docs reviewer is a separate agent (the `docs` role) that runs outside the audit state
machine and never holds or blocks a build. After a release of any kind completes, the broker finds
the docs pages whose `covers` front matter matches the release's changed code paths and queues
one launch asking the reviewer to file one follow-up issue with the faults it confirmed in the code
(stale or missing text, broken file and symbol pointers) that no open issue reports yet, and nothing
when there are none. The daily run is switched off (`scheduler.docs_daily`, default false; the timer's request then
answers `skipped`). When it is on, a daily timer queues one more launch that asks the reviewer to
fix open docs follow-up issues in a docs-only release; its request is retried for up to 5 minutes
while the broker is restarting. Launches use their own queue, not the
audit tables, so an audit never waits on them; with no docs agent assigned nothing is queued.
The app starts the reviewer's chat from that queue and reports how its run ended (`docs_ended`,
`report_ended_docs_review`): `finished`, or `failed` with the reason. A failed run, such as an
expired model login, is also filed as an issue, because no release waits for it.

Tests: `tests/test_docs_launches.py` (covering-doc matching, the launch queue, the release
and daily messages, the daily timer and its retry).

Limits:

- Only pages with `covers` front matter trigger a launch: this page and the main back-end specs have it.
- `docs_audit_verdict` checks the decision's shape and returns it. Nothing stores or
  forwards it, so the verdict lives only in the reviewer's chat, and its `follow_ups` are
  not filed by themselves: the reviewer files the follow-up issue with `issue_write`, which
  needs the Issue Reporting ability.
- The `docs_audit` ability itself is read-only. The daily run asks the reviewer to edit docs,
  release them and resolve issues, which also needs the Codebase Admin file tools, the Host
  Admin `build_work` tool and Issue Reporting on the docs agent. Nothing checks for them.
- The reviewer runs on whatever model its agent's roster gives it. `DOCS_AUDITOR_MODEL`
  (Haiku 5.5 at low effort) is the recommended model; nothing applies it.

## How critical the pre-build audit is

The `prebuild` mode and the `prebuild_audit` skill ask the auditor to judge the requests and then to try to break the change: read every diff, follow what uses the changed code, and walk failures, concurrency, access, data loss and cost. The brief's "Guides for this change" (`review_guides`, `REVIEW_GUIDES`) lists the project guides that fit the changed paths and up to 6 docs pages covering them. With `file` (and `from_line`) the task view returns any finished source file of the unreleased draft (`Broker._audit_draft_file`), because the checkout still holds the released version; paths outside the task's tree and inspection data are refused, and no link is ever followed (`_audit_read_inside` opens each folder from the one before it, because the broker reads as root and a builder can change its draft meanwhile).

The brief stays under `AUDIT_MESSAGE_BYTES` (60000). The user's raw request keeps at least `AUDIT_REQUEST_CHARS` (8000), and the diff is cut first.

## Report-only auditor

The report-only auditor is the choice **Report only** for the Build Auditor on the Builds page (role `report` in `config/system/build-audit.json`); the page never sets it together with Blocking. It is a trial of the pre-build auditor. After a finish it judges the release with the same brief and tools, and its verdict is only recorded: it never holds, fails, delays or marks a release, asks nobody and notifies nobody. It can run while the pre-build auditor is unassigned or beside it.

- `Broker._report_start` runs after the job is queued, in its own thread on a copy of the task; an error there is only logged.
- Its audits live in a database of their own, `audit-report.sqlite` (`Broker.report_audit`). The job and the task carry no link to them, and the deploy gate, cards, notices and the off switch read only the ordinary database. The performance tracker shows its totals in a section of their own ("Report-only results", from the `report_only` key of `metrics`).
- The app starts these auditors from the same `pending` page; `_report_request` answers their calls. Failed runs are retried at once, each with a time limit of its own.
- At most `REPORT_AUDITORS` (2) run at once. The others wait their turn, up to 2 hours (then listed as `never started`), and an auditor's time limit counts from its start.
- An unchanged version is judged once. A changed one gets a new full audit, not a second look. Broker installs are judged at finish, not before they go live.
- `buildctl audit report [--hours 24]` lists each audit's outcome (`no verdict` when every run failed or was too slow), its time, failed runs and unmet findings with their harm, and the totals.

Tests: `tests/test_build_audit_wiring.py` (`ReportOnlyTests`).

## Where the code is

- `build-service/audit.py`: the audit store, verdict recording, deploy gate and shadow controls; `DocsLaunchStore`, `docs_covering`, `docs_review_message`; disputes: `dispute_claims`, `check_dispute`, `open_dispute`, `ask_about_findings`, `check_results`, `record_dispute`, `settle_dispute`, `end_dispute`, `builder_text`, `undelivered_notes`, `dispute_message`
- `build-service/host.py`: `_audit_begin`, `_audit_queue_wait`, `_audit_operator_view`, `_docs_release_launch`, `docs_daily_request`; disputes: `_audit_dispute_request`, `_audit_dispute`, `_audit_dispute_result`, `_audit_quote_found`, `_audit_builder_notes`, `_audit_hold_clock`, `_audit_gate`
- `build-service/lifecycle.py`: `install_nightly_tests` (the daily docs timer)
- `build-service/buildctl.py`: the `docs-daily` command; `audit_command`, `audit_exit`
- `crates/modules/administration/host/api/audit_watch.rs`: `start_docs_launch`, `open_auditor_chat`, `enter_mode`, `settle_closed_card`, `deliver_builder_note`
- `abilities/Administrator/prebuild_audit/runner.py`: `respond`, `dispute_results`
- `src/ability_plugins.rs`: `forward_verdict`, `dispute_request`
- `abilities/Administrator/docs_audit/runner.py`: `respond`, `check`
- `crates/modules/configuration/src/build_audit.rs`: `ROLES`, `DOCS_AUDITOR_MODEL`, `validate`
- `config/system/build-audit.json`: the auditor assignments, including the `docs` role
- `config/system/build-audit.settings.json`: the setting descriptor of the `docs` role (section 8.1)
- `web/admin/pages/builds/builds.js`: the Auditors section of the Builds page
- `web/admin/pages/builds/auditor-setting.js`: `readAuditor`, `writeAuditor`, the Build Auditor's choices
