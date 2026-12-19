# file_write

## Usage

- Write a container or live-checkout file, or delete a broker task file with delete true and no content; policy-gated.
- Delete on a file this task changed does not remove it: it drops the task's change and restores the live checkout text. Delete again to remove the file. Delete removes a new file, or one the task left unchanged, at once.
- Source writes need open broker work: start new work with build_work action=begin (label and summary), then edit; later edits continue it. A source write with no open work is refused. A Cargo.toml write that adds a crate not already pinned in Cargo.lock is refused at edit time, since in-app tasks cannot refresh dependencies; use a crate already in Cargo.lock.
- Files are read from the source checkout (/code) and this session's workspace; other container paths, including runtime data, are refused.
- Reads without a selector inspect published/container files; pass a returned broker_id for private-source reads.
- Optional broker_id selects current, new or returned work.
- Explicit runtime/workspace paths retain their owning tools.
- Never deploys.
- `"root": "sandbox"` works in this conversation's sandbox folder instead (scratch files, not app source): paths are relative to it and it takes path with content (mode create, replace or append keep their meaning), or delete true; source fields such as broker_id are refused there. The Sandbox ability's limits apply and the agent must be allowed `sandbox_file`. Without root, paths mean app source as above.

file_write creates a file or replaces its whole content; use it for new files rather than handwritten diffs.

Paths are source-relative (src/example.rs). Writes continue the current broker work, or the one broker_id names. Writes need a stable request_id. Writing a new path, mode create or mode append needs no expected_inputs_sha256; replacing or deleting an existing draft file needs the latest one. Every successful write changes that digest, so send task writes one at a time and pass the `workspace_inputs_sha256` of the previous result whenever you pass one. No task write may modify data/. Pass the task ID to read or search the private draft; reads without it see published source.
