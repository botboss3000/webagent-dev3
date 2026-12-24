---
status: living
summary: Agents' own skills - selectable skills saved for one agent without a release - and the single skill argument of load_skill that loads them beside bundled skills.
covers: crates/modules/storage/host/src/own_skills.rs, crates/modules/abilities/host/base/skills_adapter.rs, abilities/Core/agent_management/tools/manage_agent_skills/*, crates/modules/abilities/src/own_skill_names_tests.rs, crates/modules/extensions/host/plugins.rs, abilities/Core/self_editing/tools/save_own_skill/*, abilities/Core/self_editing/tools/remove_own_skill/*, abilities/Core/self_editing/tools/shared/self_edit.rs, crates/modules/access/src/authority.rs, abilities/Core/agent_management/plugin/lib.rs
---

# Agents' own skills

An own skill is a selectable skill saved for one agent: a name, a description and
instructions, kept in that agent's own storage. It needs no build or release, so a skill can be
written, tried and changed while the agent is in use. Bundled skills live in `abilities/` and
change only through releases; own skills are the per-agent complement.

## Saving and removing

Two routes write the same store:

- The Agent Management tool `manage_agent_skills` (actions `list`, `read`, `save`, `remove`).
  It is a critical tool, and every action requires agent administration of the named agent
  (`can_manage`), and that agent's owner must be within the current agent's reach
  (`agent_in_reach`); otherwise it is refused with "Agent administration required".
- The Self Editing tools `save_own_skill` and `remove_own_skill`, both critical, for the agent
  of the current chat. They refuse a caller who does not own the chat and a run that does not
  belong to that chat and agent (`abilities/Core/self_editing/tools/shared/self_edit.rs`).
  They also require agent administration: live access turns them off for anyone but the
  agent's owner or an appointed agent administrator (`tool_decision_for_abilities` in
  `crates/modules/access/src/authority.rs`), so they are not offered to anyone else, and a
  call is refused before it runs with "Tool invocation denied: this caller may not use this
  tool". The tools recheck access themselves before writing and refuse with "Self-edit tool
  unavailable under current access" if it changed after that check.

Rules for each saved skill:

- **Name:** a new skill needs `own_` followed by 1-58 lowercase letters, digits or
  underscores. A name over 64 characters is rejected as invalid arguments before the tool
  runs, and so is a `save_own_skill` name with any other character. `manage_agent_skills`
  refuses a character other than ASCII letters, digits, `_` or `-` with "Invalid identifier"
  (the tool's own argument check), and an uppercase letter or `-` with "Invalid own-skill
  selector or revision". A new skill's name without the prefix, or with nothing after it, is
  refused with "Own skill names start with own_ and continue with 1 to 58 lowercase letters,
  digits or underscores". The store checks this (`mutate_own_skill`), so it holds on both
  routes. A skill saved earlier without the prefix still loads and can be changed or removed;
  to rename it, save it under a new name and remove the old one.
- **Revision:** each own skill has its own `revision`. `save` and `remove` require
  `expected_revision`, the named skill's current revision (0 to create it). A value that
  does not match is refused with "Own-skill revision mismatch", so two writers cannot
  overwrite each other. A `manage_agent_skills` remove with 0 is refused earlier, with
  "Invalid own-skill selector or revision"; `remove_own_skill`'s schema requires at least 1,
  so 0 is rejected as invalid arguments before the tool runs. A retried call returns the first result instead of
  writing twice. The agent's list also has a list revision, which is part of the
  `list_skills` and `load_skill` fingerprint.
- **Mode:** every saved record is `selectable`. Loading refuses a record in any other mode.
- **Limits:** at most 32 own skills per agent; a description of 1-256 bytes without control
  characters; instructions up to 16,384 bytes; descriptions and instructions of all the
  agent's own skills together up to 65,536 bytes.

Own skills are stored in the agent's database under one key per agent, so they belong to the
agent, not to the person who saved them.

## Finding and loading

`list_skills` lists the agent's own skills, with ability `base` and kind `own`, only when
it is called with ability_id `base`; each row's `skill_id` is the id to pass on. `load_skill` takes only `{"skill": "<id>"}`.
`resolve_skill` tests the id against a visible tool's skill, every visible ability and
selectable skill, and this agent's own skills, each through the normal access gates:

- one match loads it;
- a visible tool with no skill answers that its schema is complete;
- no match: "No visible skill has id `<id>`. Find skill ids with list_skills, or use a tool
  name from your tool list.";
- several matches: "Skill id `<id>` matches <n> visible skills (...). A skill id must name one
  skill: ask an administrator to rename one.";
- a malformed id: "Invalid skill id `<id>`: use only lowercase letters, digits and
  underscores, up to 64 characters, ...".

The test `no_bundled_skill_or_tool_id_uses_the_own_prefix` fails if any bundled skill or
tool-skill id starts with `own_`, so a new own skill cannot share
a bundled id. One saved without the prefix before the store checked names can; `resolve_skill`
then reports several matches.

An own skill's text is untrusted agent-written guidance: it is returned with source kind
`untrusted_agent_skill`, activates nothing and grants no permission. In a shared chat, `list_skills` and
`load_skill` refuse every caller but the chat's owner ("Shared chat membership does not
authorize caller-owned private records").

## Versions and receipts

Agents pass no version; the server keeps it:

- The own-skill revision is part of the `load_skill` fingerprint, so a load that races an
  edit is refused rather than returning old text.
- A skill's first load in a conversation returns its current text with its `sha256` and the
  catalog version as receipts; `apply_selection` records the load only when the receipt
  names the same skill the call asked for and both hashes are valid.
- Loading a skill already selected in the conversation returns status `already_available`
  without text, even after the skill was edited. The text stays in the conversation as that
  first tool result until compaction; after compaction the selector places the skill's
  newest text among the skills, because loaded skills are stored by identity only (no text,
  hash or revision).
- A loaded own skill is recorded as ability `base`, kind `own`, so stored runs keep one
  selector shape. `list_skills` rows and the load reply show these values.

## Limits

- Anyone whose runs may load skills on the agent can load its own skills; there is no
  per-person scope. Open questions: `docs/roadmap-deferred/agent-own-skills.md`.
- No sharing between agents and no mode other than `selectable`.

## Where the code is

- `abilities/Core/agent_management/tools/manage_agent_skills/manage_agent_skills.tool.json`: the tool's arguments
- `abilities/Core/agent_management/plugin/lib.rs`: `skills` and `Arguments::id` (the tool's
  argument checks, "Invalid identifier")
- `crates/modules/extensions/host/plugins.rs`: `skills` (authorization, revision)
- `abilities/Core/self_editing/tools/save_own_skill/save_own_skill.rs`, `remove_own_skill/remove_own_skill.rs`
  and `shared/self_edit.rs`: the Self Editing route and its access checks
- `crates/modules/access/src/authority.rs`: `tool_decision_for_abilities` (the Self Editing
  tools only for agent administrators)
- `crates/modules/storage/host/src/own_skills.rs`: `list_own_skills`, `load_own_skill`, `mutate_own_skill` (name rule)
- `crates/modules/abilities/host/base/skills_adapter.rs`: `view`, `resolve_skill`, `pick_skill`, `load_asset`, `own_asset`
- `crates/modules/abilities/src/selection.rs`: `apply_selection`
- `crates/modules/abilities/src/own_skill_names_tests.rs`: `no_bundled_skill_or_tool_id_uses_the_own_prefix`
