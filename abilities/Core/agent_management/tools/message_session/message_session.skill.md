# message_session

## Usage

- Send an attributed message to a session in scope. steer (default) delivers at its next model step; now also replaces its current model call (the run continues).
- Either starts a run if it is idle.
- Returns admission, not the reply.
- When the receiving chat's agent belongs to another owner than this agent's, the message reaches it without this agent's name or this chat's title and id.
