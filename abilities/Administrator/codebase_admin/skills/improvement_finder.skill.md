---
id: improvement_finder
title: Finding and recording app improvements
when_to_use: Use when asked to find what to improve in WebAgent (errors, failing or flaky tests, build warnings, tool refusals, guidance gaps, workflow friction, other ideas), or to hand off follow-ups to another session as specs.
default_mode: on_request
examples: find areas to improve the app; what went wrong this session that we should fix; write up these follow-ups for another session; audit tool failures and guidance gaps
keywords: improvement, audit, follow-up, handoff, spec, friction, flaky, warnings, guidance gap
minimum_access: registered
---

# Finding and recording app improvements

Find real, evidenced improvements and record each as a handoff spec under
`docs/improvements/`. Finding and recording never authorises fixing: propose,
then fix only what the user picks.

## Where to look (evidence first)

Work from things that actually happened, newest first. Batch the reads.

1. **This session's friction.** Re-read the task list and its blocked or
   cancelled steps, and `search_this_session` for "refused", "failed",
   "stale", "workaround", "retry", "operator". A step repeated or worked around
   more than once is a workflow item.
2. **Build and release failures.** `build_work status` with recent job IDs:
   `failure_line`, `failing_tests`, reason. Separate fixture failures (timing,
   stale stubs) from product failures. A release that failed for a reason
   unrelated to its change is a test or tooling item.
3. **Warnings.** `check=clippy` / `check=crate` logs on touched files; the
   "N warnings emitted" count. Noise that hid a real error is worth a spec.
4. **Tool refusals and unclear errors.** A refusal whose text did not name the
   working next call, or a `hints` entry that pointed the wrong way, is a
   guidance item (fix in the tool's `tool.json` hints or skill; see the
   codebase_admin "Where tool guidance goes" order).
5. **Guidance gaps.** Places you had to guess, or guidance that contradicted
   observed behaviour. Compare with `docs/tool-guidance-roadmap.md`.
6. **Flaky tests.** Tests that failed then passed on rerun with no change.
7. **Other ideas.** Performance, security hardening, duplicate code, dead
   modules. Only with a concrete pointer (file, function, measurement).

Check `docs/improvements/README.md` first so you extend an existing spec rather
than duplicating it.

## Classify and rank

Category: tool failure, build failure, test, workflow inefficiency, code
quality, guidance, security, performance, feature. Rank by
(cost per occurrence × how often) and risk: an item that can fail a good
release or needs an operator round trip outranks noise. Security and data-loss
items go first regardless.

## Write the spec

Group related items in one topic folder `docs/improvements/<topic>/` (one
`README.md` holding several numbered specs when they share code; `spec.md`
for a single item). Use the template headings from
`docs/improvements/README.md`: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

Write for a session with none of your context:
- quote exact refusal or error text and job, release or commit IDs;
- name files and functions, and say "near line N" (lines drift);
- state what is verified and what is assumed; list unknowns as questions;
- give the release lane (app `finish`, broker install plus operator publish,
  live file) and the checks that prove the fix;
- record decisions the user already made, including rejected options.

Add the topic to the table in `docs/improvements/README.md` and keep the
`docs/index.md` row's last-updated current, in the same patch.

## Closing items

When a spec's fix is released, set its Status to `done (<job or commit>)`.
Delete the topic folder when every spec is done.

## Report

List what you found by category with one line each, the specs written, and
your recommended order. Ask which to take up.
