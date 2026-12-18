---
status: done
summary: Archived, done. A refused finish summary and an oversized review result.
---

# `build_work` finish and review: a refused release and a 19 KB review dump

## 1. `finish` offers `summary`, then refuses it long and ignores it anyway

- **Status:** done (task `bw-review-digest`, 2026-12-11): `finish` refuses `summary`
  with the working call shape (the hint no longer says it is ignored).
- **Category:** guidance gap, workflow friction
- **Symptom:** `finish` with a 260-character `summary` was refused:
  `build_work: argument 'summary' is longer than 200. … finish takes broker_id
  and expected_inputs_sha256 from a fresh review, and ignores summary: the begin
  summary is the release note.` So the tool advertises `summary`, rejects over
  200 characters, and then ignores it. One call that would have released a
  docs-only task cost a retry and a review round trip.
- **Evidence:** refused result on 2026-12-11 (task `improvement-specs-r1-r2`):
  `status: rejected`, `error_kind: invalid_arguments`, text above.
- **Code locations:** the `build_work` schema for `finish` and the broker rules
  that map `summary` to the begin summary; the refusal hint in that adapter.
- **Proposed fix:** drop `summary` from `finish`'s accepted arguments (the begin
  summary stays the release note), or honour it as the release note. If it stays
  accepted, mark it "ignored by finish" in the argument hint so the model does
  not write the release note twice.
- **Acceptance:** `finish` with no `summary` succeeds; a `summary` is either
  rejected with a hint naming the working call shape or used; a test covers the
  accepted argument set for `finish`.
- **Release lane:** code (broker tool adapter, Rust).
- **Pitfalls:** keep the release-note requirement on `begin` untouched.

## 2. `review` returns the whole diff in one 19 KB result

- **Status:** done (task `bw-review-digest`, 2026-12-11): `review` leads with
  `expected_inputs_sha256`, `files` counts and `paths`, then at most 80 diff lines per
  file and 6000 bytes in all.
- **Category:** workflow friction, token economy
- **Symptom:** `review` on a docs-only task returned 19439 bytes, truncated in
  chat, with `expected_inputs_sha256` (which `finish` requires) outside the
  visible preview. The agent had to choose between paging the activity log and
  guessing the digest, so the release stalled.
- **Evidence:** `review` result `call_e85f98386bd24bd692708bd5`
  (`full_output_bytes: 19439`, `context_truncated: true`).
- **Code locations:** the `review` result builder in the broker tool adapter and
  the diff rendering it embeds.
- **Proposed fix:** put `expected_inputs_sha256`, `paths` and per-file
  added/removed counts first, then a bounded diff (first N lines per file) with
  `diff_truncated` and the same digest. The digest must survive truncation
  because `finish` requires it.
- **Acceptance:** a `review` of a task with two new docs returns under 8 KB with
  the digest and per-file counts intact; a test asserts the digest is present
  when the diff is cut.
- **Release lane:** code (broker tool adapter, Rust).
- **Pitfalls:** do not hide the diff entirely; reviewers still need content.

Back to the [improvements list](../README.md).
