---
status: open
summary: Legacy backlog. Ambiguous publish refusal; wrong write hints; 20 KB load_skill; no search over a stored result.
---

# Session 18730e5f tool friction

Status: proposed · Found: 2026-12-13 session 18730e5f

## 1. Argument-less publish refused when a turn holds two messages

- **Lane:** Rust (`publish_main_message`).
- **Symptom:** in one model turn I wrote a long per-issue assessment, then (after more calls)
  a short status line, then called `publish_main_message` with no `text`. It was denied:
  "without text this call publishes only the message just before it (...), but an earlier,
  longer message in this turn starts ... Call again with text set to exactly what to publish."
  The assessment never reached the user, and had to be repeated in the final reply.
- **Cost:** one denied call, and a long user-facing answer delayed to the end of the run.
- **Proposed fix:** offer both candidates in the refusal with a ready-to-send next call
  (`publish_main_message` with `text` = the earlier message), or let a `which: "longest"`
  argument publish the earlier one. Guidance: publish right after writing a message, before
  any further tool call.
- **Acceptance:** a test where a turn holds two unpublished messages and the refusal names a
  working next call that publishes the earlier one.

## 2. The sandbox hint is added to successful source writes

- **Lane:** Rust, `crates/modules/administration/host/src/tools.rs` near line 59.
- **Symptom:** `file_edit` on task `failed-release-current-reopen` succeeded twice, yet each
  result carried `next: "This path is app source, which needs broker work. For a scratch file
  of your own, call the tool again with root: sandbox."` The check is
  `reply.to_string().contains("No current broker work")`, which matched the task summary and
  the diff text, not an error.
- **Cost:** a misleading next step on every successful write whose summary, diff or path
  mentions that phrase; a careless agent would redo the write in the sandbox.
- **Proposed fix:** only add the hint when the reply is a refusal (`status` not `success`)
  and the refusal's own `output` text carries the phrase. Same for the `ownership_conflict`
  hint beside it.
- **Acceptance:** a Rust test: a successful reply whose diff contains "No current broker work"
  gets no `next`; a refusal with that text still does.

## 3. A tool skill loads whole, 20 KB at a time

- **Lane:** Rust, `load_skill` in `crates/modules/abilities/host/base/skills_adapter.rs` (`work`, around
  line 700), and the bundled `build_work` skill text.
- **Symptom:** to answer "how do I resume a waiting task" I called `load_skill` with
  `tool_name: "build_work"`. The result was 20,558 bytes (the skill text alone is 19,720) and almost
  all of it was irrelevant to the one action needed; the run then recorded "load_skill: result over
  8192 bytes".
- **Cost:** about 5k tokens for one answer, crowding the conversation, plus a friction report (r21).
- **Proposed fix:** let `load_skill` return one named section of a large tool skill
  (`section: "<exact heading>"`; a wrong heading is refused with the headings), keeping the
  whole-skill call working. Alternatively move `build_work`'s long action table into an appendix
  the base prompt points at, so the common "resume/continue" question needs no full load.
- **Acceptance:** loading by tool name alone still returns the whole skill; with `section` the
  result holds only that heading's text and states the bytes returned; an unknown heading names the
  available headings.

## 4. `recall_compacted` cannot search a stored tool result

- **Lane:** Rust, `recall_compacted` (`abilities/Core/base/tools/recall_compacted/recall_compacted.rs`,
  dispatched from `crates/modules/abilities/host/base/recall_adapter.rs:81`).
- **Symptom:** the failed release `92144c2f` log is 252,495 bytes. `build_work status` returned only
  a cut preview, and `recall_compacted` pages a stored result in 4,096-character pieces; its `query`
  search does not accept `tool_call_id`, so finding the panic message's second line meant paging
  blindly. I gave up and looked for other evidence.
- **Cost:** several 4 KB pages, no answer, plus a friction report (r22).
- **Proposed fix:** accept `query` together with `tool_call_id` and return matching excerpts with
  their `offset_chars`, so one call finds a line in a large log; keep paging as it is.
- **Acceptance:** a stored 250 KB result with a unique line deep inside is found by one
  `tool_call_id` + `query` call returning that excerpt and its offset; a query with no match returns
  none rather than the whole result.

## 5. `file_read` advertises 2000 lines but refuses more than 200

- **Lane:** Rust, `file_read` (`crates/modules/abilities/host/base`), schema and argument validation.
- **Symptom:** `file_read` with `limit: 2000` — the maximum the tool schema advertises — was
  refused: "file_read: argument 'limit' must be at most 200. At most 200 lines per call: read 200,
  then continue with offset set to the result's next_offset." The call was valid against the
  schema the model reads.
- **Cost:** one refused call (r24) and an immediate re-read.
- **Proposed fix:** make the two agree: either advertise `maximum: 200` in the schema, or accept
  up to 2000 and page internally. Keep the existing refusal text for out-of-range values.
- **Acceptance:** a call with the schema's advertised maximum is accepted; a call above the real
  cap is refused naming the cap the schema also shows.

## 6. A `file_search` that matches nothing returns an empty string

- **Lane:** Rust, `file_search` empty-result text.
- **Symptom:** three `file_search` calls (looking for `model-one` / `model-two` under
  `/code/config`) returned `"output": ""`. Nothing distinguished "no match in these paths" from a
  mistyped path, so the next call had to guess a different root.
- **Cost:** three wasted searches (r23), then a broad search over all of `/code` to find the
  symbols.
- **Proposed fix:** an empty result states the paths searched and the match count (0), and when a
  near-identical identifier exists in the tree, lists the nearest few identifiers with their paths,
  as the folder-not-found refusal already does.
- **Acceptance:** an empty search names the searched paths and 0 matches; a mistyped identifier
  that is one character from a real one lists that identifier and its path.

## 7. Repeating an identical `file_read` range is flagged, not answered

- **Lane:** Rust, `file_read` read path and the friction reporter
  (`crates/modules/improvement_reports/src/lib.rs`).
- **Symptom:** re-reading a range already read in the same session (for example after a long
  result pushed it out of the visible window) is recorded as "file_read: same range reread" (r25).
  The read is legitimate, and the caller must settle a report for it.
- **Cost:** one friction report per repeated range and the calls to draft and settle it.
- **Proposed fix:** keep recent reads for a short window and answer an exact repeat from that
  cache, marking the result "unchanged since the read at <call>", so a repeat costs no new bytes
  and raises no report.
- **Acceptance:** reading the same path and range twice returns the second answer from the cache
  and records no friction report; a changed file returns fresh bytes.

## 8. `file_edit` refuses a missing `path` without restating the call shape

- **Lane:** Rust, `file_edit` argument validation (`crates/modules/administration/host/src/tools.rs`).
- **Symptom:** a `file_edit` call that passed `edits`, `old_text`/`new_text`, `request_id` and the
  digest but forgot `path` was refused with only "file_edit: missing required argument 'path'".
  The schema lists `path`, but with a dozen sibling fields it is easy to drop.
- **Cost:** one refused call (r26) and a repeat.
- **Proposed fix:** the refusal names the minimal working call: the required `path`, plus which of
  `old_text`/`new_text` or `edits` is present, so the retry is mechanical.
- **Acceptance:** a call missing `path` is refused with a `next` or example naming `path` and the
  field the caller already supplied.

## 9. `improvement_write` refuses a note that names the item

- **Lane:** Rust, `improvement_write` settle validation.
- **Symptom:** settling a report with `note: "docs/improvements/<topic>.md item 6"` — the file path
  plus the item — was refused four times: "settle \"proposed\" needs note = the spec's path under
  docs/improvements/". The note I passed did start with that path, and adding the item made the
  note more useful for a reader.
- **Cost:** four refused calls (r27) that repeated a spec write already done.
- **Proposed fix:** accept a path with a trailing item reference (`… .md item 6`, `… .md#6`,
  `… .md:6`), or state in the refusal that the note must be the bare path.
- **Acceptance:** settling with a path plus an item reference succeeds and keeps the note; a note
  with no path under docs/improvements/ is still refused.

Back to the [index](../index.md).
