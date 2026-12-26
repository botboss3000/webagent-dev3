---
status: spec
summary: Incoming-message review - who is reviewed, states, what a refused message gives back, scheduler
covers: crates/modules/manager/src/*, crates/modules/manager/host/*, crates/store-host/src/review_context.rs, crates/store-host/src/review_outcome.rs, crates/modules/chat/host/followup_queue.rs, web/pages/agent/identity/manager.js
---

# V3 session manager — incoming-message gate

This is an independent V3 implementation. No V2 manager prompts, configuration,
contracts, or runtime code are imported.

The agent Identity page has Review incoming messages and Acceptance criteria.
Agent owners and delegated administrators edit these through the existing
revision-fenced Identity API. Review defaults off. Enabling requires nonempty
criteria and an authorized Manager model, the role the review runtime resolves
(`manager/src/runtime.rs`; its own appointment, else Default). Review applies to
visitors; the agent's owner and the members its owner or agent administrators added by hand skip it unless Also
review staff (`review_staff`) is on. A member who only has an app login, or whose membership
record cannot be read, is reviewed like a visitor. Messages the server writes itself (background
results and answers to an agent's request, `prepare_notice`) are not reviewed; a message another
agent sends is, and so are events from a website widget's page. Existing permissions,
account ceilings, provider ownership, CSRF and session ownership remain mandatory.

## Testing a message

Below the settings, an owner types a message (and, if wanted, one earlier visitor message and the
agent's reply to it) and presses Test. `POST /models/agents/{id}/review-test` asks the reviewer with
the live request, model, backups and time limits (`Runtime::try_message`) and the prompt as typed,
saved or not. Nothing is stored, no chat or run starts, and the agent does not get the message. Only
those who may edit the agent can use it, 200 times a day each. Invented messages with the right
verdicts are in `crates/modules/manager/tests/review_cases.json`.

## Lifecycle

The chat API validates a submission and pins the agent run inputs and manager
criteria/model plan. With review enabled, one transaction stores the visible user
message, attachments, retry receipt, private manager_review document and
manager_pending session pointer. It creates no run or model-facing interaction.
The message keeps its actual user-owned session ID. Until it is accepted its `message_meta` says
`context_eligible: false`, so no model or tool reads it, in a shared chat too.

A message sent while the agent works joins the chat's follow-up queue instead and is reviewed
there (`chat/host/followup_queue.rs`), with the same time limits and its own two places. Refused or
failed, its queue entry ends as `rejected`; it is never held for a later try.

A separate manager scheduler in the existing loop process claims pending reviews.
There are at most two concurrent reviews, independent of agent run concurrency.
The tool-free call to the Manager model has the administrator's criteria in its trusted
instructions and sees, as untrusted data (`incoming_message::input`):

- the submitted text and what the visitor attached, without the lines the app adds for the agent;
- whether the message answers a panel the agent showed;
- the approved conversation before it (`store-host/src/review_context.rs`): the visitors' last four
  messages the agent may read and the agent's closing replies between them, at most four, each
  shortened. Refused and undecided messages, what the agent wrote between tool calls, other
  agents' messages, notices and page events are left out, and so are the replies a forked chat copied.

A message is acceptable when it meets the criteria itself or directly continues the approved
conversation ("yes", "the blue one"); a new subject must meet the criteria itself. A greeting,
thanks or goodbye passes unless the criteria exclude it. The model must return
exactly {"verdict":"acceptable"} or {"verdict":"unacceptable"}, bare or in one Markdown code block.
It never receives the working agent's tools or publishes assistant text.

Acceptance atomically creates the queued agent run and its user interaction,
removes the pending pointer and records the verdict. The message also becomes a request of the
chat's task list only then, and a form it answers for an outside agent is settled only then.

A message can use up things as it is sent: the panel it answers, the outcomes of panels closed
without a message, and the one reminder that work was stopped. The review record keeps them in
`restores`. When the message is rejected, its review fails or is cancelled, the same transaction
gives them back (`store-host/src/review_outcome.rs`): the panel opens again unless the agent drew it
again meanwhile. During the review the panel stays locked.

When another agent sent the message, its chat gets a background notice that the message was not
accepted, or that its review failed, because no run starts that could report
(`stage_refused_notice`).

Rejection preserves the
visible message without a run or interaction. Therefore rejection cannot enter
later history, compaction or recall derived from interactions. Public chat and
private chat search retain the submitted message as conversation evidence.

States: pending_review, reviewing, acceptable, unacceptable, review_error.
Public message snapshots expose only safe admission status, verdict, sanitized
error and provider-reported usage. Manager inputs and provider response text are
not public. While a review is pending the chat (and the website widget) shows "Checking your message…" and
reads again every 2 seconds, then every 15 seconds after the first minute (`watchReviews` in
`web/chat/core/client.js`). An accepted message shows no line. A failed review offers "Try again" on
the newest message, which sends the same words as a new message; a message with files must be
written anew, because a sent file cannot be sent twice.

When a model gives no usable verdict (an outage, a limit, a time-out, an unreadable answer), it is
asked once more if that can help soon, then the job's backup models from the Models page are asked,
all within 38 seconds and at most 17 seconds for a model that has a backup left (`Runtime::judge`).
A provider that denies the account access to the model (HTTP 403) counts as such a failure. A content
refusal by the provider ends the review. The usage of every answer is recorded.

When no model of the job answered (an outage, a limit, a time-out, no access), the owner's choice
decides (`allow_unreviewed`, "Let messages through when no review model answers", off by default).
Off: the review fails and the sender may send the message again. On: the message reaches the agent
like an accepted one, with `not_reviewed` in its review record and no verdict (`Runtime::review`). It
and its reply never count as approved conversation. An answer that was refused, unreadable or broken
off, or a message a model could not take (too long), never passes this way, because the message can
cause that itself. A message that makes every model run out of time does pass.

A refused message shows the owner's own words when set (`rejection`, at most 500 characters), otherwise
the app's standard text. No model writes this text.

Only a change that takes the asked model away from the job withdraws a review; other edits on the
Models page do not.

A failed review does not count toward the sender's message limit, unless a model did answer and
the answer was refused, unreadable or broken off (as at its output limit): a message can cause that itself, and could otherwise be sent without
limit (`review_outcome::uncount`). A rejected message counts.

Criteria/model assignment changes, revocation, global shutoff, malformed responses,
timeouts and provider failures never admit a message. A claimed review expires
after 50 seconds, with a 45-second total operation deadline; interrupted calls become review_error and are never automatically
replayed because provider usage may already have occurred. A user may submit a
new message after an error. Why a review failed is logged and kept in the private record
(`failure`) in fixed words, never with text of the message, the criteria or the model
(`note_failure`). Retrying the same client_message_id returns the
current review outcome rather than creating another call.

A pending session blocks new submissions and archiving. Ordinary chat is unchanged
when review is off. Disabling review does not promote previous rejected messages
or bypass reviews already submitted under an enabled gate.

## Record authority

Agent metadata owns manager_incoming_message (enablement, criteria, staff review, refusal text and the unanswered-review choice) beneath the
Identity revision. An internal gate revision advances when its settings change; pending
reviews pin it, so toggling off and back on cannot resurrect an older verdict. User docs own manager_review:<review-id> (submission, pinned settings,
model plans, proposed run, state, generation, deadline and verdict) and
manager_pending:<session-id> (temporary queue pointer). Existing message retry
receipts, attachments, chat and admitted runs stay in their current user plane.
Saved settings with keys this version does not know load without them, so going back a version
keeps review working. No new database file or runtime-data source snapshot is introduced.

Future publication and tool gates should get separate modules in the manager crate
(`crates/modules/manager`) with explicit event, evidence and effect contracts.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
