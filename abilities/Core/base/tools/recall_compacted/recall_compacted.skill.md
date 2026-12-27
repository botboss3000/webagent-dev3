# recall_compacted

## Usage

- List: a call with no selector lists this session's compacted segments, newest first, 32 per page; continue with `offset_items` set to `next_offset_items` while `has_more` is true.
- Search: `query` finds words in every listed segment (add `segment_id` for one segment) and returns matches with `segment_id`, `item_index` and a short excerpt.
- Page: `segment_id` with `offset_items` (a match's `item_index`) pages that segment. segment_id must be one of the listed ids. tool_call_id pages an eligible read result from this session instead; never pass a tool_call_id as a segment_id, and never with `query`.
- Text pages hold at most 4096 characters (`limit_chars`); continue with `offset_chars` set to the result's `next_offset_chars`.
- Reasoning and revocable guidance are withheld.
- Only the owner of the chat has this tool: it is not available to people who joined the chat.
