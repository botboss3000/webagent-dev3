---
status: done
summary: Archived, done. file_read returns short documents whole, above the result budget.
---

# `file_read` returns short documents whole, above the result budget

## 1. A 8.6 KB doc comes back in one result

- **Status:** done 2026-12-11 (broker task `fr-default-page`): a read without `limit` stops at `DEFAULT_PAGE_BYTES` (6000) in `crates/modules/worker/src/files/mod.rs`, sets `next_offset` and a hint; an explicit `limit` keeps the 16000-byte page. A first line between 6000 and 16000 bytes is returned whole, not cut. Test `default_page_stops_at_its_byte_budget`.
- **Category:** workflow friction, token economy
- **Symptom:** reading `docs/improvements/README.md` (8692 bytes, 75 lines)
  with no `limit` returned the whole file (8983 bytes of result), which the
  app counted as a big result and opened a friction report for. Nothing was
  truncated: `truncated: false`, `limit: 2000` (lines). The default line page
  is far larger than the ~8 KB result budget, so any doc under 2000 lines
  arrives whole and lands over budget.
- **Evidence:** `file_read` result `call_63037e431f96478fac462afe`
  (`full_bytes: 8692`, `returned_bytes: 8692`, `limit: 2000`,
  `next_offset: null`); the follow-up read of
  `tool-refusals-read-as-unknown.md` with `limit: 80` returned 2020 bytes and
  stayed under budget.
- **Root cause (probable):** the default page is expressed in lines only
  (2000), with no byte ceiling, so a file under 2000 lines is never paged.
- **Unknowns:** whether the 8192-byte flag is the intended threshold; how many
  agent-initiated `file_read` calls exceed it per session (the improvement
  reports list would answer this).
- **Code locations:** the `file_read` adapter under
  `abilities/Core/*/tools/file_read/` and its page defaults; the big-result
  report threshold in the improvement reports ability.
- **Proposed fix:** cap the default page by bytes as well as lines (for
  example ~6 KB or ~120 lines, whichever comes first) and return
  `next_offset` with a one-line hint to continue. An explicit larger `limit`
  still works. Alternative: keep the page and drop the big-result flag for
  reads the agent asked for at a default size — but that hides the cost
  instead of bounding it.
- **Acceptance:** a first `file_read` of `docs/improvements/README.md` returns
  under 8192 bytes with `next_offset` set, and paging to the end shows the
  whole file; a test in the file tool's module covers a file just over the
  byte cap.
- **Release lane:** code (ability adapter, Rust) or the file tool's own crate,
  whichever owns the page defaults.
- **Pitfalls:** do not split inside a line; keep `full_bytes` in every page so
  the agent knows the size; a `limit` the caller sets must not be silently
  reduced.

Back to the [improvements list](../README.md).
