---
id: docs_audit
title: Docs audit and document writing
when_to_use: Judging whether a covering docs page needed an edit after a release, and writing or reviewing such an edit.
default_mode: on_request
examples: did this release change the docs; is this doc edit necessary; check the where-the-code pointers
keywords: docs, documentation, style, pointers, reviewer
---

# Docs audit and document writing

A docs page explains a feature to the person who must run, operate or change it. It is
not a changelog, a code tour or a copy of the source.

## The style rule

A docs page says:

- what the feature does, in the words a user or operator would use;
- why it works that way;
- its limits (what it does not do, what it refuses, what it depends on);
- where the code lives, as a file path and function names in a "Where the code is" section.

A docs page never says:

- line numbers, or anything that breaks when a line moves;
- pasted code, JSON or SQL, beyond a short example a reader needs to use the feature;
- history: which release added what, which task changed it, "we used to", "now";
- rules the code already states in a comment or in a test name.

## Good example

> **Shadow controls.** Path rules, permission detectors, the coverage gate and the diff-size
> limit run beside the auditor and never block a release. Each control records whether it
> agreed with the auditor's verdict, so the tracker can show how often a rule would have
> caught what the auditor caught. The controls are evaluated by `evaluate_shadow_controls`
> and stored by `record_shadow` in `build-service/audit.py`.

It says what the feature does, why it is in shadow mode, its limit (it never gates), and
where the code is.

## Noisy example

> In phase 7 we added `SHADOW_DIFF_LIMIT = 400` on line 812 of audit.py. The old version
> used 300 and was changed in task audit-shadow-2 because the team wanted larger diffs. The
> function is:
> ```python
> def evaluate_shadow_controls(paths, change): ...
> ```

It carries history, a line number, a constant value that will go stale, and pasted code.
Remove all four and keep the description.

## Where the code is

Every docs page that describes behaviour ends with this section:

```
## Where the code is

- `build-service/audit.py`: `AuditStore.record_verdict`, `deploy_gate`
- `abilities/Administrator/postbuild_audit/runner.py`: `respond`
```

One bullet per file. Name the file path exactly as it is in the repository, then the
functions or classes in backticks. No line numbers, no ranges, no prose inside the bullet.

## Deciding on a docs change after a release

Given the page, the release's covered paths and the page's current text:

1. Decide `unchanged` when the page still describes the code and the limits. Give the reason.
2. Decide `update` only when the page is wrong or missing a limit a reader needs. The edit
   must be **necessary** (a reader would act wrongly without it) and **plain** (it keeps the
   style rule above). If either is false, decide `unchanged` and say why.
3. File a follow-up for each "Where the code is" pointer that names a file or function that
   no longer exists. A follow-up names the pointer and the file that moved. Do not edit the
   pointer yourself when you cannot find its replacement.
4. Never edit `docs/index.md` (generated at release) and never add line numbers, history or
   pasted code to fix a page.

Give the decision with `docs_audit_verdict`. The tool only checks the decision's shape and
returns it: nothing stores it or files its `follow_ups`, so the decision stays in this chat.
File the follow-up issue yourself with `issue_write` (Issue Reporting) when this agent has
it; otherwise list the follow-ups in your reply. You never change source, tests or prompts.

This ability gives no write tools. A daily run that asks you to fix docs also needs the
Codebase Admin file tools, the Host Admin `build_work` tool and Issue Reporting; if this
agent lacks any of them, say which and stop instead of trying.
