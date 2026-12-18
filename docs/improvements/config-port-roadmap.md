---
status: open
summary: Legacy backlog. Legacy ui/ settings still read by web/.
---

# Config port roadmap: legacy `ui/` settings → `web/`

Status: open · Started 2026-12-07

The `config/` files were written for the retired `ui/` front end. This page records,
per setting, whether the `web/` code reads it, where it now lives, and what is left.
Update a row whenever a setting is ported, removed or found unwired.

## `config/webapp/app-settings.json`

Served to the browser by `app_ui()` in `crates/modules/webapp/src/configuration.rs`
through `GET /api/v3/auth/ui-config`.

| Setting | Status | Where it lives / who reads it | Notes |
| --- | --- | --- | --- |
| `ui.chat_panel` (width, unit) | Moved | `config/web/chat/chat-shell.json` → `common.column.width` + `unit` (45 %), read by `chatStartWidth()` in `web/shell/shell.js` | Old section, descriptor `app_ui.chat_panel.width` and server projection removed. 0 hides the chat at boot; start width is clamped like a divider drag. |
| `ui.mobile_mode.full_height` | Removed | — | Not part of the redesigned app. Section, descriptor and server projection removed. |
| `ui.pull_to_refresh.start_zone_px` | Ported (2026-12-07) | `boot()` in `web/shell/shell.js` fetches ui-config and passes it to `installPullToRefresh()` (`web/components/refresh/refresh.js`) | Was unwired: the gesture always used its built-in 40 px. Adopted on page load. |
| `feedback.enabled` | Ported | `web/shell/account-panel.js` (`refresh()`), from ui-config | Verified by reading code. |
| `feedback.per_account_per_hour`, `per_installation_per_day`, `relay_url` | Ported (server only) | `crates/modules/webapp/src/feedback.rs` (`settings()`, `try_charge()`) | Never sent to the browser. |
| `development.live_ui_editing` | Needs review | `live_root()` in `configuration.rs` | Its `_instructions` still name `/code/ui`; check what it serves now that `ui/` is retired. |

## Other `config/` files

Not yet audited. Add a section per file as it is checked (for example
`config/web/chat/*.json`, `config/web/styles.json`, `config/ui/vibrate.json`).

## Follow-ups

- `crates/modules/inference/eval/eval-set.jsonl` and `heldout-set.jsonl` still
  expect `app_ui.chat_panel.width` and `app_ui.mobile_mode.full_height`. Retarget the
  chat-width cases to a chat-shell width descriptor (none exists yet in
  `config/web/chat-ui.settings.json`) and drop the full-height cases.
- `web/pages/sessions/sessions.css` (near line 1275) comment mentions
  "app-settings mobile_mode"; confirm what sets `body.mobile-mode` and fix the comment.
- `web/shell/shell.css` and `web/shared-assets/shell/layout.css` fall back to 380 px
  and `web/shared-assets/shell/app.css` to 45 % for `--chat-panel-width`; unify once
  the column is the only source.
