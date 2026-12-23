---
status: deferred
summary: Agent-written skills (own skills) and the single skill argument for load_skill - shipped and described here (no other doc covers it); its Not decided questions are postponed 2026-12-23
---

# Agent-written skills (own skills) and one skill argument

**Deferred 2026-12-23** (roadmap triage with the user). Own skills, the single `skill` argument and the `own_` prefix have shipped, and the sections below describe them as they are. Only the "Not decided" questions are open, and they are postponed. What would bring it back: several people using one agent's own skills, or a request to share own skills between agents.

## How own skills fit the code

- **Own skill:** a selectable skill an agent saves for itself with `manage_agent_skills` (save, list, read, remove). It is a private per-agent record (name, description, instructions, mode, revision). It does not go through a build or release.
- **Name:** every own skill name starts with `own_` followed by 1-58 lowercase letters, digits or underscores. The save branch in `crates/modules/extensions/host/plugins.rs` refuses any other name with "Own skill names start with own_ and continue with lowercase letters, digits or underscores".
- **No collision with bundled skills:** the test `no_bundled_skill_or_tool_id_uses_the_own_prefix` (`crates/modules/abilities/src/own_skill_names_tests.rs`) walks `abilities/` and fails if any bundled skill or tool-skill id starts with `own_`. So an own skill can never share an id with a bundled one, and no save-time check against bundled names is needed.
- **Stored identity:** internally a loaded own skill is still recorded as `ability_id: "base"`, `kind: "own"`, `skill_id: <name>`, so stored runs keep their shape. The `base` value is an internal placeholder; the agent is the real owner. The agent never sees or sends it.
- **Mode:** `own_asset` accepts only `selectable` records; `off` hides a record from `list_skills`.

## One agent argument

`load_skill` takes only `{"skill": "<id>"}`; `tool_name`, `ability_id`, `kind`, `skill_id` and `expected_catalog_version` are gone, with no compatibility layer. `resolve_skill` (`crates/modules/abilities/host/base/skills_adapter.rs`) tests the id against a visible tool's skill, every visible ability and selectable skill, and this agent's own skill, each through the normal access gates (`load_asset`):

- one match loads it;
- a visible tool with no skill returns that the schema is complete;
- no match: "No visible skill has id `<id>`. Find skill ids with list_skills, or use a tool name from your tool list.";
- several matches: "Skill id `<id>` matches <n> visible skills (<kind> <id> of <ability>; ...). A skill id must name one skill: ask an administrator to rename one.";
- a malformed id: "Invalid skill id `<id>`: use only lowercase letters, digits and underscores, up to 64 characters, for example skill: "ui_design".".

`list_skills` rows show the `skill` value to pass.

## Version control without a catalog version

Agents pass no version. The server keeps versioning internally:

- Each own skill keeps a `revision`. Saves take `expected_revision` (`manage_agent_skills`), so two writers cannot overwrite each other.
- The own-skill revision is part of the load_skill fingerprint, so a load that races an edit is rejected.
- Each load returns the current text with its `sha256` and the catalog version as receipts; `apply_selection` records the load only when both are valid hashes.
- Loaded skills are stored by identity only (no text, hash or revision), so the next load or context assembly reads the newest text of an updated skill.
- Earlier tool results in a conversation keep the old text until the conversation is compacted.

## Not decided

- Who may read an agent's own skills when several people use the same agent. Left open: it needs more development, probably an Agent own skill ability with configuration an agent designer can choose. Main Notes already cover most of this need, since they are notes kept across sessions.
- Whether own skills may be saved in any mode other than `selectable`.
- Whether an own skill can ever be shared with another agent. Recommended: no.
- Whether the internal `ability_id: "base"` placeholder for own skills is dropped from the stored selector.
