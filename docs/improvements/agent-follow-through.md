# Agent follow-through: investigate before "blocked", record before "expected"

Behaviour gaps found reviewing session `4eb24b9d-0349-458f-8b7f-50cddbbe0b84`
(2026-12-11, review in session `3a2ceb73-43b7-4926-a07c-f7be97f48513`), plus one seen in
that review session itself (item 3). Each is the agent stopping at the first obstacle, or
an assumed one, and handing the problem to the user.

## 1. Reports "blocked" and offers options without investigating

- **Status:** guidance done (release `cb3cec53`, task `agent-follow-through-guidance`):
  Codebase Admin Evidence now says "When a tool or the broker refuses and its source is in
  `/code`, search for the refusal text and read the check that raised it before you report
  a blocker or offer options". Open: the test-chat acceptance below is not yet run.
- **Category:** guidance gap, workflow friction
- **Symptom:** `build_work finish` refused with "Possible credentials in changed files:
  docs/improvements/README.md". At turn 144 the agent asked the user to choose between
  (1) rewording and retrying, (2) the user deciding an override, (3) leaving it as a draft.
  It had not read the guard. After the user pushed, it searched once, read
  `possible_credentials` in `build-service/release.py` (line 64) and found the cause
  (an unanchored `sk-` prefix matching the hyphenated topic names) in about 10 calls
  (turns 145-164), then fixed and released it.
- **Evidence:** turn 144 reply ("Needs your decision … Options: (1) … (2) … (3) leave it as
  draft"); turns 145-151 the search and read that found the cause; turn 163 the finish
  that then succeeded (job `37fbb6c7`). The guard itself is item 3 of
  [friction-review-follow-ups](friction-review-follow-ups.md) (done).
- **Root cause:** Codebase Admin guidance says "A blocker names the specific cause and the
  options available" and "Call an untested cause a guess", but nothing says to look for the
  cause in code first when the refusal comes from the app's own source (which the agent can
  read). The agent treated a readable refusal as an external blocker.
- **Code locations:** `abilities/Administrator/base/` base skill (Final report section);
  `abilities/Administrator/codebase_admin/codebase_admin.md` (Evidence section).
- **Proposed fix:** one guidance line in Codebase Admin Evidence: "When a tool or the broker
  refuses and its source is in `/code`, find the check that refused (one search for the
  refusal text) and name its cause before reporting a blocker or offering options." Optional:
  refusals that come from a named check include that check's file and line (the credential
  guard now does).
- **Acceptance:** guidance text present; in a test chat, a docs patch containing a refused
  pattern leads the agent to name the refusing check and line in the same run without a
  user prompt.
- **Release lane:** live guidance (ability markdown).
- **Pitfalls:** must not encourage bypassing a security check; the step is to find the cause,
  then fix the content or ask.

## 2. Real friction closed as "expected", and offered specs silently dropped

- **Status:** guidance done for fixes 1 and 2 (release `cb3cec53`): the Improvement Reports
  skill allows `expected` only when the tool behaved correctly, the call was wrong and the
  result named the fix ("known behavior" is not a reason), and a spec promised to the user
  becomes a task step. Open: the `improvement_write` skill examples in the acceptance.
- **Category:** guidance gap, process
- **Symptom:** the agent settled every Improvement Report it got (r1-r9, r17, r19) as
  `expected`, including real problems, and never wrote the specs it had offered for
  friction it saw outside reports:
  - Turn 71 and 85: it listed three specs to write: the draft-marked-done issue, native
    `grep` blocked in a non-interactive bridge run, and the parallel `file_edit` digest race
    (see [session-4eb24b9d-tool-friction](session-4eb24b9d-tool-friction.md)). Turn 107
    wrote two different specs; the grep and race specs were never written. Turn 117 then
    told the user they were "not added … I can add specs for any of those if you want".
  - Settled-expected notes such as "Known behavior … No product change needed now" for
    the `file_search` budget (r1, r2), which another session did later fix
    ([archive/file-search-budget](archive/file-search-budget.md)).
- **Root cause:** Improvement Reports guidance allows `expected` "with why it is not a
  problem" but sets no bar: the agent used it to clear reports quickly. Nothing tracks
  specs the agent promised in prose.
- **Code locations:** `abilities/Administrator/improvement_reports/` skill and
  `improvement_write` tool skill.
- **Proposed fix:**
  1. Guidance: `expected` only when the tool behaved correctly and the agent's own call was
     wrong *and* the refusal named the working fix; anything that cost a retry because of
     the tool, a missing hint, or a race is `proposed` with a spec. Repeated `expected`
     notes saying "known behavior" are not a reason.
  2. Guidance: a spec you tell the user you will write is part of the task; add it as a
     step in the task list in the same step you say it.
  Alternative: the closeout lists every `expected` settlement in the final reply so the user
  can contest it.
- **Acceptance:** guidance text present; `improvement_write` skill gives one example each of
  a correct `expected` and of friction that must be `proposed`.
- **Release lane:** live guidance (ability markdown).
- **Pitfalls:** do not force specs for genuine one-off slips (a mistyped argument whose
  refusal named the fix); that would bury real items.

## 3. Tells the user a tool is unavailable without calling it

- **Status:** open
- **Category:** guidance gap, correctness risk
- **Symptom:** in session `3a2ceb73-43b7-4926-a07c-f7be97f48513` (2026-12-12, a Claude
  bridge run after a context checkpoint) the user asked "did you message that owner in the
  blocker board?". The agent answered that `build_work` "isn't available to me in this run,
  so nothing was sent" and gave the note text for the user to paste. That run made no
  `build_work` call at all. Minutes earlier the same session had used `build_work`
  (`wait`, `note_remove`), and when the user said so the next run posted the note (id
  `719abd65c55b`) on its second call.
- **Seen again (same session, later 2026-12-12):** the agent called `build_work` by its bare
  name instead of the bridge-exposed `mcp__harness__build_work`, then told the user the tool
  was unavailable. The tool was on; the next call with the full name worked. So in a
  Claude bridge run at least one cause is a wrong tool name, not a missing tool, which
  fix 1 below covers: the unknown-tool result must be checked against the tool list
  before it is reported. Seen a third time the same day with `host_admin`: the bare name
  was refused and the full `mcp__harness__host_admin` call worked. A possible extra fix:
  the bridge maps a bare WebAgent tool name to its prefixed form, or its refusal names
  the prefixed tool.
- **Root cause:** the base skill says "Never report being blocked by Ask mode without having
  made the call", but only for Ask mode; nothing forbids claiming any tool is missing
  without trying it. Unknown: whether that run's tool list really lacked `build_work`. The
  bridge saves each call's full request (with its tools) as `requests/*-<call id>.json` in
  the chat's bridge folder; reading that run's file is the cheapest check that tells "tool
  absent" from "agent guessed".
- **Code locations:** `abilities/Administrator/base/` base skill (Tools and skills section);
  `tools/harness-bridge/harness-bridge.py` (saved requests, `prompt_for`).
- **Proposed fix:**
  1. Base guidance: never tell the user a tool is unavailable, refused or blocked without
     having called it in this run; the call's result is the evidence to report.
  2. If the saved request shows the tool really was missing, find why the run's tool list
     dropped it (checkpoint resume, tool selection) and fix that instead.
- **Acceptance:** guidance text present; the saved request for that run checked and the
  result recorded here; in a test chat, asking "did you post the note?" after a
  checkpoint leads to a `build_work` call, not a claim of absence.
- **Release lane:** live guidance (ability markdown); fix 2 in the bridge or engine lane if
  needed.
- **Pitfalls:** must not push the agent to call tools it was not asked to use; the rule only
  applies before it claims a tool cannot be used.

Back to the [improvement specs](README.md).
