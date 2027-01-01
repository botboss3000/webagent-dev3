---
status: roadmap
summary: Tool guidance conversion roadmap: four-layer split progress, per-tool index, tally
---

# Tool guidance conversion roadmap

Working document tracking the conversion of every tool to the four-layer guidance
scheme. The **intended design** (the four layers, placement order, split rules, and
the bare-schema requirement) lives in [tool-policy.md](tool-policy.md) section 9.
This document tracks **progress**: what has been converted, what has not, and the
per-tool index. Its entry in [docs/index.md](index.md) is generated at release from this file's front matter.

## Conversion status (tally)

Measured against every `*.tool.json` under `abilities/` (295 total). A tool counts as
**fully converted** only when all three hold:

1. **Bare schema** — `parameters` contains no `description` anywhere (names, types,
   limits, enums, patterns and `required` only; the tool's own one-line `description`
   is allowed).
2. **Hints** — a `hints` object is present (`hints.arguments` keyed by argument name,
   `hints.actions` keyed by `action` value).
3. **Skill** — a `<tool>.skill.md` exists beside the `tool.json`.

| Status | Count | Share |
| --- | --- | --- |
| Fully converted (bare + hints + skill) | 59 | 20.0% |
| Partially converted (bare schema, no hints) | 204 | 69.2% |
| Not started (property descriptions remain) | 32 | 10.8% |
| **Total tools** | **295** | 100% |

Partial breakdown by ability (bare schema present, hints missing):

| Ability | Partial |
| --- | --- |
| Core | 95 |
| Commerce | 39 |
| Administrator | 26 |
| Memory | 17 |
| Web | 17 |
| Developer | 8 |
| Devices | 2 |

Not-started breakdown by ability (property descriptions still present):

| Ability | Not started |
| --- | --- |
| Administrator | 11 |
| Core | 10 |
| Memory | 10 |
| Web | 1 |

## Index of fully converted tools (59)

### Administrator (3)
build_work, file_read, file_search

### Core (5)
change_agent_setting, change_app_setting, change_user_setting, find_setting,
recall_compacted

### Developer (49)
cf_d1_read, cf_d1_write, cf_dns_write, cf_kv_read, cf_kv_write, cf_pages_delete,
cf_pages_deploy, cf_pages_read, cf_pages_write, cf_queue_write, cf_storage_delete,
cf_workers_delete, cf_workers_read, cf_workers_release, cf_workers_write, cf_zone_read,
gh_access, gh_access_write, gh_branch_delete, gh_checks_read, gh_commit, gh_issues_read,
gh_issues_write, gh_pr_create, gh_pr_merge, gh_pr_read, gh_pr_write, gh_pull,
gh_releases_read, gh_releases_write, gh_repo_create, gh_repos_read, gl_access, gl_access_write,
gl_branch_delete, gl_commit, gl_issues_read, gl_issues_write, gl_mr_create, gl_mr_merge,
gl_mr_read, gl_mr_write, gl_pipeline_read, gl_pipeline_write, gl_pull, gl_releases_read,
gl_releases_write, gl_repo_create, gl_repos_read

### Web (2)
browser_read, browser_input

## Not yet converted (31) — still carry property descriptions

abilities/Administrator/codebase_admin: checkout_edit, file_edit, file_list, file_write
abilities/Administrator/diagnostics: agent_review, read_diagnostics, test_login
abilities/Administrator/git_control: source_remote_commit, source_site_create
abilities/Administrator/host_admin: host_admin
abilities/Administrator/native_tools: performance_work
abilities/Core/agent_management: start_session
abilities/Core/automation: remind_me, schedule_task, update_automation
abilities/Core/base: script_run, script_save
abilities/Core/decision: decide_with_jev, score_directory_with_jev
abilities/Core/main_notes: main_notes_write
abilities/Core/task_progress: task_list_write
abilities/Memory/wiki_context: wiki_backlinks, wiki_create, wiki_delete, wiki_get,
wiki_get_revision, wiki_history, wiki_restore, wiki_search, wiki_set_status, wiki_update

## Update log

- 2026-12-28: the Browser Extension ability and its two tools were removed (broker task
  `browser-extension-removal`); `browser_extension_action` left the not-converted list. The tally
  above was not recomputed.
- 2026-11-29: `build_work` — bare schema (hints and consolidated skill next).
- 2026-12-30: `account` (`read_account`, `change_account`, `end_account_access`,
  `list_models`, `change_model`): written to the current layout from the start.
- 2026-11-29: `config_controller` (`find_setting`, `change_user_setting`,
  `change_agent_setting`, `change_app_setting`) — bare schemas, `usage_hint` with
  argument hints, consolidated skills; colour refusal texts carry the next step.
- 2026-12-01: `browser_read` — bare schema, `usage_hint` with 20 argument hints and
  16 action hints, condensed skill.
- 2026-12-01: split this roadmap out of `tool-policy.md` (section 9). Seeded tally
  and index from the current tree (52 fully converted / 199 partial / 44 not started
  out of 295).
- 2026-12-01: documented the full rebuild required to refresh the API's
  administrator catalog after a tool conversion.
- 2026-12-01: `browser_input` — bare schema, `usage_hint` with 9 argument hints
  and 9 action hints, condensed skill.

- 2026-12-02: `file_read` — bare schema, 7 argument hints (the over-limit rejection now
  says how to continue), condensed skill. Recounted from the tree, which also moved
  `gh_repo_create` and `gl_repo_create` to fully converted and six other tools from not
  started to partial.
- 2026-12-02: `recall_compacted` — `limit_chars` hint (at most 4096 characters; page on with
  `offset_chars`), so the over-limit rejection says how to continue; one skill line.
- 2026-12-02: `file_search` — bare schema, 8 argument hints (including regex syntax; an
  invalid regex and a missing path now say what to send next), condensed skill.

## Releasing a converted tool: full rebuild for the API

`plugin_deploy` publishes the changed tool files to the live checkout and the
loop's `assets/current` overlay, but it does not recreate the API container. The
API loads its administrator catalog from `/opt/v3/abilities`
(`V3_ABILITIES_ROOT`) once at startup, so after a conversion the Abilities page
keeps the previous release's schema and skill until the API is recreated.

To correct the API after a conversion, do a full Rust rebuild through the broker
(`buildctl rebuild --mode dev`, or an ordinary `build_deploy` task). The deploy
stage replaces the API and loop containers with the new release root and rewrites
`/opt/v3/abilities` and `/opt/v3/config`, so the API starts against the converted
guidance. A manual API-container recreation is only a rollback-safe fallback:
keep the previous container stopped and verify the new mount, health and
`/health/ready` 200.

Until the API read handlers use the live published catalog
(`live_assets::catalog`), a conversion is not visible in the Abilities page until
that full rebuild has run.

## How to update this document

When converting a tool, move it between the lists above, recompute the tally, and
update this file's front matter status. A conversion is
not complete until the tool has a bare schema, hints, and a consolidated skill, has
been checked with a deliberately bad call reading the real rejection text, and has
been rebuilt so the Abilities page serves the new guidance.
