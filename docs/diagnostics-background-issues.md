---
status: current
summary: Diagnostics settings and package lifecycle, and why browser background-issue reports were removed (script-error reports replaced them).
covers: src/plugin_packages/diagnostics/config.rs
---

# Diagnostics settings, and the retired background-issue reports

## Retired: browser background-issue reports

The browser tracker for failed background requests went with the old pages on 11-29, and nothing sent
reports after that. Its two routes (`/api/v3/diagnostics/background/config` and `/events`), the
`app_background` archive category and its settings were removed (issue #463); old rows expire with
the archive. Script errors in a
signed-in page are reported instead, to `POST /api/v3/diagnostics/script-errors`: see
[issue-reporting.md](issue-reporting.md).

A settings file may still hold a `background_issues` section. It is accepted and changes
nothing.

## Settings and package lifecycle

Settings live in `src/plugin_packages/diagnostics/diagnostics.json` in the checkout (`Config::LIVE`, a
live file: a broken edit keeps the last good settings). The app and the installed diagnostics server
both read it; the loop asks the server through the UID-checked socket, so both Rust schemas must agree.
Host settings refresh every five seconds. Without readable settings capture is off.
`logs.db` lives in `/state/diagnostics/` (`bridge::data_folder()`).

`/enabled` is the master capture switch. `V3_DIAGNOSTICS_ENABLED=false` disables host capture.

`bridge::folder()` normally resolves `/code/plugins/diagnostics`, where the installed executable is;
`V3_PLUGIN_TEST_ROOT` is an isolated-test override. The API supervisor checks that executable every two
seconds. A new image does not replace an already installed one: install the exact tested artifact
explicitly, retain rollback material and verify the running child identity.
Probe child PID/executable files as the actual application UID; container root may lack DAC capabilities.
