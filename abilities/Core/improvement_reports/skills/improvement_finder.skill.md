---
id: improvement_finder
title: Finding and recording app improvements
when_to_use: Use whenever WebAgent work hits friction (record it then), and after completing work, to find what should be improved (errors, failing or flaky tests, build warnings, tool refusals, guidance gaps, workflow friction, other ideas) and record each as a handoff spec.
default_mode: on_request
examples: review the work just done for improvements; record follow-ups for another session; audit tool failures and guidance gaps
keywords: improvement, audit, follow-up, handoff, spec, friction, flaky, warnings, guidance gap
minimum_access: registered
---

# Finding and recording app improvements

From the work you completed, find real, evidenced improvements and write each
as a spec in `docs/improvements/`. Its `README.md` defines the layout, the spec
template and how topics are closed and archived; read it first and extend an
existing topic instead of duplicating one. Recording is not fixing: fix only
what the user picks.

## As you go

Do not save issues for the end. When a step is refused, retried, worked around
or answered wrongly, tell the user in one line in your next message (what
happened and the improvement), then write or extend the spec in its own broker
work (docs only, so it ships in the live-file lane) and return to the user's
task. When the app opened a report for it (Improvement Reports), draft it with
`improvement_write` right away and settle it with the spec's path once written.
At the end of the work, list every spec you added or extended.

## Where to look

Things that actually happened, newest first: refused, failed, retried or
worked-around steps; build and release failures (separate fixture failures
from product ones); warnings, especially noise that hid a real error; tool
refusals and hints that did not name the working next call; guidance you had
to guess at or that contradicted behaviour; flaky tests; and other ideas
(performance, security, duplication, dead code) only with a concrete pointer.

## Writing a spec

Write for a session with none of your context: exact error text and job or
commit IDs, files and functions ("near line N"), what is verified versus
assumed, the release lane and the checks that prove the fix, and decisions the
user already made. Security and data-loss items rank first; then cost per
occurrence times frequency.

Finish with one line per item by category and your recommended order.
