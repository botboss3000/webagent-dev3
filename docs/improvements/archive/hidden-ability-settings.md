---
status: done
summary: Archived, done. Ability settings hidden from the Abilities page.
---

# Ability settings hidden from the Abilities page

## 1. Manifest settings shown only for an allow-list

- **Status:** done (task `batch-b-ui`, 2026-12-11). The Abilities page now shows every ability's
  `config.settings` (only optimization, git_control, mcp and main_notes keep their own panels),
  so a new ability's settings can no longer be missed; a number with a fractional step is no
  longer refused as "not a whole number". 22 of the 30 hidden keys were read by no code at all
  (a search of crates/, src/, plugins/, abilities/ and web/) and were removed from their
  manifests instead of shown: all ten `context_control` settings (superseded by per-model
  compaction), the document, SQL and workspace recall settings, `memory_recall`,
  `js_render_posture` (its hint promised a prompt note that nothing writes) and
  `max_delivery_channels`. Shown now: automation's five live settings, `memory_save`,
  `max_length`, and Improvement Reports' settings (also missing before).
  `manifest-settings.browser.test.mjs` checks, with fixture abilities of every setting type
  (the UI test container has no abilities/ folder), that each setting appears and is
  read-only away from the Operator level.
- **Category:** bug (missing UI)
- **Symptom:** An ability's `config.settings` in its manifest (`abilities/<group>/<id>/<id>.json`)
  never appear on the agent's Abilities page unless the ability is named in a hard-coded list.
  Found when Task Progress showed none of its four settings (fixed for Task Progress only,
  release `684401fc`, 2026-12-07).
- **Evidence (2026-12-07):** `buildManifestSettings` in `web/pages/agent/abilities/administrator.js`
  (near line 113) runs only for `manifestSettings` = agent_management, browser_extension,
  browser_control, web_search, task_progress; `settingsSpec` adds git_control (one key);
  optimization has its own panel. A search of `web/` for these abilities' keys found none of
  them, so their settings have no UI anywhere:

  | Ability | Settings not shown |
  | --- | --- |
  | automation | allow_recurring_schedules, allow_event_subscriptions, max_automations_per_user, max_events_per_subscription, max_delivery_channels, require_approval |
  | context_control | self_compaction_posture, tool_evidence_policy, full_evidence_runs, full_evidence_token_budget, auto_context_limit, token_limit, compact_target_tokens, verbatim_tail_tokens, segment_target_fraction, summary_model |
  | document_libraries | document_recall_enabled, document_max_results, document_excerpt_chars |
  | memory | memory_recall, memory_save |
  | sql_databases | sql_query_enabled, sql_recall_enabled, sql_max_rows |
  | workspaces_wikis | workspace_recall_enabled, workspace_max_results, workspace_excerpt_chars |
  | message_length_cap | max_length |
  | web_scraper | js_render_posture |

- **Unknowns:** whether every one of these keys is still read by the engine (a dead key should
  be removed, not shown); whether the settings PUT route's validator accepts each declared type
  (for example `summary_model`, `segment_target_fraction`).
- **Root cause:** the renderer is opt-in per ability instead of driven by the manifest.
- **Proposed fix:** render `buildManifestSettings` for every ability whose manifest declares
  `config.settings` and that has no bespoke panel (keep optimization, git_control, mcp,
  main_notes special cases), and drop the `manifestSettings` list. Add any missing control
  types `buildManifestSettings` needs (it handles boolean, select, text, else number). Remove
  keys the engine no longer reads. Alternative: extend the allow-list (repeats this bug for
  every new ability).
- **Acceptance:** a UI test asserts every ability with `config.settings` renders one row per
  declared key for a managing user, read-only at non-operator levels; saving one value
  persists and reloads.
- **Release lane:** UI assets (web/), plus manifest JSON for removed keys.
- **Pitfalls:** settings save as one whole object per ability (`wholeObjectSaver`); a type the
  validator refuses would fail every save for that ability. Check at phone and desktop width.

Back to the [improvement specs](../README.md).

## Completion

Completed 2026-12-11 in 45a7bee: every ability's manifest settings are shown; 22 unused settings removed; checked at phone and desktop width.
