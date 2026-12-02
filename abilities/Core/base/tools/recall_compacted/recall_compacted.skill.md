# recall_compacted

## Usage

- A first call with no selector lists this session's compacted segments. segment_id must be one of the listed ids. tool_call_id pages an eligible read result from this session instead; never pass a tool_call_id as a segment_id.
- Text pages hold at most 4096 characters (`limit_chars`); continue with `offset_chars` set to the result's `next_offset_chars`.
- Reasoning and revocable guidance are withheld.
