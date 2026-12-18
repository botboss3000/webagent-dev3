---
status: open
summary: Legacy backlog. Playwright selectors in browser_input; task_list_write after restart; 142 KB build status; stale test sign-in.
---

# Session f756e50f tool friction

Found during the open-registration visitor work (session "Open Registration Login Bypass",
2026-12). Code locations are unverified pointers: search for the quoted text first.

## 1. browser_input: Playwright-only selectors fail as a backend error

- **Status:** open
- **Category:** workflow friction, diagnosability
- **Symptom:** a `browser_input` `type` step with a selector using `:visible` failed with
  "Private browser backend failed (InvalidElementStateException); credentials were not returned".
- **Evidence:** report r25 in this session.
- **Root cause:** the private browser is WebDriver-based; `:visible` is a Playwright pseudo-class
  that CSS engines reject, and the failure surfaces as a generic backend error.
- **Code locations:** the browser_input selector handling (search "InvalidElementStateException"
  and "Private browser backend failed").
- **Proposed fix:** validate selectors before dispatch (`document.querySelector` in a try) and
  refuse Playwright-only syntax (`:visible`, `:has-text(`, `>>`) with a hint naming the CSS
  alternative and `browser_read` `measure` to find the target.
- **Acceptance:** a `:visible` selector is refused with that hint and no backend call.
- **Release lane:** Rust build plus test. **Pitfalls:** `:has()` is valid CSS; do not refuse it.

## 2. task_list_write: outcome_unknown after an app restart

- **Status:** open
- **Category:** workflow friction
- **Symptom:** a `task_list_write` interrupted by an app restart returned `outcome_unknown`; the
  only way to know whether it applied was to read the list and compare.
- **Evidence:** report r26.
- **Proposed fix:** accept an optional request id, store it with the revision, and on a repeat
  return the applied revision instead of applying twice; the `outcome_unknown` text should name
  `task_list_read {compare_to}` as the check.
- **Acceptance:** a test replays the same request id after a simulated restart and gets the
  original revision without a duplicate change.
- **Release lane:** Rust build plus test.

## 3. build_work status returns a 142 KB record

- **Status:** open
- **Category:** token cost
- **Symptom:** `build_work status` without `detail` returned 142,531 bytes and was cut.
- **Evidence:** report r28.
- **Proposed fix:** without `detail`, return status, deployed flag, `failure_line`, failing test
  names and the next step; keep the full record behind `detail`.
- **Acceptance:** the default status result stays under 4 KB for a failed release.
- **Release lane:** broker Python (`tests/test_*.py`). See also the issues tracker: the broker entries (starting #21, feature `broker`) now cover the retired spec docs.

## 4. browser_read refuses after a stale test sign-in

- **Status:** open
- **Category:** workflow friction
- **Symptom:** `navigate` was refused: "The test sign-in (anonymous) belongs to another run, so
  the browser was not opened; call test_login again in this turn before using the app".
- **Evidence:** report r29.
- **Proposed fix:** on the next navigate, end a stale test sign-in automatically and return to
  the admin's own sign-in, reporting that it did so; keep the refusal only when the run asks for
  a tier explicitly.
- **Acceptance:** a navigate after a previous run's test_login opens the page signed in as the
  admin, with a note in the result.
- **Release lane:** Rust build plus test.

Back to the [improvements index](README.md).
