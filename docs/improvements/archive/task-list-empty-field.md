---
status: done
summary: Archived, done. task_list_write refused a section patch over an empty optional field.
---

# `task_list_write` refuses a section patch over an empty optional field

## 1. `"summary": ""` rejects the whole step update

- **Status:** done 2026-12-11 (broker task `tl-empty-summary`): the rules treat an empty
  summary as omitted, the schema no longer refuses it, and a short non-empty one is
  refused with "omit `summary` to leave it unchanged". The check is the shared schema
  validator plus `crates/modules/chat/src/task_list.rs` `apply`, not a `task_progress` crate.
- **Category:** workflow friction
- **Symptom:** a section update that changed the notes and finished a step
  also carried `"summary": ""` in the section object. The whole call was
  refused with `task_list_write: argument 'section.summary' is shorter than
  20` and nothing was written; the same call without `summary` succeeded.
- **Evidence:** refused result `call_ed4f5b479ddd4be38782cf9c`
  (`error_kind: invalid_arguments`) and the accepted retry
  `call_aec5071b1e1c411783ac938e` (`revision: 2`) for the same content minus
  `summary`. The refusal text names the field but not the working fix
  ("omit `summary`, or write at least 20 characters").
- **Root cause:** the section patch treats a present-but-empty optional string
  as a value, and the minimum-length check fires on it. Rules at
  `crates/modules/task_progress/src/lib.rs` (section summary validation).
- **Code locations:** the `task_list_write` argument rules for `section.summary`
  (and the same shape for `notes`, `title`); the refusal hint generation in the
  tool adapter.
- **Proposed fix:** treat an empty optional string on a patch as omitted (the
  common JSON-patch reading), so `"summary": ""` means "leave the summary
  alone"; keep the 20-character minimum for a non-empty summary. In the same
  change, make the refusal name the working next call: "omit `summary`, or
  give at least 20 characters".
- **Acceptance:** a section update carrying `"summary": ""` applies the step
  changes and leaves the summary unchanged; a test in
  `src/runtime_tests/` (task progress group) covers it; a genuinely short
  non-empty summary is still refused with the actionable text.
- **Release lane:** code (rules crate plus its tool adapter).
- **Pitfalls:** do not weaken the minimum for real summaries or for `notes`
  with content; a section created with an empty summary must still take the
  default (no summary).

Back to the [improvements list](../README.md).
