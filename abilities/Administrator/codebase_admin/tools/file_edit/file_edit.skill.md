# file_edit

## Usage

- Replace exact text spans in an existing container or live-checkout file; policy-gated.
- Source writes need open broker work: start new work with build_edit action=begin (label and summary), then edit; later edits continue it. A source write with no open work is refused. A Cargo.toml edit that adds a crate not already pinned in Cargo.lock is refused at edit time, since in-app tasks cannot refresh dependencies; use a crate already in Cargo.lock.
- Files are read from the source checkout (/code) and this session's workspace; other container paths, including runtime data, are refused.
- Reads without a selector inspect published/container files; pass a returned broker_id for private-source reads.
- Optional broker_id selects current, new or returned work.
- Explicit runtime/workspace paths retain their owning tools.
- Never deploys.
- Not sure of the exact lines, or old_text missed once: call with only `path` and `locate` first, then edit the returned lines with `start_line`, `end_line` and `expected_sha256`. call `file_edit` with `path` and `locate` (a sentence naming the code) and nothing else. It runs as a focused `file_read` (no approval, nothing changed) and returns only the matching lines, `scout.kept_lines` and the file's `sha256`. Then edit those lines with `start_line`, `end_line`, `new_text` and `expected_sha256` set to that `sha256`. `locate` together with edit fields is refused.
- `"root": "sandbox"` works in this conversation's sandbox folder instead (scratch files, not app source): paths are relative to it and it takes path with old_text/new_text or edits; source fields such as broker_id are refused there. The Sandbox ability's limits apply and the agent must be allowed `sandbox_file`. Without root, paths mean app source as above.

file_edit replaces old_text with new_text; old_text must match the file exactly once and may span many lines.

## Choosing how to select the text

- **old_text** (default): copy the text exactly as file_read shows it. Do not escape it again: a line that shows `\"` is sent as `\"` inside the JSON string, not `\\\"`.
- **start_line/end_line** with new_text: replaces whole lines, counted from 1 (a read's lines start at its offset). Also pass the read's `sha256` as expected_sha256; the edit is refused if the file changed since. Use this for lines full of quotes or backslashes, and after one old_text miss. new_text keeps the final newline of the replaced lines; empty new_text deletes them.
- If old_text matches nothing, the tool retries once with one level of backslash escaping removed (new_text the same way), then once ignoring spaces at the start and end of each line. It applies only a single match and says so in `edit_notes`; check that note.
- A miss names the closest line in the file and any difference in backslashes. Fix that difference, or switch to start_line/end_line; do not resend the same text.
- These line ranges and fallbacks apply to app source and container files, not `"root": "sandbox"`.

To change several places in one file, send them in one call as `edits`: a list of up to 20 edits, each `{"old_text","new_text"}` or `{"start_line","end_line","new_text"}`, instead of the top-level fields. Line numbers all refer to the file as read, before any of the call's edits. Every old_text is matched against the file as it was before the call, so later pairs never see earlier replacements, and matched spans may not overlap (merge neighbouring changes into one pair). The call applies all pairs or none: a pair that matches zero or several times, or overlaps another, refuses the whole call and names it. Prefer one `edits` call over a run of single edits: it takes one expected_inputs_sha256 and one request_id. Rewrite a file whose changes touch most of it with file_write instead.

Paths are source-relative (src/example.rs). Writes continue the current broker work, or the one broker_id names. Writes need a stable request_id. An old_text edit needs no expected_inputs_sha256; a start_line/end_line edit needs the latest one (or the file's expected_sha256). Every successful write changes that digest, so send task writes one at a time and pass the `workspace_inputs_sha256` of the previous result whenever you pass one. No task write may modify data/. Pass the task ID to read or search the private draft; reads without it see published source.
