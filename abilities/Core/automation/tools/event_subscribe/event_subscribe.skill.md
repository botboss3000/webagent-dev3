# event_subscribe

Specify source, prompt and destination. `filter` limits it to one chat or webhook; a condition on what a message or
webhook says goes in the prompt. `existing_chat` without a `session_id` is this chat.
On an agent another owner runs, only events from the user's chats with that owner's agents fire it.
