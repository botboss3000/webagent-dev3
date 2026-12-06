# Improvement specs

Handoff specs for known improvements that have no release yet, written so a
fresh session can pick one up without the conversation that found it. Agents
with the `codebase_admin` skill `improvement_finder` add them here.

## Layout

One file per topic: `docs/improvements/<topic>.md`. A topic file holds one
item or several related ones (numbered, when they share code); split unrelated
items into their own topic files. Extend an existing topic rather than
duplicating it.

## Spec template

Every item uses these headings: Status, Category, Symptom, Evidence, Root cause
(or Unknowns), Code locations, Proposed fix (with alternatives), Acceptance,
Release lane, Pitfalls.

## Picking up a spec

1. Re-verify the Evidence against current source: line numbers drift.
2. Follow Proposed fix and Acceptance; release by the Release lane.

## Closing a topic

1. When an item's fix is released, set its **Status** to
   `done (<job id or commit>)` and update the table below in the same patch.
2. Once every item in a topic is done, move the file to `archive/<topic>.md`,
   add completion notes (dates, jobs, commits), drop its table row and add an
   Archive line. Leave nothing else behind: no old file and no empty folder (Git
   does not track empty folders, so `rmdir` one in the live checkout if it
   remains after the release).

## Topics

| Topic | Items | Category | Status |
| --- | --- | --- | --- |
| [compiler-warnings](compiler-warnings.md) | 171 remaining warning lines (unused imports and variables, dead fields, deprecated atomics) | code quality | open |
| [flaky-press-browser-test](flaky-press-browser-test.md) | `press.browser.test.mjs` intermittent failure | tests | open (diagnostic shipped) |
| [deferred-features](deferred-features.md) | Per-tool `tool.json` publish hints; unused web module finder | feature | deferred |
| [broker-release-reporting](broker-release-reporting.md) | Commit missing from release notice; failing test missing from check notice; no check against live source; reused results unlabelled; test selection undocumented | workflow friction | open |
| [agent-tool-gaps](agent-tool-gaps.md) | `request_credential` refuses `_action`; `publish_main_message` publishes the wrong draft; no browser for UI diagnosis; live-file guidance names `checkout_edit` | tools | open |

## Archive

- [broker-workflow](archive/broker-workflow.md): 6 broker gaps, all done 2026-12-06.
- [build-warnings](archive/build-warnings.md): authority, storage and 112 `Json` sites, done 2026-12-06.

Back to the [documentation index](../index.md).
