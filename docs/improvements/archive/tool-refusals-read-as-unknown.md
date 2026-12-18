---
status: done
summary: Archived, done. Tool refusals read as may or may not have taken effect.
---

# Tool refusals read as "may or may not have taken effect"

## 1. `improvement_write` argument mistakes become `outcome_unknown`

- **Status:** done (task `refusals-not-unknown`, 2026-12-11). `improvement_write` returns an
  argument or rule refusal as `{"status":"rejected","no_effect":true,"error_kind":
  "invalid_arguments","output":<reason>}`. The same applies to every native tool through the
  native dispatcher (`argument_refusal` in `crates/modules/engine/host/native.rs`): an error
  whose message starts with `invalid_arguments:` or `missing_argument:` (83 such refusals in
  Git hosts and Browser Control's `request_site`/`save_site`) is reported as a certain no-change
  with its reason. `retry_guard::record` already ignores such results, so the corrected call
  runs. Other native errors still read as an unknown outcome.
- **Category:** bug, workflow friction
- **Symptom:** in test chats on 2026-12-10 and 12-11 the agent's `improvement_write` calls
  often came back "The tool failed before confirming its result; it may or may not have
  taken effect", and a corrected or repeated call was then held as `possible_duplicate`,
  about 3 to 4 times per chat.
- **Cause:** `rules::write` in `crates/modules/improvement_reports/src/lib.rs` (~569-611)
  refuses ordinary argument mistakes with `bail!` (an unknown report id, neither draft nor
  settle, a draft under 10 characters, `settle` without a 10-character note, `proposed` or
  `duplicate` without a `docs/improvements/…md` path). The adapter
  `abilities/Core/improvement_reports/tools/improvement_write/improvement_write.rs` passes the
  error up with `?` before anything is saved. The engine turns every `Err` from a write tool
  into `outcome_unknown` (`engine/src/tools/retry_guard.rs` ~353, returned at
  `runtime/run.rs` ~3089 and `runtime/batch.rs` ~809), drops the real message, and records
  the call as uncertain, so the identical retry is held (`retry_guard.rs` ~186).
- **Not proven:** which validation message fired in each live failure; the run records
  holding the tool results were not read.
- **Proposed fix:** in the adapter, return a `rules::write` or argument error as a certain
  no-change result: `{"status":"rejected","no_effect":true,"error_kind":"invalid_arguments",
  "output":<message>}`. `retry_guard::record` already ignores `no_effect` and `rejected`
  results, so the agent sees what was wrong and the corrected call runs. Other write tools
  that `bail!` on bad arguments have the same shape and should be checked the same way.
- **Release lane:** code (ability adapter, Rust).

Back to the [improvements list](../README.md).

## Completion

Completed 2026-12-11 in b0fa652: argument refusals of native tools are reported as rejected with the reason; verified live in test chat 1fa37026.
