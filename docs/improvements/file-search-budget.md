# file_search stops at its budget and reads like "no matches"

## 1. Partial searches of `abilities/` and the whole checkout

- **Status:** done (task `agent-tools-batch-a`, 2026-12-11). Root cause: any file over 1 MiB
  set the "stopped at its budget" flag, so `abilities/` (one 4.1 MB MCP binary) always read as
  cut short though every file was searched; the checkout also held a 98.6 MB
  `plugins/diagnostics/logs.db` and was near the 32 MiB byte budget. Now a folder search skips
  binaries (a NUL byte in the first 8 KB) and files over 1 MiB without stopping and names them
  under "Not searched"; budgets are 48 MiB and 5 s; a cut-short result starts with "Search
  incomplete" and never with "No matches".
- **Category:** workflow friction, correctness risk
- **Symptom:** A literal or regex `file_search` over `abilities/` or the whole checkout stops
  at its time or size budget and returns `No matches in the part scanned` with
  `truncated: true`. The wording looks like a negative result even though part of the tree
  was never searched, so a rename or audit can miss references.
- **Evidence (2026-12-07, session "Mobile Swipe Navigation and URLs"):**
  - `file_search {"query":"taskprogress","path":"abilities"}`: "No matches in the part
    scanned: the search stopped at its time or size budget before covering abilities."
  - `file_search {"query":"fn close_finished|turn_end_reminder|...","regex":true}` (no path):
    same message, scope `.`; the target was found later in `crates/modules/chat/src/task_list.rs`.
  - The same query over `docs` and `crates` finished, so `abilities/` alone exceeds the budget.
- **Unknowns:** which part of `abilities/` is slow (large bundled assets, vendored packages,
  binary files?); the budget values and where they are set; whether `find` (ranked lookup)
  uses an index that a literal search could reuse.
- **Root cause (assumed):** the literal/regex search scans files without an index or
  exclusions, and its budget is smaller than `abilities/` needs.
- **Proposed fix:**
  1. Report which top-level folders were and were not covered in a truncated result, and
     reword it to "Search incomplete: not searched: <folders>". Never say "No matches" when
     truncated.
  2. Skip binary and generated files, and raise or scale the budget so `abilities/` completes.
  Alternative: serve literal search from the index `find` already keeps.
- **Acceptance:** `file_search {"query":"taskprogress","path":"abilities"}` completes, or its
  truncated result names the unsearched folders; a test asserts a truncated result never
  contains "No matches".
- **Release lane:** code (worker file search, `crates/modules/worker/src/files/`), plus the
  `file_search` tool skill text.
- **Pitfalls:** keep the budget bounded (shared server capacity, `docs/capacity.md`); do not
  follow symlinks out of the checkout.

Back to the [improvement specs](README.md).
