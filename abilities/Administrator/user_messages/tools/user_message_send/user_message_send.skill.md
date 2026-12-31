---
id: user_message_send
title: Send a message to an app user
when_to_use: Answer an app user in a conversation, or start a new one, after the administrator agreed to the text.
default_mode: on_request
owner_tier: [administrator]
minimum_access: administrator
keywords: user, message, send, answer, reply
---

# user_message_send: write to an app user as the team

- `username` is who gets it. Add either `conversation` (answer there; it has to be that user's) or
  `subject` (start a new one).
- Show the text in the chat first. The approval card shows the same text; change it before you
  call, because a sent message cannot be edited or removed.
- `answer_needed: true` only when something really waits for the user.
- A message in a closed conversation opens it again.
- Only an active account that is no guest can get one. It has to be the administrator's own
  chat, with nobody else in it.
