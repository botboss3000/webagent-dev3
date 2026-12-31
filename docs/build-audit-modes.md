---
status: living
summary: The three modes of the Build Auditor agent (pre-build, dispute, late audit), where their text lives, and the rules for the agent
covers: crates/modules/agents/src/build_agents.rs, crates/modules/agents/src/build_auditor_setup.md, crates/modules/configuration/src/built_in.rs, crates/modules/administration/host/api/audit_watch.rs, abilities/Administrator/prebuild_audit/skills/**
---

# Build Auditor modes

One agent, the built-in `build_auditor`, does the build audits. Each kind of audit is a mode of that agent, and every audit is a new
chat that stays in one mode.

| Mode | Question it answers | In use |
|---|---|---|
| `prebuild` | What does this change break? | Yes |
| `dispute` | Is this claim true? | Yes |
| `postbuild` | This is live and nobody audited it: what is already broken? | Yes: the late audit (`docs/build-audit/late-audit.md`) |

Three places, each with one job:

- The mode text says how to judge.
- The `prebuild_audit` skill holds the evidence rules all modes share.
- The broker's message holds the facts of one audit.

The app puts an auditor's chat in the launch's mode before its first message (`enter_mode` in
`crates/modules/administration/host/api/audit_watch.rs`). An agent without that mode is reported to the broker and the chat
gets no message.

## Rules for the agent

- No tool may be left on "ask first": outside the built-in Auto mode such a call waits for a person, and nobody is there.
- No writing tools, and `set_execution_mode` is off.
- Each mode's first text is in `crates/modules/agents/src/build_auditor_setup.md`. The app writes it once, when it makes the agent, and a
  live text keeps no history. When a live text changes (the agent's Abilities → Prompts or its Modes and Models page), change that file in
  the same piece of work.

## Its own model for one mode

No code is needed. On the agent's Modes and Models page add the model to its list, choose it for the mode in the Chat modes card, and
save. A blank choice follows the default. The effort belongs to the model's entry in that list, not to the mode. The broker
records the model of the mode the chat really ran in. First candidate: `dispute`.

## A built-in agent

`build_auditor` and `broker_steward` ([broker-steward.md](broker-steward.md)) are made by the app at start when absent
(`start_build_agents`, `crates/modules/agents/src/build_agents.rs`), each only when the app ships its ability. A start never writes over
one that is there: models, texts and tools are the administrator's to change. They start without a model.
The one exception: every start saves `off` on each level for the abilities the agent keeps switched off
(`abilities_off` in `crates/modules/agents/src/build_agents.json`) where that level has no saved choice, so an
ability whose manifest now loads by default (`default_policy`) never reaches an existing build agent
(`keep_build_abilities_off` in `crates/modules/agents/host-storage/src/lib.rs`). A choice already saved is kept.

- Neither can be renamed, archived, deleted or left (`crates/modules/configuration/src/built_in.rs`; pages:
  `web/shell/built-in-agents.js`).
- Both are private: visitors stay off and only the owner and people given a level get in.
