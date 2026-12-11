# file_read

## Usage

- A file you have not seen: read it with `outline: true` first (each function, class, CSS rule or heading with its line range, such as `40-88 function render`), then read only the range you need. The outline is a plain scan and can miss unusual syntax; a page read always works.
- Page with a one-based `offset` and `limit`, continuing from `next_offset` until the affected functions are complete. Without `limit` a page stops at about 6000 bytes; set `limit` for a larger page.
- Paths are source-relative (`src/example.rs`). Reads show published source; pass a returned `broker_id` to read that task's private draft, which your own edits are in. `outline` works only on published source; read a draft by `offset` and `limit`.
- `"root": "sandbox"` reads this conversation's sandbox folder (scratch files, not app source): the path is relative to it and the agent must be allowed `sandbox_file`.
