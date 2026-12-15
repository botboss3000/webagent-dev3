---
id: issue_read
title: Read and calibrate the shared issue tracker
when_to_use: Search the tracker, read one entry with its occurrences, comments and relations, or read the suggestion-threshold calibration.
default_mode: on_request
owner_tier: [administrator]
minimum_access: administrator
keywords: issue, tracker, search, calibration, relations
---

# issue_read: read the shared issue tracker

- `search` filters by `query` (title, body or detail words), `feature`, `kind`, `status`
  (`open`, `in_progress`, `deferred`, `unverified`, `resolved`, `wontfix`, `duplicate`,
  `all`) and `limit`. Search before resolving: related rows must be resolved together.
- `get` (`entry`) returns the row with its occurrences, comments and relations. A link's
  `direction` says whether the row filed it (`to`) or received it (`from`); `score` is
  the word overlap that created a suggestion, `1.0` an exact error signature.
- `calibration` returns each feature's links grouped by kind with counts and average
  scores beside the `match_score`, so you can see whether confirmed (`same`) and
  dismissed suggestions separate cleanly. Change the threshold from that evidence,
  never per row.
