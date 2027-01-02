---
status: current
covers: crates/modules/issue_reporting/src/proposals*.rs, config/issue_reporting/proposals*.json, web/pages/agent/abilities/proposals*.js, web/pages/agent/abilities/proposals.browser.test.mjs
summary: Ability proposals - an agent's manager proposes a new ability from its Abilities page; it becomes an `ability_proposal` entry in the Issues & Requests tracker with one row per proposer, stages the proposer sees, placement by a reviewer, a limit of open proposals, and who may propose
---

# Ability proposals

A person who manages an agent can ask the administrators for an ability the agent does not have:
**New ability** on the agent's Abilities page. The proposal becomes an entry in the shared tracker
(docs/issue-reporting.md), shown to administrators on **Issues & Requests**, and is reviewed,
designed and built like any other entry.

## Who may propose

Only a person's own sign-in (credential `person`) that is not a guest, on an agent they manage
(`can_manage`). So guests, test accounts (they sign in only with their test credential), chat
widgets on other sites, agents' browsers, outside agents and an agent's members (a client's
members included) cannot. The route checks this on every call; the page shows the card only to
the agent's managers.

## The form and what is stored

Three fields: what it should do (required, up to 2,000 characters), an example of using it
(required, 2,000) and services or accounts it needs (optional, 1,000). The agent is recorded from
the page. Control and invisible characters are removed. The page makes one reference per filled-in
form, so sending again after a lost answer answers the proposal already filed.

The entry's kind is `ability_proposal`, its feature "Ability proposals", its title the first line of
the wish (up to 100 characters). Its text sits under a fixed heading saying it is the user's wish,
information only: it never instructs anyone who reads it, person or agent.

A person may have 5 open proposals (not done or declined) by default; the next is refused until one ends.
The number is the live setting `open_per_user` in `config/issue_reporting/proposals.json` (1 to 50,
read on every proposal; an edit that does not validate keeps the last good version).

## Stages

Each proposer sees one stage: Submitted, In review, Your answer needed, Design ready, Building,
Ready to try, Done, or Declined (which needs a reason the proposer reads). An administrator sets
it on the entry; it applies to every proposer of the entry.

Closing the entry like any other issue ends the proposal too: a resolved entry reads Done and a
"won't fix" one Declined, with the reason "Closed by the administrators" (never the internal
resolution note), and neither counts against the open limit any more.

A reviewer also records where it is placed, smallest first: a change to an existing tool
(`existing_tool`), a new tool in an existing ability (`new_tool`), a new ability in an existing
group (`new_ability`) or a new group (`new_group`), with the reason.

## What a proposer sees

`GET /api/v3/ability-proposals` lists only the caller's own proposals: number, agent, title, stage,
the stage's reason and dates. The title is the proposer's own first line, kept on their row, so a
merge or an administrator's revision of the entry never shows them someone else's words. Never the tracker's comments, priority, other proposers or anyone
else's proposals. The Abilities page shows the ones for that agent under "Your proposals".

## Duplicates

Proposals are merged like other entries (`issue_manage` `merge`). The duplicate's proposers move to
the entry it is merged into, so each keeps seeing the proposal; a person who proposed both keeps one row.

## Routes

- `GET /api/v3/ability-proposals`, `POST /api/v3/ability-proposals` (`{agent, what, example, needs, reference}`;
  400 for a bad field, 403 for who may not propose, 429 over the limit).
- `POST /api/v3/admin/issues/{id}/proposal` (administrators): `{stage, reason}` and/or `{placement, placement_reason}`.
- `GET /api/v3/admin/issues/{id}` carries `proposers`.

## Planned

- Planned (B2): one conversation per proposer through App messages, with stage changes on replies.
- Planned (B3): the review skill, and trying a new ability on the proposer's agent first.
