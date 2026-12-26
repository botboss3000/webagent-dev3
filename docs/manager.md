---
status: spec
summary: Incoming-message review - who is reviewed, states, what a refused message gives back, scheduler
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
The tool-free call to the Manager model sees only the submitted text and prepared attachment
context, with administrator criteria in trusted instructions. It must return
exactly {"verdict":"acceptable"} or {"verdict":"unacceptable"}.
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
not public. The chat refreshes review badges while a review is pending.

Criteria/model assignment changes, revocation, global shutoff, malformed responses,
timeouts and provider failures do not admit a message. A claimed review expires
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

Agent metadata owns manager_incoming_message (enablement, criteria and staff review) beneath the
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
