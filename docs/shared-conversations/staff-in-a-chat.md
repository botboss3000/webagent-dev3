---
title: "Staff in a chat"
status: living
summary: "Staff in a chat, a part of Shared conversations"
index: false
covers: crates/modules/chat/src/help.rs, crates/modules/chat/host/storage/staff.rs, crates/modules/chat/access/src/lib.rs, web/chat/sharing/*, web/pages/join/*
---

# Staff in a chat

Part of [Shared conversations](../shared-conversations.md).

Staff are the agent's owner and its active Operators. An app administrator is staff only as one of these. The page calls them "the
team behind" the agent.

## Joining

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

## What the people in the chat are told

Each time the owner or a joined person opens a chat staff may join at any time, a line over the messages says "The team behind (agent) can
join this chat. You'll see it when someone does." It goes after 2 seconds, moves nothing and takes no clicks; reconnecting does not
show it again. It is not shown to staff, nor when the agent has no staff besides the reader and the chat's owner.
The same text stays readable in the Request help panel and in the People panel. The first needs "Enable Request help" or an open
request, the second somebody else who is or was in the chat, or a People message. So with Request help off, an owner alone in the chat has only the 2-second line.

## Asking for help

The header's **Request help** button opens a panel that asks a person from the team to join. The button is there while "Enable
Request help" (agent, Connections and sharing, Shared conversations; off by default) is on and somebody can be alerted, and as long as a request is open; it reads
"Help asked" while staff are awaited and "Staff joined" once one came in. Staff themselves cannot ask.

| Who asks | Operator-reviewable chat | Private chat, or one closed to staff |
| --- | --- | --- |
| The chat's owner | staff are alerted | the button says that asking also lets the team in; then they are alerted |
| A joined person | staff are alerted | no: "Only (owner) can let the team into this chat." |
| The agent (`request_human`) | staff are alerted | a card asks the chat's owner first, "Ask for help" or "Not now"; nobody is alerted before the yes |
| The agent passing on a refund request (`shop_refund_request`, [shop.md](../shop.md)) | as `request_human`: the request's reason is the refund's fixed text | as `request_human`; the card shows that text as the reason |

A chat has one request at a time; asking while one is open gives that one back. Its states (`crates/modules/chat/src/help.rs`):

| State | Meaning | Goes on to |
| --- | --- | --- |
| `asking` | the agent asked, the chat's owner has not answered. Only the owner sees it | `pending`, `cancelled`, `expired` |
| `pending` | staff are alerted and may join | `taken`, `cancelled`, `expired` |
| `taken` | somebody from staff joined. More may still come | `closed` |
| `closed`, `cancelled`, `expired` | at its end | a new request |

- **Whom it alerts:** the agent's owner and its Operators, but not whoever asked nor the chat's owner; what they get and when it goes away is in
  [push-notifications.md](../push-notifications.md), "When somebody asks for a person". With nobody to alert, nothing is asked.
- **What staff read before joining:** the person's name, the times, and the agent's reason (at most 300 characters); never the chat's title or text.
- **Joining takes the request.** Everybody's alert goes. An agent that asked is told that somebody joined, or that the request was cancelled or ran out.
- **The agent keeps answering** meanwhile and after staff joined. Its tool says what really happened: staff alerted, the user asked first, somebody already in,
  nobody to reach, or too many requests today.

## How a request ends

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

## What staff may do in somebody else's chat

They write to the agent as the others do, labelled as staff, with their own mode, model and abilities, and everything in "Who may do what" holds. For the tools
the agent uses for them (`staff_in_chat` in `crates/modules/access/src/authority.rs`):

| Tools | For staff in somebody else's chat |
| --- | --- |
| Reading tools | as their level says; one set to Allow runs without a question |
| Tools that change something (effect `write`, or `critical`) | the chat's owner is asked, also where the tool is set to Allow. The card says "(name) (staff) asks to use (tool)" |
| Tools that write only what the chat itself shows (`CHAT_ONLY_TOOLS`: task list, reply buttons, the page shown, and `request_site`, which the asking editor answers in a panel only they see) | as their level says; one set to Allow runs without a question |
| Tools that change the agent: its prompt, skills, settings, tools and abilities (`AGENT_CHANGE_TOOLS`) | off |
| Tools that are only for the chat's owner (`OWNER_ONLY_TOOLS`) | off |

A tool that is off stays off. When it cannot be told whose chat a call belongs to, a changing tool asks as well. The approval waits for the chat's owner, who may be away. It covers that one
call: an automation staff make there is not approved to use critical tools later. The agent's owner pays for the model, as for everybody.

## Where staff find the chats

Members and access of the agent has the card **Help and chats** (under its Conversation privacy row): first the people waiting, then the
chats staff may join, 25 at a time, both newest first. It shows the person's name, the times and the agent's reason, never a title. Left out are private chats without an open request, chats closed to
staff, empty, archived and hidden ones, the reader's own, and test accounts' chats for ordinary accounts and the other way round. The page reads the list again every minute.

Chats made on a website stand in the list like the others and follow the same rules.
The Notifications page lists the waiting requests of all agents a person works for.

## Routes

All under `/api/v3`. "Not found" is the same answer for a chat that is not there, one that is not open to staff and a reader who is not staff.

| Route | Who | Answer |
| --- | --- | --- |
| `GET /sessions/{sid}/join` | staff who may join | the agent, the person's name, the request (`id`, `status`, `requested_at`) or null, `in_chat`, `private`. Changes nothing |
| `POST /sessions/{sid}/join` with `{}` | the same | `{"joined": true, "already"}`; 409 `chat_full` |
| `POST /sessions/{sid}/help` `{client_request_id, open?}` | owner, joined people | `{"help"}`; `open: true` is the owner's yes to letting staff in. 409 `needs_consent` without it, 409 `no_staff`, 409 `help_off`, 403 `owner_only`, 429 `too_many_help_requests` |
| `POST /sessions/{sid}/help/answer` `{request_id, allow}` | owner | answers the agent's suggestion: `{"help"}`; 409 `changed`, `no_staff` or `help_off` |
| `DELETE /sessions/{sid}/help` `{request_id}` | whoever may end it | `{"help"}`; 409 `changed` when it is not the open one any more, 403 `owner_only` |
| `GET /agents/{id}/shared-sessions?before=&limit=` | staff of the agent | `{"requests", "chats", "next"}`; `limit` 1 to 50, `next` goes back as `before`. `requests` (at most 100) only on the first page |
| `GET /staff-requests` | anybody signed in | the requests waiting for them ([push-notifications-implementation.md](../push-notifications-implementation.md), "Routes") |

`GET /sessions/{sid}/sharing` holds `help` (the request without what the reader may not know; the reason only for the chat's owner and staff) and `staff`: `available`, `may_join`, `closed`,
`private`, `can_ask`, `may_open`, `can_close`, `open_days`. The stream's `session_updated` carries `help: {id, status}`, so an open page follows at once.
