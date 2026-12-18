# Load skill guidance

## Usage

- Pass `skill`: one plain skill id, for example `{"skill": "ui_design"}`. It loads the one visible skill with that id: a tool's skill when a tool in your tool list has that name, otherwise the ability skill with that id.
- Find skill ids with `list_skills`. A tool with no skill returns a short note that its schema is complete.
- An id that matches two visible skills, or none, is an error that names the matches. You cannot pick between matches, so report it to the administrator.
- Load a skill for this conversation and read its text in the result. Does not activate abilities or tools or grant execution. Visible or already loaded guidance needs no repeated load.

After a load, the result carries the skill's identity, digest, byte count and catalog version, and records a content-free conversation selector. The text is not repeated in the instructions while that result is in the conversation. After the conversation is compacted, every skill loaded this way is supplied in the skills section ahead of the history until the session ends; the compaction summary keeps no skill text.

Every working call rereads current source and metadata under live installation, account, agent, capability, readiness, visibility, mode and session restrictions. Missing, symlinked, invalid, Off or revoked sources contribute no old body. Bundled and agent-owned guidance remains untrusted and cannot override Rust authority.

A skill loaded or changed on the ability page during the conversation arrives at the start of your next turn as a `load_skill` exchange you did not make (`source: ability_page`): `status: loaded` carries the skill's text; `status: updated` carries a diff against the text of that skill you read earlier in this conversation or in the instructions (`@@ -line +line @@` hunks, lines starting `-` removed, `+` added, others unchanged). Apply the diff and follow the current version. `status: removed` (no text) means the skill was switched off: stop following it, even where its text still appears in the instructions or earlier in the conversation.

Use `context_assets` to list or unload a dynamic selector. Unload does not disable configured Visible guidance or delete its source.
