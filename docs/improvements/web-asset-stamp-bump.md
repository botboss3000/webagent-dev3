---
status: open
summary: Legacy backlog. Bumping one ?v= stamp fails; the stamp must move everywhere at once.
---

# Web asset release stamp bump

## 1. Bumping one asset's `?v=` stamp fails the build

**Status:** open

**Category:** workflow friction, guidance gap

**Symptom:** To force browsers to reload one changed stylesheet, an agent bumps
only that file's `?v=` stamp in `web/index.html`. The `ui_test` check then fails.

**Evidence:** Session 291f8b49 (pinned-ring fix, 2026-12-13). Broker job
`60c20ffc` failed with `bump index.html and version.js together` in
`web/shell/index-assets.test.mjs` ("the release stamp is the same on every
asset and matches version.js"). The agent then had to read the whole
`index.html`, search for the old stamp (two refused searches: `file_glob` with
`broker_id`, and brace globs), and rewrite about 60 lines plus
`web/shell/version.js` in a 7-pair `file_edit`. The fix needed more than 15 tool
calls for a one-line intent. It was released as job `db37a6bd`.

**Root cause:** All `/web/` URLs in `index.html` (vendor excluded) share one
release stamp that must equal `WEB_ASSET_VERSION` in `web/shell/version.js`.
That rule is stated only in a comment in `version.js` and in the test. No guidance
mentions it, and no tool bumps the stamp everywhere at once. `web/embed/embed.html` has no
stamps and is not covered by the test.

**Code locations:** `web/index.html` (every `?v=`), `web/shell/version.js`,
`web/shell/index-assets.test.mjs` near line 59, `web/embed/embed.html`.

**Proposed fix:** Add a "Cache stamps" line to the `ui_design` or
`live_plugin_publication` skill: "To force a reload, bump the single release
stamp: every `?v=` in `web/index.html` and `WEB_ASSET_VERSION` together." Better:
have the broker set the stamp itself at release time, for example from the release
id, so agents never edit it. Alternative: a `build_work` action that bumps the
stamp. Also decide whether `embed.html` should carry the same stamp and be
covered by the test.

**Acceptance:** An agent can force a reload with one call or none.
`index-assets.test.mjs` still passes.

**Release lane:** Guidance only for the skill line (live file). Broker or
`build_work` changes go in a normal code release with a `tests/test_*.py` case.

**Pitfalls:** Vendor URLs carry no stamp and must stay unstamped. Keep the
stamp in `embed.html` consistent with whatever is chosen for `index.html`.
