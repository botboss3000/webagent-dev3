---
status: living
covers: crates/modules/access/src/chat_people.rs, crates/modules/chat/src/help.rs, crates/modules/chat/host/api/shared_staff.rs, crates/modules/chat/host/storage/staff.rs, crates/modules/notifications/src/help_alerts.rs, crates/modules/notifications/src/staff_chats.rs, crates/modules/chat/src/shared.rs, crates/modules/chat/access/src/lib.rs, crates/modules/chat/host/api/shared_chat.rs, crates/modules/chat/host/shared_projection.rs, crates/modules/chat/host/api/panel_answer.rs, crates/modules/engine/src/runtime/speakers.rs, crates/modules/access/src/membership.rs, crates/modules/chat/host/api/people_messages.rs, crates/modules/chat/host/storage/people_messages.rs, crates/modules/chat/src/shared_settings.rs, config/chat/shared-chats.json, config/chat/shared-chats.settings.json, web/chat/sharing/*, web/chat/controls/share/share.js, web/chat/controls/people/people.js, web/chat/controls/request-help/request-help.js, web/pages/agent/members/chats.js, web/pages/join/*, web/shell/join-link.js, web/pages/agent/identity/shared-chat.js
summary: Chats with several people - links and joining, staff of the agent joining and asking them for help, seeing the whole chat or only from joining, tools that are not for joined people, who may decide, stop and answer what, People messages, the people record, Auto, who is speaking, leaving and removal, limits
---

# Shared conversations

A chat belongs to one person, its owner. Others come in by a link ("Links and joining" below),
or as staff of the agent ("Staff in a chat"). Work in the chat always runs on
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
| Make links | yes | while the owner allows it, not staff | while the owner allows it, not staff |
| Turn off a link or copy it again | any link | the links they made | the links they made |
| Say whether joined people may make links, let staff into a private chat, take someone out, compact the chat, see background work, stop everything | yes | no | no |
| Write and read People messages | yes | yes | yes |
| Ask for a person from the team | yes | - | joined people, where staff may join at any time; staff not |
| End a request for help | any | their own while nobody took it | the staff member who took it |
| Leave | no | yes | yes |

There is no switch that turns the agent off in a chat: every message to the agent may start a run.

Staff of the agent see nothing of somebody else's chat until they join it, and then count as a joined person who sees the whole
chat ("Staff in a chat" below).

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
  one back: 404 once it became a run, 403 for someone else's. The message stays in the chat for everyone,
  marked "Taken back - the agent didn't read it" (`withdrawn` in its record), and never reaches the agent.
  Messages withdrawn because their writer left or was taken out get the same mark.
- **Results that come later.** The result of a background call, a build or an answered request belongs to
  the person whose run it came from (`deliver_notices`). It starts a run of that person, with their access,
  mode and limits, behind the messages already waiting; for a request it goes on with the steps and time of the
  run that asked. When that person is no longer in the chat, or the run can no longer be read, the result is
  kept in the chat and starts nothing.
- **Other chats.** The agent's cross-chat tools refuse a shared chat, as sender and as target, so nothing
  others wrote reaches the owner's private chats that way.

## Links and joining

The header's **Share** button (shown to whoever may make links) opens the Share panel. A link is one of
these, chosen when it is made (`POST /sessions/{sid}/invitations`):

- **Who:** one person, or a group up to a number of joins.
- **What they see:** the whole chat, or only from when they join. Somebody who themselves sees only from joining can
  give no more than that.
- **How long:** the panel offers 1 hour, 24 hours and 7 days; the server takes at most 30 days.

At most `open_links_per_chat` links are open at once (409 past it). Only a hash of the link's token is stored; the token is
made again from the link's own record when its maker or the owner copies it (`POST …/invitations/{id}/link`). The owner sees
every link, others only their own, never a token in a list. "Joined people can invite too"
(`PUT /sessions/{sid}/people-invite`, the owner, off by default) lets joined people make links; turning it off
turns their links off. Turning a link off leaves in the chat whoever already joined.

**The link** is `/app#/join/<token>`. The page (`web/pages/join/join.js`) opens before the app does. It takes the token out of the
address at once and keeps it for this browser tab until the person joined or said no, so a reload or a sign-in keeps it. An
address of the older kind, `/app?chat_invite=…`, opens the same page. `POST /chat-invitations/preview` tells it who invites, the
agent's name and picture, whether the whole chat is shown and whether a guest may join; never the chat's title, its id or who is in it.
Then the person joins (`POST /chat-invitations/redeem`), signs in first, or continues as a guest with a name
([guest-accounts.md](guest-accounts.md), "Guests from a chat link"). Guests may join only while the agent takes visitors
(Visitors chosen under Members and access) and its owner's plan includes public visitors, because the join page is in the app. Otherwise the page offers signing in only.
"Guests" below says what happens to a guest who already joined.

- Every link that does not work (unknown, turned off, expired, used up, its maker gone or no longer allowed, sharing off, the chat full or gone)
  gets the same 404, "This link doesn't work any more". Only somebody who may not use the agent hears that instead (403).
- The maker is checked again at each join: still in the chat, still allowed to invite, and giving no more than they see.
- Joins are counted in one transaction, so a group link never lets in more than its number. Opening a link again, the owner's
  own look at it, and somebody already in the chat use up no place and change nothing about what they see.
- A link lets in somebody without a relationship to the agent, or whose only relationship is that they once signed in to it.
  It never lets in a person who left the agent or is blocked there, nor a guest who was removed from it (`invitation_admits`).
  Removing somebody with an account only puts them back to the Member level everyone with an account has.
- Looking at a link and becoming a guest through one share a limit per address
  (`request_limits.per_address_per_minute.invitation`), dead links included.
- A file attached but not sent yet belongs to the person who attached it: the others neither see nor remove it. The text description
  of a picture is made only for the chat owner's own files, because it calls a model outside each person's limits, and not
  for an owner whose messages are reviewed.
- The open page asks regularly who is in the chat. Only a refusal ("not found") makes it leave the chat; a busy server answers 503 and
  the chat stays on screen.

## Staff in a chat

Staff are the agent's owner and its active Operators. An app administrator is staff only as one of these. The page calls them "the
team behind" the agent.

### Joining

**Nobody from staff reads a chat without joining it.** Until then the chat, its stream, files, runs and People messages answer "not
found" to them. Which chats they may join depends on the conversation privacy the chat was made with (agent, Members and access):

- **Operator-reviewable:** at any time, also when nobody asked for help and while the agent does not allow sharing chats.
- **Private:** only while a request for help its owner opened the chat for is open.
- **After its owner sent staff away:** not at all, until help is asked for again.

A chat opened from a notification, the Notifications page or an address asks first: "Join (name)'s chat with (agent)? Everyone in the chat
will see that you joined." "Not now" changes nothing. In the list on Members and access, **Join chat** joins at once: the sentence above the
list says that everyone sees it. A link from the Share panel also lets staff in as staff where they may join, and keeps its place for
somebody else; where they may not, it lets them in like anybody else.

Joining, the line "(name) from the team joined." in the chat and in the People panel, the entry in the people record and taking a waiting
request are one transaction (`join_in` in `crates/modules/chat/host/storage/staff.rs`), so staff are never in silently. Somebody without
a display name is "Someone from the team", never an account id. Staff who joined find the chat among their own, see all of it, and read a
card once: the person sees everything they write and everything the agent answers them, and approves actions the agent takes for them.

Being in is decided again at every access (`place_in_chat` in `crates/modules/chat/access/src/lib.rs`): they have to be staff now, and the
chat has to be open to staff now. When one of these ends, their next request is refused and the open page's stream ends within a few
seconds, also when they had come in by a link before. Somebody who is staff no more is recorded as gone at the next change of the people,
without a line.

### What the people in the chat are told

Each time the owner or a joined person opens a chat staff may join at any time, a line over the messages says "The team behind (agent) can
join this chat. You'll see it when someone does." It goes after 2 seconds, moves nothing and takes no clicks; reconnecting does not
show it again. It is not shown to staff, nor when the agent has no staff besides the reader and the chat's owner.
The same text stays readable in the Request help panel and in the People panel. The first needs "Enable Request help" or an open
request, the second somebody else who is or was in the chat, or a People message. So with Request help off, an owner alone in the chat has only the 2-second line.

### Asking for help

The header's **Request help** button opens a panel that asks a person from the team to join. The button is there while "Enable
Request help" (agent, Identity, Shared conversations; off by default) is on and somebody can be alerted, and as long as a request is open; it reads
"Help asked" while staff are awaited and "Staff joined" once one came in. Staff themselves cannot ask.

| Who asks | Operator-reviewable chat | Private chat, or one closed to staff |
| --- | --- | --- |
| The chat's owner | staff are alerted | the button says that asking also lets the team in; then they are alerted |
| A joined person | staff are alerted | no: "Only (owner) can let the team into this chat." |
| The agent (`request_human`) | staff are alerted | a card asks the chat's owner first, "Ask for help" or "Not now"; nobody is alerted before the yes |
| The agent passing on a refund request (`shop_refund_request`, [shop.md](shop.md)) | as `request_human`: the request's reason is the refund's fixed text | as `request_human`; the card shows that text as the reason |

A chat has one request at a time; asking while one is open gives that one back. Its states (`crates/modules/chat/src/help.rs`):

| State | Meaning | Goes on to |
| --- | --- | --- |
| `asking` | the agent asked, the chat's owner has not answered. Only the owner sees it | `pending`, `cancelled`, `expired` |
| `pending` | staff are alerted and may join | `taken`, `cancelled`, `expired` |
| `taken` | somebody from staff joined. More may still come | `closed` |
| `closed`, `cancelled`, `expired` | at its end | a new request |

- **Whom it alerts:** the agent's owner and its Operators, but not whoever asked nor the chat's owner; what they get and when it goes away is in
  [push-notifications.md](push-notifications.md), "When somebody asks for a person". With nobody to alert, nothing is asked.
- **What staff read before joining:** the person's name, the times, and the agent's reason (at most 300 characters); never the chat's title or text.
- **Joining takes the request.** Everybody's alert goes. An agent that asked is told that somebody joined, or that the request was cancelled or ran out.
- **The agent keeps answering** meanwhile and after staff joined. Its tool says what really happened: staff alerted, the user asked first, somebody already in,
  nobody to reach, or too many requests today.

### How a request ends

- **By hand.** The chat's owner ends any request, whoever asked cancels their own while nobody took it, and the staff member who took it closes it. An
  agent's suggestion only the chat's owner answers.
- **By time.** One nobody took ends `help_open_days` after it was asked. A taken one closes when nobody wrote in the chat for that long.
  Staff are reminded once, after `help_reminder_hours`. The hourly pass ends requests nobody took; a taken one, and
  a suggestion the owner did not answer, end when somebody next opens the chat or asks again. An ended opening of a private chat lets nobody in from that moment, also before it is written down.
- **With the last of the staff.** A taken request closes when the last staff member leaves, is sent away or stops being staff.

A private chat opened for a request is private again when it ends: all staff go out in the same transaction, each with a line, and what they had running stops.
In a reviewable chat staff stay until they leave. Every end of a request staff knew of writes a line in the chat.

**Sending staff away.** When the chat's owner removes one staff member in the People panel, all of them go out, an open request ends and the chat is
closed to staff (`staff_closed` in the chat's record): no list shows it and nobody of them can join, until help is asked for again; that opens it for good, also when the request is cancelled later. The
agent's own request does not open it; it asks the owner. A staff member who leaves by themselves closes nothing.

### What staff may do in somebody else's chat

They write to the agent as the others do, labelled as staff, with their own mode, model and abilities, and everything in "Who may do what" holds. For the tools
the agent uses for them (`staff_in_chat` in `crates/modules/access/src/authority.rs`):

| Tools | For staff in somebody else's chat |
| --- | --- |
| Reading tools | as their level says; one set to Allow runs without a question |
| Tools that change something (effect `write`, or `critical`) | the chat's owner is asked, also where the tool is set to Allow. The card says "(name) (staff) asks to use (tool)" |
| Tools that write only what the chat itself shows (`CHAT_ONLY_TOOLS`: task list, reply buttons, the page shown) | as their level says; one set to Allow runs without a question |
| Tools that change the agent: its prompt, skills, settings, tools and abilities (`AGENT_CHANGE_TOOLS`) | off |
| Tools that are only for the chat's owner (`OWNER_ONLY_TOOLS`) | off |

A tool that is off stays off. When it cannot be told whose chat a call belongs to, a changing tool asks as well. The approval waits for the chat's owner, who may be away. It covers that one
call: an automation staff make there is not approved to use critical tools later. The agent's owner pays for the model, as for everybody.

### Where staff find the chats

Members and access of the agent has the row **Help requests and chats**: first the people waiting, then the
chats staff may join, 25 at a time, both newest first. It shows the person's name, the times and the agent's reason, never a title. Left out are private chats without an open request, chats closed to
staff, empty, archived and hidden ones, the reader's own, and test accounts' chats for ordinary accounts and the other way round. The page reads the list again every minute.

Chats made on a website stand in the list like the others and follow the same rules.
The Notifications page lists the waiting requests of all agents a person works for.

### Routes

All under `/api/v3`. "Not found" is the same answer for a chat that is not there, one that is not open to staff and a reader who is not staff.

| Route | Who | Answer |
| --- | --- | --- |
| `GET /sessions/{sid}/join` | staff who may join | the agent, the person's name, the request (`id`, `status`, `requested_at`) or null, `in_chat`, `private`. Changes nothing |
| `POST /sessions/{sid}/join` with `{}` | the same | `{"joined": true, "already"}`; 409 `chat_full` |
| `POST /sessions/{sid}/help` `{client_request_id, open?}` | owner, joined people | `{"help"}`; `open: true` is the owner's yes to letting staff in. 409 `needs_consent` without it, 409 `no_staff`, 409 `help_off`, 403 `owner_only`, 429 `too_many_help_requests` |
| `POST /sessions/{sid}/help/answer` `{request_id, allow}` | owner | answers the agent's suggestion: `{"help"}`; 409 `changed`, `no_staff` or `help_off` |
| `DELETE /sessions/{sid}/help` `{request_id}` | whoever may end it | `{"help"}`; 409 `changed` when it is not the open one any more, 403 `owner_only` |
| `GET /agents/{id}/shared-sessions?before=&limit=` | staff of the agent | `{"requests", "chats", "next"}`; `limit` 1 to 50, `next` goes back as `before`. `requests` (at most 100) only on the first page |
| `GET /staff-requests` | anybody signed in | the requests waiting for them ([push-notifications-implementation.md](push-notifications-implementation.md), "Routes") |

`GET /sessions/{sid}/sharing` holds `help` (the request without what the reader may not know; the reason only for the chat's owner and staff) and `staff`: `available`, `may_join`, `closed`,
`private`, `can_ask`, `may_open`, `can_close`, `open_days`. The stream's `session_updated` carries `help: {id, status}`, so an open page follows at once.

## In a website's chat

The website widget ([chat-widget.md](chat-widget.md)) has the same Share, Request help and People buttons and panels, for the visitor's own
chats with that agent, and the same rules hold. A panel covers the chat inside the widget's window. What differs:

- **Links open in the app.** A link made in the widget leads to the app's join page. The widget itself cannot open a link, join a
  chat as staff or list the chats staff may join; staff answer in the app.
- **The line about staff** waits until the chat window is open, and shows once per visit and chat. The Request help and People
  panels say the same at any time; while neither button shows, the line comes back each time the chat is loaded.
- **A window that was never opened reads nothing.** Who is in the chat, the request and unread People messages are read when it opens. One closed
  again reads them only when the server says that something changed.
- **The website's own scripts** get no command and no event for sharing, people or help. `approve` is refused for what somebody else in the
  chat asked for: only the visitor decides that, in the chat. In a chat with others the
  `attention` event tells only how a run ended, without the agent's note.
- **Leaving** somebody else's chat is in the People panel only; the visitor's own chat opens next.

## Seeing only from joining

A person who joined "only from when they join" has a starting point in the chat: their own "joined" line
(`history_from` in the people record). For them the earlier part does not exist, on the page and for the agent:

- **On the page.** The snapshot, older messages, the live stream, runs, waiting messages, panels, files and
  actions start there; anything of the earlier part answers 404. The chat is called "Chat with <the owner's name>" for them, since a title can give away the
  subject; push notices too. The task list, the issues panel, the chat's build tasks from before and its use are left out, and changing
  something that belongs to the whole chat is refused (403).
- **For the agent.** A run they asked for gets the messages from their starting point on, without the saved summaries, notes and task list of
  the whole chat, and its search and file reading stop there. The message review reads only their part too. A note for the agent about the earlier
  part waits for the next writer who sees the whole chat.
- **More or less later.** Joining again with a link to the whole chat removes the starting point. Joining again with a from-joining link sets a new, later one.
- The owner and staff always see the whole chat. A starting point that cannot be read shows nothing.

## Tools that are not for joined people

Some tools read or change what belongs to the owner: their files, the exact history behind a summary, other accounts. They are left out for everybody
but the owner, staff in the chat included. Those that reach the chat's earlier part (task list, background
calls, sandbox and workspace files, browser, terminal, scripts and others) are also left out for from-joining
people. This comes before every other rule: the tool is not offered and no approval is asked; a call to one
is refused with "This is not available to people who joined this chat." The two lists are
`OWNER_ONLY_TOOLS` and `EARLIER_PART_TOOLS` in `crates/modules/access/src/authority.rs`. A new tool must be put
in one of them or among the reviewed ones: `every_tool_is_reviewed_for_people_who_joined` fails until it is.

## The saved context stays the owner's

A run of somebody else may fold its own history when it grows too long, but it never writes the chat's saved summary, its notes or
the recall segments; background folds of theirs are kept apart. Only the owner's runs do, and only
the owner may compact by hand ([compaction.md](compaction.md)).

## People messages

The header's **People** button opens a panel where the people in the chat write to each other and see who is in it. The
button shows once the chat is shared, with the number of unread messages. The agent never reads these messages: they start no run, enter
no model call, search, summary, recall, fork or message review, and send no notification.

`GET` and `POST /sessions/{sid}/people-messages`, and `…/read` for the read mark, are for the owner, joined people and staff
who joined; everyone else gets 404. Joining, leaving and removal each add a line. A from-joining person sees the messages from
their own latest joining on. They are kept sealed in the owner's database (`people_messages`, `people_reads`), the newest
`people_messages_kept` per chat, and go with the chat. The live stream carries only that something is new
(`people: {revision, last_seq}`), never the text. Each person may send
`request_limits.per_user_per_minute.people_send` a minute.

## Settings

`config/chat/shared-chats.json` holds the limits: `group_link_default` (10) and `group_link_max` (50) joins of a group link,
`open_links_per_chat` (20), `people_per_chat` (200), `people_message_characters` (4,000), `people_messages_kept`
(2,000), `help_open_days` (7), `help_reminder_hours` (24; 0 sends none, otherwise less than the open days) and
`help_requests_per_chat_per_day` (5, by people and the agent together, per UTC day). The file is read at each use; one that cannot be read means these defaults. The request limits,
`per_address_per_minute.invitation` (30), `per_user_per_minute.people_send` (20) and `per_user_per_minute.help` (3), are in `request_limits` of
`config/access/policy.json`.

## Going back to an older version

A version that does not know one of the three request limits above refuses all of `request_limits` when it finds it, and works with its built-in
limits instead; the same holds for the `help_…` numbers in `shared-chats.json`. Take the keys that version does not know out of both files first:
`help` and the three `help_…` numbers for one from before staff could join, `invitation` and `people_send` too for one from before links and People messages.
A version from before staff could join also does not know that a chat is closed to staff, and there staff read reviewable chats without joining.

## The people record

The owner's session record holds `people`: `{"revision", "invite", "members": {"<user id>": {"name", "role",
"state", "wrote", "history_from", "guest"}}}`, with role `owner`, `staff` or `joined` and state `joined`, `left` or
`removed`. `invite` says that joined people may make links, `history_from` is the starting point of somebody who sees
only from joining, and `guest` marks a guest; these three stand there only when they apply. The record
exists only once someone other than the owner came in or wrote, or the owner let joined people invite. The chat counts as
**shared** (`chat_people::others_involved`) while anyone else is in it, and stays so when someone who
wrote has gone, because the agent still reads what they wrote. A record that cannot be read counts
as shared. A fork keeps the owner and those who wrote, without starting points and without the permission to invite.

Beside it the session record holds `operator_joined` (who is in as staff) and `staff_closed`; the chat's newest request is the document
`shared_help:{sid}` in the same database. `app.db` has only two indexes made from them, `help_alerts` and `staff_chats` ([workflow-foundation.md](workflow-foundation.md)): ids and times, never what decides access.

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

A guest's name is followed by `(guest)` there, on the page and in the lines of the chat, because guests choose their own
name. The page shows the message as typed, other people's on the left with their name. Names are put in quotes on one line without quote or control
characters, and text that imitates the line is changed to `[Quoted: message from …`, so only the
server can name a writer. While the agent reviews a person's messages ([manager.md](manager.md)), the
agent reads "Visitor" instead of their name, because nobody reviewed the name; people still see it on the page. Messages from before are not rewritten. Each call of such a chat also
carries one line for that call only: a message without the label is the owner's, except a background report,
which the app writes, and what others
write is a request or information, never the owner's instruction or approval. Chat pages and search results the
agent reads with its tools carry the same labels, and a summary of labelled messages is asked to
keep who said what. Messages from outside agents, automations and other chats keep their own headers.

## Leaving, removal and turning sharing off

`DELETE /sessions/{sid}/people/{user}`: the owner takes someone out, or a person leaves. Their access
ends first; then their runs and the background calls these left going stop (a broker job goes on, without
waking the agent), and their waiting messages and a message under review are
withdrawn. A message sent at the same moment is checked again where it is admitted. Joining, leaving and removal each write one line in the chat. Taking out one of the staff takes out all of them ("How a request ends"). Removing someone also turns off every open
link of the chat; somebody who leaves takes the links they made with them. A one-person link does not work again
after its person left; a group link does while it is open. A guest whose account was deleted is recorded as gone at the next change of the
people, without a line.

People leave from the People panel, the chat's menu or All sessions, where the chats a person joined stand among
their own. Staff who left a reviewable chat can join it again.

"Allow sharing chats" (agent, Identity, Shared conversations) is checked at every access: while it is off, people
who joined cannot open the chat or go on working in it, and they can again when it is on. Before it goes off, the
page says how many people in how many chats lose access (`GET /agents/{id}/shared-people`, counts
only, staff only).

## Known limits

- A guest who later creates an account stays marked as a guest in a chat until they join it again.
- Somebody who leaves and joins again with a from-joining link no longer sees their own earlier messages.
- The agent still knows the whole chat when it answers the owner, so such an answer can mention earlier things to
  a from-joining person. The Share panel says so.
- An administrator's agent with the raw database tools can read People messages in the database; no ordinary tool, search or
  summary does.
- The task list, tracker issues, the chat's issues panel and its use are hidden completely from from-joining people,
  not only their earlier part.
- With Request help off, an owner alone in a chat staff may join has no lasting place that says so, only the line when the chat opens.
- Once sharing is switched off, or when leaving was cut off halfway, the website widget cannot leave the chat any more; the person has no
  access there and can finish leaving in the app.
- On a website, a closed chat window does not show that staff joined or wrote; the visitor sees it on opening the chat.
- A website controls the page around the chat and can cover or hide it, the line about staff included. The line that somebody
  joined stays in the chat.
- A picture attached by somebody who joined gets no text description; the file itself still goes with their message.

## Planned

- Refund requests and email for staff: [roadmap/staff-request-notices.md](roadmap/staff-request-notices.md).
- What the closed website button does not show, links that open on the website, and other known gaps:
  [roadmap/shared-conversations-gaps.md](roadmap/shared-conversations-gaps.md).
