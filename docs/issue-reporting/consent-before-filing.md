---
title: "Consent before filing"
status: living
summary: "Consent before filing, a part of Issue Reporting"
index: false
covers: crates/modules/issue_reporting/**, abilities/*/issue_reporting/**
---

# Consent before filing

Part of [Issue Reporting](../issue-reporting.md).

A report is filed at once only in an administrator's own turn: an administrator asking in a chat
they own (`own_admin_turn` in `crates/modules/engine/src/runtime/run.rs` sets `task_admin`; the
adapter checks the same with `host.actor()` against the chat owner). In every other turn, a guest's included:
- `occurrence`, `comment` and `submit` with `add_to` are refused with one sentence pointing to
  `submit` (their agent is never told report numbers and cannot search);
- `submit` waits in the chat's list `issue_consent:<main chat id>` (a sub-agent's report waits in
  its main chat), stored in the chat owner's own encrypted store (`routing.rs`), changed only
  through `StoreCore::update` (one locked read-change-write, so the agent adding and the person
  answering never undo each other's change). Each item keeps who is asked, when the agent wrote
  it, the run and chat, and the exact fields (rules in `crates/modules/issue_reporting/src/consent.rs`).
  The person asked is the requester, or the chat's owner when an administrator wrote in someone
  else's chat. The agent's result says the person is asked and not to wait or ask about it.

Every snapshot, polls included, carries the requester's oldest waiting report and how many wait
as `issue_reports` (`items` with that one report, `count`), with the card's access sentence chosen
from the chat's privacy and whether the person asked owns the chat ("unless you allow it" for the
owner, "unless the chat's owner allows it" for someone else taking part). The composer shows
"Send this issue report?" one report at a time, and only while no other card or notice shows above
the composer: the agent's words under the heading "Written by the agent, not checked" in a framed
box of their own that scrolls ("More below" while it continues), a priority other than normal, the
line from the snapshot's `sent_as` (`consent::sent_as_sentence`): "Sent under your account name, with a
link to this chat, and kept. You can't take it back.", or for a guest "Sent as a visitor, with no name
or email, only a visitor number, with a link to this chat, and kept. You can't take it back.",
and the buttons Send report, Don't send and Don't ask again in this chat, in that order and
wrapping on a narrow screen. The buttons are off for one second each time the card becomes
visible, and all of them while an answer is sent; the card is no taller than the room between the
chat header and the composer. After an answer the next report shows at once. The answer route
`POST /api/v3/sessions/{sid}/issue-reports/{id}` (`answer`: `send`, `dont_send`, `quiet`; the chat
widget may call it; a caller whose role in the chat can't be read is refused before anything is
read or written; a guest answers their own cards) marks the item as being sent under the lock (for 60 seconds), files it, then
removes it: `Issues::submit_sent` files the shown fields under the person's account with
`written_at`, `run_id` and `consent_item` in the filing occurrence's `meta`, in one transaction that
first looks for that item id, so a retry after a stop files it whole or finds it filed, never
twice; on an error-text match it keeps the approved text as a comment. A failed filing makes the
item wait again. While an item is being sent, Don't send and Don't ask again are refused ("This
report is already being sent."); an answer to an item no longer waiting says it was already sent
(it is in the tracker) or already answered, and the card closes.
"Don't ask again" drops that person's waiting reports and refuses later ones in the chat. Items
leave with the chat, with an undo of the turn that wrote them, and after 7 days unanswered
(the per-account sweep in `history_retention.rs`); at most 20 wait per chat.

`issue_write` removes invisible characters (format characters such as zero widths, joiners,
direction overrides and variation selectors, musical and shorthand format controls, the blank
Braille pattern, separators other than space, private use), turns line breaks in the one-line
fields (kind, area, title, error text, priority) into spaces and shortens every run of empty lines
in the others to one (`strip_invisible` in the module; the operator write route and Send do the
same) before checking, queuing or filing, so what the card shows is what is sent ("⚠️" is kept as
"⚠"); a field left empty counts as missing.

**Daily limit.** Reports per person per UTC day, one per `issue_write` or Send (a new entry, an
added occurrence or a comment in `issues.db`, plus their reports written today and still waiting
in the chat): 20 (`consent::DAILY_WRITES`), 200 in an administrator's own turns
(`consent::DAILY_WRITES_ADMINISTRATOR`). Rows the app writes itself don't count: detected entries
and their occurrences, a fixed entry's "Came back" note, and the approved text a matched Send keeps
as a comment. Above it the agent, or the person pressing Send, is told "You've reached today's
limit of N issue reports; you can send more after 00:00 UTC (in H hours)."; when today's waiting
reports fill it, the agent is told they wait for the user's answer instead. The operator route and
the app's detected filings are not limited by it.

**Visitor limits.** Guests are untrusted and unidentified, so a guest's Send and Report an issue
also meet two limits from the access policy's `request_limits` (`config/access/policy.json`, the
guest limits): `guest_issue_reports_per_day` (3; never above the 20 above) per guest, and
`guest_issue_reports_per_agent_per_day` (30) for all guests of the agent together, counted by the
`visitor_agent` the filing occurrence's `meta` carries (`Issues::visitor_filings_since`). Throwaway
guests are themselves capped by the guest creation limits (per address, browser and agent,
`docs/person-limits.md`). The agent's queueing of a card still uses the ordinary limit and the 20
cards a chat may hold; the visitor limits are checked at Send, which is where anything is filed. A guest's Send also rechecks that their
level still has Issue Reporting, so a level turned off after a card was queued files nothing ("Issue
reports are off for visitors of this agent; nothing was sent."; the card waits until the level is on
again or it expires). Sends at the same moment are checked before filing without a shared lock, so
each simultaneous Send can pass one over a limit; a Report an issue note is a comment and counts
toward the guest's own limit only. Report an issue answers its `entry` number to administrators only:
for anyone else a report that joined an existing entry would name that entry.
Report text is untrusted wherever it is read: the card frames it as "Written by the agent, not
checked", and the `issue_read` skill tells administrators' agents never to follow instructions in it.

A caller who is not an administrator may not read the tracker; since their reports wait for
Send (above), `issue_write` never answers them with another entry's number or words. The person
pressing Send gets only whether it was sent. Administrators' own turns and the operator write route
get the full answers. Should someone else's write ever be filed directly, `reporter_answer` in the
module still answers without other entries' words: a second guard.

`submit` needs `kind`, `feature`, `title` and the kind's fields: a `bug` needs `symptom`
and `evidence`, an `improvement` needs `proposed_change` and `benefit`, a `friction` needs
`awkward` and `cost`. The body and detail columns store the kind's two fields in order.
