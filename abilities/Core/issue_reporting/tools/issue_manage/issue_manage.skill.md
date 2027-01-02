---
id: issue_manage
title: Audit and edit the shared issue tracker
when_to_use: Triage tracker rows and their relations, verify premises against code, park deferred work, mark fixes unverified, resolve entries with the delivering commit, close false alarms with a reason.
default_mode: on_request
owner_tier: [administrator]
minimum_access: administrator
keywords: issue, tracker, triage, relate, verify, resolve, revise, deferred, unverified, claim, lease, release, needs_review
---

# issue_manage: audit and edit the shared issue tracker

## Close what you fixed

Closing an entry is the job of whoever fixed it, never the user's. Don't leave it open for them
or ask them to close it.

- A release marks the entries its task named `unverified`. Once it is live, check the behaviour
  yourself (the failing call, page or log line again), then `resolve` with `status: resolved`, the
  commit and a note of what you checked. Do it before you report the work as done.
- Resolve the related entries the same fix settled too, and any entry you come across whose fault
  you have checked is already fixed in current code, with the commit that fixed it.
- Leave it `unverified` only when you cannot check it yourself: comment what is missing, and tell
  the user that. Never resolve on a guess, or while a cause of the entry is unsettled.
- An entry another live attempt holds is that worker's to close.

## Work the queue

Work in this order, and write what you actually verified.

- Start with `issue_read search` (a `status`, a `feature`, or `query` words). One report
  usually has related rows: read a row with `issue_read get` before changing anything.
- Verify before anything else: check the row's premise against current code and stamp it
  with `verify` (`entries`, `commit` = the commit you checked, optional `note` for what
  you read). A verification is evidence about a premise; it never changes a status.
- Triage the relations a filing created: `suggested` is the machine's word-overlap guess.
  Confirm with `relate` (`entry`, `into`, `kind: same`); reject with `unlink`, which
  records the dismissal for the calibration instead of deleting it. `regards` points at a
  row without reopening it — the kind a new report that resembles a fix gets.
- A recurrence after a fix classifies three ways: the issue returned (keep the new row
  open; its `regards` link names the old fix), a detection flaw (unlink it and note why
  the signature is too broad), or a new issue that only resembles the old one (unlink,
  work it alone).
- Park work you are not doing now with `set_status` (`entries`, `status: deferred`), and
  unpark the same way. `deferred` is a drawer, not a refusal: duplicate matching skips it
  and detection never reopens it.
- When a fix is released but nobody has confirmed the behaviour, use `set_status` (`status:
  unverified`, required `commit`, optional `note`) or `resolve` (`status: unverified` with
  commit and note). The commit is stored in `resolution_commit` but `resolved_at` stays
  unset; duplicate intake links later reports `regards`, not `suggested`.
- Mark an unverified fix `resolved` only after confirmation, which is your own check and not the
  user's, with `resolve` (`status: resolved`, the commit and a note recording what was confirmed). `resolve`
  stores the commit and note on every entry it changes.
- Close what needs no fix, also a false alarm, with `resolve` (`status: wontfix`) and a `note`
  that says why. It takes no `commit`: never name an unrelated one.
- An entry's occurrences are grouped into `causes` by `issue_read` `get` (error text up to
  its first clause, ids, numbers and paths masked). A counter usually mixes several causes, so
  close them one by one with `resolve_cause` (`entry`, `cause` copied exactly, `status:
  resolved` with the fixing `commit`, or `expected` for a refusal working as designed).
  Resolve the whole entry only when every cause is settled. A cause with `came_back: true`
  was seen again after its verdict: the fix did not cover it.
- Settle each cause from its real call (the occurrence `meta` pointers), as one of: a code
  defect (fix it); unclear guidance or refusal text making agents call wrong (fix the
  skill, `hints` or the refusal so it names the bad argument and the next step); or correct
  behaviour (`expected`, only when the refusal already names the problem and next step).
- `clear_tool_text` (`entries`) replaces tool output text that older intake rules kept in
  app-filed entries (detail and the occurrence notes the app wrote) with `[tool output removed]`;
  notes people or agents added stay as written (`left_alone`). Notes from before 2026-12-19
  17:31 -0500 carry no pointers, so they count as left alone too unless you pass `older_than`
  (a Unix time no later than 1797719495): notes without pointers written before it are cleared
  and counted as `older`. Run it first without `confirm` to see the counts, then with
  `confirm: true`. It refuses entries a person
  or agent filed, deletes nothing, and the cleared notes' causes merge into one. Only on the
  administrator's instruction.
- `resolved` and `unverified` need the `commit` that fixed it. A resolved entry is never reopened: later occurrences file a
  new entry, so resolving every entry starts a fresh baseline.
- Correct wording or a misfiled entry with `revise` (`entry` plus any of `title`, `body`,
  `detail`, `error_signature`, `feature` to move it, `kind`): the replaced text is kept as a comment, so a correction never
  erases history. A closed row can still be refiled with `feature` or `kind` only; its text
  stays as it was closed.
- `resolve` lists entries it left unchanged in `skipped`, with the reason for each in
  `skip_reasons` (missing, or already closed so its note was not stored). Add a `comment`
  to a closed entry instead of resolving it again.
- Duplicate rows in the same feature fold with `merge` (`entry` into `into`), which keeps
  `merged_into` pointing at the canonical row. `set_priority`, `feature_rename`,
  `feature_merge` curate.
- Working on entries: `claim` once (`entries`, optional `broker_id` and `lease_minutes`)
  and keep the `attempts` ids it returns. A broker task that names the issues (its summary,
  request or `issues` at begin) claims and finishes them by itself, so skip both calls then.
  While your broker task is open it keeps the lease alive; without one, `touch` (`attempts`)
  before the lease (default 30 min) runs out. When the lease lapses the entry leaves
  `in_progress`: `open` if your task changed nothing, `needs_review` if it applied or released.
- Finish with `resolve` passing your `attempts`. Stop early with `release` (`attempts`,
  `reason` `blocked`, `deferred` or `gave_up`, and a `handoff` note for the next worker).
  A `skipped` or `refused` reason naming another attempt means someone holds it: leave it,
  or take over with `force` and a `reason` (their task gets a note). A stale id's reason
  names the attempt that replaced it. `set_lease` (`attempts`, `lease_minutes`) changes one
  attempt's lease.
- `needs_review`: someone's lapsed work may have landed. Check the linked task or commit in
  the entry's `attempts`, then `resolve` it, `claim` it to continue, or `set_status` `open`.
- Read the calibration with `issue_read` `calibration` before touching the threshold:
  `same` verdicts above the `match_score` and `dismissed` ones below it mean it separates
  the verdicts well; mixed bands mean it is too loose or too strict.
