---
status: spec
summary: Incoming-message review - who is reviewed, states, what a refused message gives back, scheduler, the owner's list of refused messages
covers: crates/modules/manager/src/*, crates/modules/manager/host/*, crates/store-host/src/review_context.rs, crates/store-host/src/review_outcome.rs, crates/modules/storage/host/src/review_outcomes.rs, crates/modules/storage/host/src/review_usage.rs, config/chat/message-review.json, config/chat/message-review.settings.json, crates/modules/chat/host/followup_queue.rs, web/pages/agent/agent-models/review.js, web/chat/messages/admission-status.js
---

# V3 session manager — incoming-message gate

This is an independent V3 implementation. No V2 manager prompts, configuration,
contracts, or runtime code are imported.

The agent's Modes and Models page has the card Review incoming messages, with its Acceptance prompt.
Agent owners and delegated administrators edit these through the existing
revision-fenced Identity API. Review defaults off. Enabling requires nonempty
criteria and an authorized text model of the Message review job, which the review runtime resolves
(`manager/src/runtime.rs`, role `Manager`; its own appointment, else System default, else Modes default). Review applies to
visitors; the agent's owner and the members its owner or agent administrators added by hand skip it unless Also
review staff (`review_staff`) is on. A member who only has an app login, or whose membership
record cannot be read, is reviewed like a visitor. Messages the server writes itself (background
results and answers to an agent's request, `prepare_notice`) are not reviewed; a message another
agent sends is, and so are events from a website widget's page. Existing permissions,
account ceilings, provider ownership, CSRF and session ownership remain mandatory.

## Limits

An owner sets the limits on the Modes and Models page (Review incoming messages → Limits). An empty one follows the
app's default. `config/chat/message-review.json` holds the defaults (`limits`) and the most an owner may
choose (`most`); `Limits::CEILING` in `crates/modules/manager/src/limits.rs` is what the app itself can hold.
A saved value above a most that was lowered later counts as that most.

| Limit | Default | Most | What happens at the limit |
| --- | --- | --- | --- |
| `at_once` | 20 | 200 | Further messages of the agent wait; other agents are not held up |
| `message_chars` | 65,536 | 65,536 | The message is not sent and the visitor reads the limit |
| `pictures`, `picture_mb` | 8, 15 MB | 8, 15 MB | The message is refused before a review |
| `texts_per_day` | 200 | 10,000 | Per person: further texts that are not messages are refused until the next day |
| `failed_per_day` | 10 | 1,000 | Per person: further failed reviews use up a message |
| `tests_per_day` | 200 | 10,000 | Per person: no more tests on the settings page |
| `tidies_per_day` | 100 | 10,000 | Per reviewed person: further dictations stay as they were heard, without the clean-up by a model |
| `seconds` | 38 | 38 | The review fails (see "When models fail") |
| `accept_percent`, `refuse_percent` | 80, 90 | 100, 100 | Below it the text model decides |
| `earlier` | 4 | 4 | Older messages and replies are left out |
| `keep_days` | 30 | 365 | Older rows of the owner's list are deleted |

`app_at_once` (200, not an owner's setting) limits the reviews of all agents in one process. Both
places that review messages count together (`limits::Place`); each app process counts its own. Tests and
texts that are not messages are not counted there, their daily limits hold them. The review record
keeps the owner's choices with the other settings, so a change during a review ends it as any other
settings change does. Of a long file the reviewer and the agent read the first 16,384 characters, which is
no setting.

## Testing a message

Below the settings, an owner types a message (and, if wanted, one earlier visitor message and the
agent's reply to it) and presses Test. `POST /models/agents/{id}/review-test` asks the reviewer with
the live request, model, backups and time limits (`Runtime::try_message`) and the prompt as typed,
saved or not, with the limits as typed. The answer says which model decided, and what the decision model said and how sure it
was. Nothing is stored, no chat or run starts, and the agent does not get the message. Only
those who may edit the agent can use it, `tests_per_day` times a day each. Invented messages with the right
verdicts are in `crates/modules/manager/tests/review_cases.json`.

## What the owner sees

Below the test, those who may edit the agent see what became of real messages in the last
`keep_days` days (30 unless the owner chose otherwise): how many were accepted, refused, failed
or let through without a review, and the refused and failed ones, newest first, 20 at a time.

Each finished review adds one row to `review_outcomes` in the agent's own database, after the
verdict is saved and from both places that review messages, the scheduler and the chat's follow-up
queue (`review_outcome::record`). A row that cannot be written is logged and changes no verdict; that message
is then missing from the list. The row has the ids of the review, the chat and the account that
holds the chat, the time, the result, which model decided and how sure the decision model was, and
why a review failed. It never has text of the message. Each write deletes the agent's rows older
than `keep_days`, and older rows are never shown. A message withdrawn by its sender during the review is not listed.

The text is read from the chat each time the list is opened (`manager/host/outcomes.rs`), under the rule for opening
that chat (`resolve` in `chat/access`): the chat's own privacy setting decides, not the agent's
present one, because a chat keeps the setting it started with. For a chat the reader is not in (staff who did not
join it, a private, archived or deleted chat) the list has only the time and the result with its reason: no text, no link to the
chat and no visitor name. A chat they are in shows at most 1000 characters of the message, the
visitor's display name and a link. A message refused in the follow-up queue loses its text here
once the queue has dropped it (it keeps its newest 32 finished entries).

"This was wrong" marks a refusal, with who marked it and when, and can be taken back. It corrects
the count only: the message stays refused, and no model learns from it.

`GET /models/agents/{id}/reviews?before=` returns the counts and one page;
`POST /models/agents/{id}/reviews/{row}` with `{"wrong": true}` or `false` sets the mark. Both ask
for the right to edit the agent on every call.

## Pictures and long files

The owner's choice "Pictures and long files" (`attachments`, `review` by default) decides what
happens to attachments the reviewer would otherwise see only in part. It is applied while a message
is sent (`admit_attachments` in `manager/host/attachments.rs`), only to people who are reviewed. A long file has
more text than the message shows (16,384 characters). A shorter file is reviewed whole and
the agent reads it whole. Of files without readable text (audio, video, scans) both see only the name and type.

| Choice | Pictures | Long files |
| --- | --- | --- |
| `review` | Go to the text model as images; its models that cannot see images are not asked, nor is the decision model | The reviewer reads the shown start, and the agent can read no further |
| `refuse` | The message is not taken | The message is not taken |
| `allow` | Reach the agent; only the words are reviewed | Reach the agent whole; only the words and the shown start are reviewed |

Under `review` a message with a picture is not taken when no text model of the job sees images, or
when it has more than 8 pictures or 15 MB of them. A message that is not taken is answered with the
reason (HTTP 400): nothing is stored or counted, the attachments stay unsent and it is not on the
owner's list. A picture that cannot be read during the review fails the review.

The stored record of a reviewed long file has `reviewed_chars`. `read_attachment` stops there and says so
(`not_readable`), and Git Control refuses to commit such a file. The limit stays when the choice
changes later, and in a forked chat. Under `allow` the review record has `unseen_attachments` and both models are told
that something was not checked. The message carries no mark, because its words were reviewed.

## Texts that are not messages

Other texts of a reviewed person reach the agent: edits in the Tasks panel, a saved memory, the
focus of `/compact`, what the person types as the result of an interrupted action ("Use my result"),
the title of a chat (new or renamed), the note sent with a problem report, the prompt and other words of a
saved automation, what the person's outside agent has a writing tool save
([direct-tools.md](outside-agents/direct-tools.md)), and
Main Notes entries the person writes or approves, with their progress, outcome, condition and timing
(`Contribution::words`). Notes, automations, the title of a new chat and an outside agent's calls belong to
no chat yet, so they are reviewed without a conversation (`admit_agent_text`). Those who manage the agent skip it for Main
Notes, also with Also review staff on; all other texts follow the same staff rule as messages. `admit_text` (`manager/host/review.rs`) asks the same models with the same
criteria and conversation before anything is stored, and the request waits for the verdict. Only new
words are reviewed: a tick, a restored request, an unchanged text or an empty focus asks no model.
Refused, the person reads the owner's reply to a refused message or the standard text (HTTP 422). When no
model gives a verdict the text is not stored either, whatever `allow_unreviewed` says, and can be
sent again. Each person has `texts_per_day` such reviews a day per agent. They are not on the owner's list; their
usage counts like that of any review.

Apart from Main Notes an artifact has no text a person can edit: they open, approve, reject or delete it. Their words reach one only through a
button of a UI element, which sends an ordinary message, and the Tasks panel, which rewrites a plan's checklist.
The card lists all this for the owner under "What gets reviewed" (`REVIEWED` in
`web/pages/agent/agent-models/review.js`); a new way for a person's words to reach the agent is added there too.

The words of a call or an automation are every text in its arguments, also a single word, and every field name that
is not one short plain word: at most 24 ASCII letters, digits and underscores, with at most three underscores
(`manager/src/written.rs`). A longer or multi-word name is reviewed too, and every name inside an automation's `only`
object is always reviewed, whatever its length. Left out is only what cannot carry a message: ids and fixed words such
as `kind` and `status` while they are one short ASCII word, dates, times and cron expressions in numbers, and time
zones. A call or an automation without any other text asks no model.
An automation's trigger, destination and event filter take only a fixed list of field names (`FILTER_FIELDS` and
`TRIGGER_FIELDS` in the Automation package's `engine.rs`), and a critical-tools entry only `tool`, `purpose` and
`only`, so a made-up name cannot carry a message there.
Events a webhook received are written by whoever holds its token, so a page of them is
reviewed when a reviewed person's agent reads it with `get_webhook_log`; a refused page shows the events without
their content. Names people choose are not reviewed; the agent does not get them instead: a reviewed
person is "Visitor" on top of their messages in a shared chat and "the person" in the "Now:" line. Their pictures
get no text description at upload, because that model call would come before the review. The
files and requests of a refused or waiting message are out of reach for the Git tools and the
auditors too.

## Lifecycle

The chat API validates a submission and pins the agent run inputs and manager
criteria/model plan. With review enabled, one transaction stores the visible user
message, attachments, retry receipt, private manager_review document and
manager_pending session pointer. It creates no run or model-facing interaction.
The message keeps its actual user-owned session ID. Until it is accepted its `message_meta` says
`context_eligible: false`, so no model or tool reads it, in a shared chat too.

A message sent while the agent works joins the chat's follow-up queue instead and is reviewed
there (`chat/host/followup_queue.rs`), with the same limits. Refused or
failed, its queue entry ends as `rejected`; it is never held for a later try.

A message that was already waiting, in this queue or in the queue of a shared chat, when review was
switched on was admitted without one. Its run carries `review_was_off`, and at its turn it is withheld if its writer
is reviewed now: it ends like a failed review, the agent never reads it, it does not count toward the
writer's message limit, and the writer is asked to send it again (`store-host/src/review_late.rs`).
A form it answered in a shared chat stays answered, so the writer types the answer instead.

A separate manager scheduler in the existing loop process claims pending reviews.
How many run at once is a limit of the agent ("Limits"), independent of agent run concurrency.
The Review incoming messages card on the Modes and Models page has two models. The decision model is asked first and
the text model decides what it leaves open (see "The decision model" below). The tool-free call
to the text model has the administrator's criteria in its trusted instructions and sees, as untrusted data (`incoming_message::input`):

- the submitted text and what the visitor attached, without the lines the app adds for the agent;
- whether the message answers a panel the agent showed;
- the approved conversation before it (`store-host/src/review_context.rs`): the visitors' last
  approved messages and the agent's closing replies between them, at most `earlier` (four) of each,
  shortened. Approved means accepted by a review, or written by the owner or a member added by
  hand. Refused and undecided messages, those sent while review was off or passed on without one
  with the replies to them, what the agent wrote between tool calls, other
  agents' messages, notices and page events are left out, and so are the replies a forked chat copied.
  A forked chat keeps which copied messages were approved, or passed on without a review
  (`reviewed`, `not_reviewed` in `message_meta`). When the
  writer sees a shared chat only from joining, so does the reviewer ([shared-conversations.md](shared-conversations.md)).

A picture is shown to the agent only with a message a run of that person may read: naming the file of a refused
message in typed text does not load it (`message_readable`, `engine/src/runtime/run.rs`).

A message is acceptable when it meets the criteria itself or directly continues the approved
conversation ("yes", "the blue one"); a new subject must meet the criteria itself. A greeting,
thanks or goodbye passes unless the criteria exclude it. Both models go by these rules
(`incoming_message::RULES`). The text model must return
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
error, to those who manage the agent `not_reviewed`, and provider-reported usage. Manager inputs and provider response text are
not public. While a review is pending the chat (and the website widget) shows "Checking your message…" and
reads again every 2 seconds, then every 15 seconds after the first minute (`watchReviews` in
`web/chat/core/client.js`). An accepted message shows no line. A failed review offers "Try again" on
the newest message, which sends the same words as a new message; a message with files must be
written anew, because a sent file cannot be sent twice.

### The decision model

A decision model (Jev, or a self-hosted one) answers one question with fixed choices (acceptable,
unacceptable, unclear) and how sure it is, usually faster than a text model writes. `Runtime::decide`
asks the job's decision model (role `ReviewDecision`; empty means the Decision default), and when it
fails, its backups. It sees the same evidence as the text model, with the criteria. To fit a small
model the oldest earlier messages are left out, never the newest exchange or part of the message.

The text model decides instead when the answer is unclear or not sure enough, the message does not
fit, no decision model answers in time, or the job has none: "None" is chosen for it, or it is empty
and the agent has no Decision default. How sure the decision model must be to accept and to refuse
are limits of the agent (`accept_percent`, `refuse_percent`, never lower); `seconds` in
`config/chat/message-review.json` is the time it and its backups get.

The review record keeps `by` (`decision` or `text`) and `decision`: the model, its choice and
confidence, the time taken and, when the text model had to decide, why (`left_open`). Decision
models report no usage, so the record has none for them. A review saved before the job had a decision
model goes straight to the text model.

### When models fail

When the text model gives no usable verdict (an outage, a limit, a time-out, an unreadable answer), it is
asked once more if that can help soon, then the job's backup models from the Models page are asked,
all within the agent's `seconds` (38), the decision model's time included, and at most 17 seconds for a model that has a backup left (`Runtime::judge`).
A provider that denies the account access to the model (HTTP 403) counts as such a failure. A content
refusal by the provider ends the review.

The usage of every text model answer is kept in the message's own review record and sent with its status to the
chat. Every answered call also counts for the agent on the Models pages (docs/model-usage.md, "Message
review"). The usage feed that the Dashboards read and the daily usage limits count runs only, and a
review is not a run.

When no model of the job answered (an outage, a limit, a time-out, no access), the owner's choice
decides (`allow_unreviewed`, "Let messages through when no review model answers", off by default).
A decision model that answered but was not sure counts as an answer, so such a message is held back.
Off: the review fails and the sender may send the message again. On: the message reaches the agent
like an accepted one, with `not_reviewed` in its review record and no verdict (`Runtime::review`). It
and its reply never count as approved conversation. Those who manage the agent see "Not reviewed: no review
model answered" under such a message in the chat (`not_reviewed` on the message row, from `reader_messages`);
everyone else gets neither the line nor the field. An answer that was refused, unreadable or broken
off, or a message a model could not take (too long), never passes this way, because the message can
cause that itself. A message that makes every model run out of time does pass.

A refused message shows the owner's own words when set (`rejection`, at most 500 characters), otherwise
the app's standard text. No model writes this text.

Only a change that takes the asked text model away from the job withdraws a review (a removed decision
model leaves the message to the text model); other edits on the
Models page do not. While the agent owner's catalog switch refuses the job's catalog
models, an own model that stands in for them (docs/model-assignment.md) counts as one of the job's.

A failed review does not count toward the sender's message limit, unless a model did answer and
the answer was unsure, refused, unreadable or broken off (as at its output limit): a message can cause that itself, and could otherwise be sent without
limit (`review_outcome::uncount`). At most `failed_per_day` failures of a person are given back on one
day per agent (`turn_failed:<agent>` in that person's records); further ones count. A rejected message counts.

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

Agent metadata owns manager_incoming_message (enablement, criteria, staff review, refusal text, the unanswered-review choice, the choice for pictures and long files and the owner's limits) beneath the
Identity revision. An internal gate revision advances when its settings change; pending
reviews pin it, so toggling off and back on cannot resurrect an older verdict. User docs own manager_review:<review-id> (submission, pinned settings,
model plans, proposed run, state, generation, deadline and verdict) and
manager_pending:<session-id> (temporary queue pointer). Existing message retry
receipts, attachments, chat and admitted runs stay in their current user plane.
Saved settings with keys this version does not know load without them, so going back a version
keeps review working. The agent's database owns `review_outcomes` ("What the owner sees") and `review_usage` (docs/model-usage.md). No new database file or runtime-data source snapshot is introduced.

Future publication and tool gates should get separate modules in the manager crate
(`crates/modules/manager`) with explicit event, evidence and effect contracts.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
