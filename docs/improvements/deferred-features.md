---
status: deferred
summary: Legacy backlog. Per-tool publish hints; unused web module finder.
---

# Deferred features

**Status:** deferred (not defects; build only when the user picks one up) ·
**Category:** feature

Task-list item s15.11, session "Agent output optimization" (2026-12-06). Both
were dropped from that session's plan, not rejected.

---

## A. Per-tool `publish_hints` overrides in `tool.json`

### Background

Released in that session: `config/chat/agent-output.json` (descriptor
`agent-output.settings.json`) holds shared publish-hint rules. After a tool
result or background notice whose fields match a rule, the engine appends one
line telling the agent to publish a short user-facing message with
`publish_main_message`. It also labels history messages "(private, not user
facing)" / "(published, user facing)" in the model's copy only.

Engine code: `crates/modules/engine/src/agent_output.rs` (`read`,
`parse_bytes`, `validate`, `hint`, `matching_hint`), used in
`crates/modules/engine/src/runtime/run.rs` (`append_tool`) and
`runtime/background.rs` (`stage_background_notice`). Rules match on result
fields (`status`, `error_kind`, `promoted`, `state`, background end states),
never on tool arguments. Hints fire once per event and are skipped if the agent
already published in that step.

### Proposal

Let one tool add its own rules in
`abilities/<group>/<ability>/tools/<tool>/<tool>.tool.json`:

```json
"publish_hints": [{ "field": "output.state", "values": ["done","failed"], "event": "host change finished" }]
```

- Read at catalog load (not per call); checked before the shared rules.
- A malformed entry fails the catalog test (configuration catalog tests,
  `crates/modules/configuration/src/catalog.rs` area).
- Document in `docs/tool-policy.md` section 9 (tool guidance layers) and
  update its row in `docs/index.md`.

### Decided constraints

- Only add an override when a tool's results do not fit the shared fields;
  `build_work` and `host_admin` currently fit the shared rules.
- No length-based auto-promotion and no end-of-run nudges (both rejected by the
  user).
- `run.rs` hard-codes `"publish_main_message"` at dispatch; renaming the tool
  still needs a code change.

### Acceptance

A tool with an override gets its hint on a matching result and not otherwise;
an invalid override fails the catalog test; engine tests in `agent_output`
pass; live check on one real result.

---

## B. Unused web module finder (lesson 12)

### Proposal

A check (test or broker lint) that lists `web/**/*.js` and `.css` files that no
HTML page, import, or `<link>` reaches, starting from `web/index.html`,
`web/embed/embed.html` and page descriptors under `web/pages/` and
`web/admin/pages/`. Report, never delete automatically.

### Open questions

- Dynamic imports and descriptor-driven page loading: the finder must read the
  page descriptors, not only static imports, or it reports false positives.
- Where it runs: a Node test in the frontend suite (cheapest) vs a broker
  check.

### Acceptance

Runs on current source with zero false positives on known live pages; each
reported file is confirmed unused by search before anyone removes it.

Back to [improvements](README.md) · [documentation index](../index.md).
