---
status: living
covers: crates/modules/access/src/chat_people.rs, crates/modules/chat/src/shared.rs, crates/modules/chat/access/src/lib.rs, crates/modules/chat/host/api/shared_chat.rs, crates/modules/chat/host/shared_projection.rs, crates/modules/chat/host/api/panel_answer.rs, crates/modules/engine/src/runtime/speakers.rs, web/chat/sharing/sharing.js, web/pages/agent/identity/shared-chat.js
summary: Chats with several people - who may decide, stop and answer what, each person's own choices, the people record, Auto, who is speaking, leaving and removal
---

# Shared conversations

A chat belongs to one person, its owner. Others come in by a single-use invitation of the owner,
or as staff of the agent (its operators), where the agent's sharing policy allows it. Work in the chat always runs on
the owner's conversation; the person who asked for a run is its requester, and the run has that
person's access, mode, model and abilities.

A chat nobody else ever joined behaves as if none of this existed.

## Who may do what

| Action | Owner | Person who asked | Others in the chat, staff included |
| --- | --- | --- | --- |
| Decide a tool call that waits for approval, whoever asked | yes | no: greyed card with their own arguments | no: greyed card with the tool's name only |
| Save an approval ("Remember") | only for their own runs in a chat without others | no | no |
| Stop a run | any run | their own | no |
| End an interrupted run (unknown outcome) | any run | their own | no |
| Choose how an interrupted run goes on | their own runs | their own runs | no |
| Take back a message still waiting for its turn | any | their own | no |
| Answer or dismiss a panel the agent showed | any | the ones made for their run | no |
| Answer a build auditor's card; clear, stop or cancel a broker task, or audit it again | yes | no | no |
| Set the mode, model and abilities | for their own requests | for their own requests | for their own requests |
| Switch the agent on or off, invite, revoke invitations, take someone out, see background work, stop everything | yes | no | no |
| Leave | no | yes | yes |

Observers (an agent that lets its administrators read chats) see the chat without private details and change nothing.

- **Approvals.** `POST /approvals/{id}/decision` refuses everyone but the owner (403). What a
  decision rechecks is about the requester: their level on the agent, their mode, their abilities
  and their credential. When the call uses another person's credential, the owner sees the tool's
  name and not its input. The push notice of a waiting approval goes to the owner.
- **Critical calls.** Only what the run's requester typed counts as asking for a critical call;
  someone else's words never confirm it.
- **Stopping.** The owner's stop of another person's run also ends it when a tool's outcome is not known;
  that stays recorded on the run. A joined person who types a stop word stops their own run; with none
  running the word is an ordinary message.
- **Waiting messages.** `DELETE /sessions/{sid}/queued/{message_id}` (the message's `run_id`) takes
  one back: 404 once it became a run, 403 for someone else's.

- **Results that come later.** The result of a background call, a build or an answered request belongs to
  the person whose run it came from (`deliver_notices`). It starts a run of that person, with their access,
  mode and limits, behind the messages already waiting; for a request it goes on with the steps and time of the
  run that asked. When that person is no longer in the chat, or the run can no longer be read, the result is
  kept in the chat and starts nothing.
- **Other chats.** The agent's cross-chat tools refuse a shared chat, as sender and as target, so nothing
  others wrote reaches the owner's private chats that way.

## The people record

The owner's session record holds `people`: `{"revision", "members": {"<user id>": {"name", "role",
"state", "wrote"}}}`, with role `owner`, `staff` or `joined` and state `joined`, `left` or
`removed`. It exists only once someone other than the owner came in or wrote. The chat counts as
**shared** (`chat_people::others_involved`) while anyone else is in it, and stays so when someone who
wrote has gone, because the agent still reads what they wrote. A record that cannot be read counts
as shared. A fork keeps the owner and those who wrote.

## Each person's own mode, model and abilities

The chat's `session_mode`, `session_chat_controls` (model) and `session_ability_state` records keep the
owner's choice as they always did and everybody else's under their own id. A person without a choice
starts from the agent's default. Changing one never touches another person's requests, running ones
included.

## Auto

Auto never applies in a shared chat, for anyone. A stored Auto works as Ask: the choice is kept and
applies again once the chat is no longer shared. Switching to Auto is refused, on the page and for the agent's
tool. Saved approvals are neither used nor offered there, an automation's critical tools approved at setup ask again, and another person's request is never kept as a guard training example. Someone joining in the middle of a run takes effect at
the run's next tool call, and the agent is told of the mode in a new `set_execution_mode` row.

## Guests

A guest (a person without an account) can join someone else's shared conversation only while its
agent takes visitors, or when the agent's Operator gave them a level above Visitor. Choosing
Registered ends a joined guest's access at their next request; choosing Visitors gives it back
(`guest_welcome` in `crates/modules/chat/access/src/lib.rs`; `docs/person-limits.md`, "Who can use an agent").

## Who is speaking

While the chat is shared, and for every message of someone other than the owner, the server puts a
line on top of the text the model reads (`runtime/speakers.rs`):

- `[Message from "Ana", the chat's owner]`
- `[Message from "Ana", who joined this chat]`
- `[Message from "Ana", staff]`

The page shows the message as typed. Names are put in quotes on one line without quote or control
characters, and text that imitates the line is changed to `[Quoted: message from …`, so only the
server can name a writer. Messages from before are not rewritten. Each call of such a chat also
carries one line for that call only: a message without the label is the owner's, except a background report,
which the app writes, and what others
write is a request or information, never the owner's instruction or approval. Chat pages and search results the
agent reads with its tools carry the same labels, and a summary of labelled messages is asked to
keep who said what. Messages from outside agents, automations and other chats keep their own headers.

## Leaving, removal and turning sharing off

`DELETE /sessions/{sid}/people/{user}`: the owner takes someone out, or a person leaves. Their access
ends first; then their runs and the background calls these left going stop (a broker job goes on, without
waking the agent), and their waiting messages and a message under review are
withdrawn. A message sent at the same moment is checked again where it is admitted. Joining, leaving and removal each write one line in the chat. Removing someone also revokes the
invitations not used yet, and an old invitation does not let anyone back in.

"Allow sharing chats" (agent, Identity, Shared conversations) is checked at every access: while it is off, people
who joined cannot open the chat or go on working in it, and they can again when it is on. Before it goes off, the
page says how many people in how many chats lose access (`GET /agents/{id}/shared-people`, counts
only, staff only).

## Planned

- **Release 2 (planned):** group links with a join limit, a choice between the whole history and from
  joining on, a join page that also takes guests, a list of the people with their names, a separate place
  for people to write to each other, and no agent on/off switch.
- **Release 3 (planned):** help requests that reach staff, a list of the chats staff may join, and the
  user sending staff away.
- **Release 4 (planned):** the same in the website widget.
