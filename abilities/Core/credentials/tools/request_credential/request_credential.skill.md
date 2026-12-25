# request_credential

## Usage

- Request a private human credential form in the active conversation.
- Supply a plain key name and HTTPS service origin, plus a human label and the HTTPS page where the user creates the value when known.
- The form stays in this conversation until the user saves or dismisses it. End your turn: you are told the outcome and continue by yourself; never ask the user to tell you.
- A newer request takes its place; you are told, and may ask again once that one is answered.
- The user enters the value directly; models and mini apps receive only metadata.
- Does not grant network access or silently use this credential.
- On an agent another owner runs, a name already used for a key saved through other agents is refused: request the key under another name.
