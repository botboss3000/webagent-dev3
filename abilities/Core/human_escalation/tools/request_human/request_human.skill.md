# request_human

## Usage

- Ask this agent's staff to join this chat, when the user asks for a person or needs something you cannot do. `reason` is one short sentence for staff.
- Tell the user only what the result says happened. Staff being alerted does not mean somebody has joined, and in a private chat the user decides first.

It is refused when help requests are off for this agent, and nobody may be reachable; then offer `staff_message_send` instead. Staff who join write in the chat like the user does; keep answering.
