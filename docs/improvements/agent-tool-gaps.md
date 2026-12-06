# Agent tool gaps

Found 2026-12-06 in session "Present chat panel updates" (chat focus and scroll
fixes, commits `582371fd`, `99c11dfe`).

## 1. `request_credential` refuses the `_action` its schema lists

- **Status:** open
- **Category:** tool schema mismatch
- **Symptom:** the tool schema offers `_action` (stable intended-action ID), but
  the call is rejected.
- **Evidence:** result `request_credential: unknown argument '_action'; expected
  one of create_url, label, name, origin` (`error_kind: invalid_arguments`).
  The retry without `_action` succeeded and recorded action
  `action-9e3da7a1-6309-4ba6-8485-0ac2f13acb4b`.
- **Unknowns:** whether the schema generator adds `_action` to every protected
  tool while this tool's argument parser does not strip it.
- **Code locations:** the request_credential tool's argument validation and the
  schema builder that adds `_action`; re-verify by searching
  `unknown argument '` and `_action`.
- **Proposed fix:** strip and honour `_action` before argument validation for
  every protected tool, as other tools do; alternative: drop it from this
  tool's schema.
- **Acceptance:** `request_credential` with `_action` succeeds; a repeat with
  the same `_action.id` is recognised as the same action.
- **Release lane:** normal release (Rust tool code).
- **Pitfalls:** do not weaken the repeat guard or approvals.

## 2. `publish_main_message` without text published the wrong draft

- **Status:** open
- **Category:** tool behaviour
- **Symptom:** called with no `text` to publish the message written just
  before it, it published a different, short status line from the same step,
  not the long message (a poem) the agent intended. Seen twice.
- **Evidence:** the activity log recorded the published text as "Poem 1 is
  posted below..." while the poem itself stayed private; repeated with the
  first test-instructions message. Passing `text` explicitly worked every time.
- **Unknowns:** how the harness picks "the message written just before the
  call" when a step's visible text is summarised or rewritten.
- **Proposed fix:** bind publication to an explicit draft identity, or publish
  exactly the text immediately preceding the call in the same step; if
  ambiguous, refuse and ask for `text`.
- **Acceptance:** a step with one long message followed by the call publishes
  that message verbatim.
- **Release lane:** normal release (harness).
- **Pitfalls:** never publish text the agent marked private.

## 3. No browser for diagnosing UI bugs

- **Status:** open
- **Category:** workflow friction (diagnosis)
- **Symptom:** the agent could not reproduce a panel field losing focus. It
  took two wrong hypotheses, a release adding console logging
  (`582371fd`) and one removing it (`5dda78c0`), and three user test panels.
- **Evidence:** this session had no browser_read/browser_input tools; the
  root cause (`placeCards` in `web/chat/transcript/placement.js` re-inserting
  the card on every update) was found from the user's observation that a
  resized textarea kept its size.
- **Proposed fix:** either give UI-debugging sessions Browser Control, or keep a
  permanent, opt-in focus and scroll trace in the chat (a
  `localStorage` switch documented in `ui_design`) so diagnosis needs no
  release. The removed trace is in commit `582371fd`
  (`web/chat/messages/messages.js`).
- **Acceptance:** an agent can record what blurred a field and what scrolled
  the transcript in a live chat without a code release.
- **Release lane:** UI release for the trace; policy change for browser access.
- **Pitfalls:** a permanent trace must stay off by default and log no message
  content.

## 4. Live-file guidance names a tool agents do not have

- **Status:** done 2026-12-06: `checkout_edit` carries its own guidance when
  enabled, so every mention was removed from the `file_edit`, `file_list`,
  `file_write`, `python` and `shell` skills. Rule: no other guidance names it.
- **Category:** guidance gap
- **Symptom:** the `file_edit`/`file_list` skills say live files (listed in
  `/code/live-files.json`) "are edited with checkout_edit", and the Codebase
  Admin skill says they "are edited in place". No `checkout_edit` tool is in the
  agent's tool list, and a plain `file_write` to `docs/improvements/...` was
  refused.
- **Evidence:** `file_write docs/improvements/broker-release-reporting.md`
  returned `error_kind: broker_rejected`, "No current broker work; start with
  action=begin". The same write succeeded inside broker work
  `improvement-specs-and-guidance` and shipped as `plugin_deploy`
  (job `b11ecb1d`).
- **Fix:** removed the `checkout_edit` references; live files are changed
  inside broker work like any source and ship in the fast `plugin_deploy` lane.
- **Acceptance:** guidance names only tools the agent has; following it on a
  live file succeeds on the first call.
- **Release lane:** live file (guidance).

Back to [improvements](README.md).
