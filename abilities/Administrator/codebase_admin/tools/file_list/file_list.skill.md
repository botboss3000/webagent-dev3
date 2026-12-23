# file_list

## Usage

- List a directory by absolute container path or relative live-checkout path; with pattern (e.g. *composer*), list matching file paths under it recursively.
- Source writes use isolated broker work automatically.
- Files are read from the source checkout (/code) and this session's workspace; other container paths, including runtime data, are refused.
- Reads without a selector inspect published/container files; pass a returned broker_id for private-source reads.
- Optional broker_id selects current, new or returned work.
- Explicit runtime/workspace paths retain their owning tools.
- Never deploys.
- `"root": "sandbox"` works in this conversation's sandbox folder instead (scratch files, not app source): paths are relative to it and it takes path only (omit it for the sandbox root); source fields such as broker_id are refused there. The Sandbox ability's limits apply and the agent must be allowed `sandbox_file`. Without root, paths mean app source as above.

file_list pages use offset from 0 and limit a whole number at most 100.

`pattern` works on published source and on a broker draft (`broker_id`); it is refused with
`"root": "sandbox"` (list that folder by `path` and page it). It is a glob matched against the
whole file name, so tool definitions are found with `*.tool.json`, not `tool.json`; `{a,b}`
braces are expanded, one pattern per alternative: name several files in one call with
`{login.rs,session*.rs}` (at most 64 patterns and 1000 characters in all).

With `pattern` (for example `*composer*` or `*.test.mjs`), file_list returns the file
paths under `path` that match, recursively, without reading them: use it to find
files by name. Without `pattern` it pages one directory. Search file contents with
file_search. A pattern applies to live-checkout and container paths and to a
broker draft (`broker_id`).

Paths are source-relative (src/example.rs). Writes without task_id create or reuse an isolated task and return its ID; reuse it. Writes need a stable request_id and the latest expected_inputs_sha256; reread after a stale-input error. No task write may modify data/. Pass the task ID to read or search the private draft; reads without it see published source.
