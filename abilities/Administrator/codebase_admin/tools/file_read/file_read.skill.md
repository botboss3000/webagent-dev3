# file_read

## Usage

- Know a name (function, setting, error text)? `file_search` it, then read that range with offset and limit: exact and cheapest. `focus` helps when no search word will find it: a behaviour described in words, a topic spread through a long document, or a section you would otherwise page through. It may ask a model, so it is slower than a search; never page through more than two pages hunting for something. A file you have not seen: read it with `outline: true` first (each function, class, CSS rule or heading with its line range, such as `40-88 function render`), then read only the range you need. The outline is a plain scan and can miss unusual syntax; a page read always works.
- `focus` keeps only the matching lines, word for word, with `scout.kept_lines`, how they were picked (`scout.picked_by`: search, decision or helper) and the other sections by line range. A helper pick also gives `scout.summary_unchecked`, which may be wrong: rely on the lines, not the summary. `picked_by: none` means the normal page came back, with the reason.
- Page with a one-based `offset` and `limit`, continuing from `next_offset` until the affected functions are complete. Without `limit` a page stops at about 6000 bytes; set `limit` for a larger page.
- Paths are source-relative (`src/example.rs`). Reads show published source; pass a returned `broker_id` to read that task's private draft, which your own edits are in. A draft read takes `outline` and `focus` too (not both at once); a draft page refused as over its 16000-byte bound says so: lower `limit` or pass `focus`.
- `"root": "sandbox"` reads this conversation's sandbox folder (scratch files, not app source): the path is relative to it and the agent must be allowed `sandbox_file`.
