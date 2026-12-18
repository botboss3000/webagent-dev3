---
status: proposed
summary: Legacy backlog. An unfiltered check test times out before any test runs.
---

# An unfiltered check test times out before any test runs

Status: proposed · Lane: broker (Python) · Found: 2026-12-12 session f756e50f

## Symptom

`build_work check check=test` with no `test_filter` on task `open-mode-server-access`
(job cbc519c1, inputs 3cf22af4…) failed with "fixed build task timeout after 255s; stage
checking_source; no test reported yet". The notice then advised rerunning "the test you did not
touch" alone, but no test had run. A full release build of the same task runs the whole suite
without this limit, so the only way to check every test before `finish` is the release itself.

Related: `test_filter` matches test names only, so a filter such as `shared_default` missed the
tests whose bodies changed (job 07c75683 ran one unrelated test). Together these left no cheap way
to run the tests a change actually broke.

## Proposed fix

1. Give an unfiltered `check test` the release build's test time limit, or refuse it up front
   with a hint naming filters built from the changed files' test modules.
2. When a timeout comes before any test, say so and name the next step (a filtered check or
   `finish`), not "rerun the test alone".
3. Optional: accept several `test_filter` values in one check.

## Acceptance

- Broker test: an unfiltered check either completes under the release limit or is refused
  with the filter hint; a pre-test timeout notice names a working next call.

Back to the [index](../index.md).
