---
status: living
summary: Agent instructions - the profile prompt made from the agent's name, short name and description, and the prompt slots: the Prompts page of the agent's Abilities, kept versions with compare and restore, who may delete history, and the New agent field.
covers: crates/modules/storage/host/src/agent_profile.rs, crates/modules/storage/host/src/prompt_versions.rs, crates/modules/storage/host/src/prompt_slots.rs, crates/modules/storage/host/src/own_skills.rs, crates/store-host/src/store.rs, src/api/ability_admin.rs, web/pages/agent/abilities/prompts.js, web/pages/agent/abilities/prompt-versions.js, web/pages/agent/abilities/prompt-names.js, web/pages/new-agent/create-page.js
---

# Agent instructions

An agent's instructions are its prompt slots: named texts in the agent's own encrypted
database (`agent_prompts`: name, order, lock, replace/append, sealed content, revision).
They are part of every model call's instructions ([context-assembly.md](context-assembly.md)),
so a save applies to the next reply in every open chat, visitors' chats included.

## Profile

Every agent's instructions start with its profile, before any slot:

```
You are <name> (<short name>)
Description: <description>
```

It is made from the agent's record at each model call (`agent_profile.rs`, `instruction_slots`) and never
saved, so a new name, short name or description applies to the next reply. An empty description
leaves its line out. It is edited on the **Dashboard's profile card**. The Abilities page shows it read-only under
**Prompts**, with a link to those fields; `GET /api/v3/agents/{id}/slots` returns it as `profile` beside
`slots`. Its slot name `__profile__` is reserved. An agent connected over MCP reads the same facts
in its greeting ([protocols.md](outside-agents/protocols.md), sections 4 and 5).

## Editing

- **Abilities → Prompts** (managers): New prompt slot first, then the profile, then Main
  instructions (the slot `identity`, created on the first save) and the other slots. Each prompt
  opens to an editable field with **History** under it (compare, bring a version back into the
  field, Delete old versions); a locked slot is read-only. Edits, new prompts and the chat modes'
  instructions and per-turn guidance (under "Modes and per turn guidance") wait in the page's
  draft until Save.
- **New agent**: an optional "What should this agent do?" field is saved as `identity` right
  after the agent is created.
- Agent tools: `edit_agent_prompt` (Agent Management) and `edit_own_prompt` (Self-Editing)
  write slots through the same stores; their edits are kept in history like the page's.

Every save is revision-fenced (`PUT /api/v3/agents/{id}/slots/{name}` with
`expected_revision`); a stale revision is refused.

## Versions

Every writer of `agent_prompts` (store-host `upsert_prompt_slot_receipted`, storage-host
`self_edit_prompt_slot`) calls `prompt_versions::record` in its own transaction:

- the new text is kept as a version with author (the acting user), `via` (`page` or
  `agent_tool`) and time; the text being replaced is kept first when no version holds it yet,
  so text saved before history existed can be restored;
- versions are sealed exactly like the slot, in `agent_prompt_versions` in the same database,
  and count toward the agent's storage. The newest **50** per slot are kept (worst case per
  agent: 50 × 64 KiB of all slots together, about 3.2 MB);
- a slot removed with `DELETE …/slots/{name}` keeps its history; restoring a version recreates
  it. Deleting the agent removes its database folder, versions included.
- Versions never enter a model call.

| Call | Who | Meaning |
| --- | --- | --- |
| `GET /api/v3/agents/{id}/slots/{name}/versions` | managers | newest first: `seq`, `revision`, `author`, `via`, `saved_at`, `preview` (first line, 120 characters); deletion markers `deleted: true` with `note` |
| `GET …/versions/{seq}` | managers | the full text |
| `POST …/versions/{seq}/restore {expected_revision}` | managers | saves that text through the ordinary fenced save, so a restore is a new version and can be undone; a locked slot refuses (409). The page does not call it: it puts the version's text back into the field, and Save sends the ordinary `PUT` |
| `DELETE …/versions` | the agent's owner or an administrator | removes every kept version, leaves a marker "History deleted: N versions" with who did it, logs it; the current text stays; a locked slot refuses |

These routes are HTTP-only for a signed-in person: agent browser and widget credentials have no
access (`credential_routes` `none`), and no agent tool lists, reads, restores or deletes
versions, so an agent cannot erase or pick the record that undoes its own edit. Only the text
comes back on restore: abilities, models, people and permissions are not part of a version.

The page draws every text with `textContent` (owner text may hold markup) and compares with a
line diff in the browser.
