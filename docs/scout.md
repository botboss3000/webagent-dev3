---
status: living
covers: crates/modules/engine/src/runtime/scout.rs, crates/modules/engine/src/scout_stats.rs, crates/modules/engine/src/scout_cache.rs
summary: Scout narrows a focused file_read, file_search, web_read, shell or build_work log result (and file_edit locate) to the matching lines using search, the Scout decision model (with a second line-level pass, or a text model standing in) and the Helper text model
---

# Scout

When a `file_read`, `file_search`, `web_read`, `shell` or `build_work` (`status`, `detail=log`) call carries `focus` (a sentence naming
what the agent needs, 3–300 characters), its result keeps only the matching lines, word for
word, instead of a page or the whole text. Rules: `crates/modules/engine/src/tools/scout.rs`;
model calls: `crates/modules/engine/src/runtime/scout.rs`; hook: `Runtime::call` in
`crates/modules/engine/src/tools/dispatch.rs`. Verified against the code on 2026-12-24.

## Source and sections

- `file_read`: the worker (`crates/modules/worker/src/files/mod.rs`, `scout_source`) adds
  the whole file (up to 2 MiB) and its named blocks from the outline scanner to a `focus`
  read. Only a foreground `file_read` passes `focus` to the worker; other tools have it
  removed in `call_foreground_inner` (`build_work` also keeps it; see below). Sections are the named blocks that fit a
  page (under 200 lines) and hold no other fitting block (so a Markdown title or an `impl`
  does not swallow its sections), plus 120-line windows over
  every line no such block covers.
  In a broker task (`broker_id`) the broker (`build-service/host.py`, `v3_source_read`) adds the
  whole draft text and blocks as `output.scout_source` instead; the kept lines replace
  `output.lines` (a `--- lines a-b ---` item before each range when several are kept) and
  `output.offset`, and the other fields (`total_lines`, `workspace_inputs_sha256`) stay.
- `build_work` `status` with `job_id` and `detail=log`: the broker (`build-service/host.py`,
  `SCOUT_LOG_BYTES`) adds the last 1 MiB of the scrubbed job log (the engine reads at most 2 MiB of
  reply) as `output.scout_source`; the
  kept lines replace the 4 KB `output.log` page, the job fields stay. Cut into chunks like
  `shell`.
- `file_search`, `web_read`, `shell`: the result's `output` text, cut into chunks of at most 60
  lines, ending at a blank line where one comes soon enough.
- A result under 40 lines, a failed result (except a failed or timed-out `shell` command) or
  one with no text is returned unchanged.

## Steps, cheapest first

1. **Search.** The focus's words (lower case, 3+ characters, no stop words). When exactly
   one section contains any of them and it contains all of them, that section is kept.
2. **Scout model** (`ModelRole::Scout`, else the Decision default; see
   [model-assignment.md](model-assignment.md)). One `choice` question over at most 16
   sections (most focus words first), each offered as its line range and label with 600
   characters of its text; a `local` model (Laya) gets only ranges and labels. 20 s limit. A
   pick under confidence 0.5 goes on to step 3.
   - **Second pass** (`scout.refine_lines`, 12; `scout.refine_min_lines`, 24). When the pick is
     a plain-text chunk (not a `file_read` block) of at least 24 lines, the same model gets one
     more question, with its own 20 s limit, over 12-line pieces of that chunk, and the winning
     piece is kept (`scout.refined_from` names the chunk). An error, a timeout or a pick under
     the confidence bar keeps the whole chunk; a `local` model gets no second pass.
   - **Text stand-in** (`scout.text_fallback`, on). When neither a Scout model nor a Decision
     default resolves for the agent, its Helper text model (step 3's) gets the same sections
     in one message and answers one line, `s<index>` and high, medium or low. Only `high`
     naming an offered section counts (`picked_by: "text"`; like a Helper pick, a focused
     `file_read`'s hint tells the agent to read the lines again before editing); anything else,
     a timeout (20 s) or an error goes on to step 3. A decision model that exists but fails or is unsure still goes
     to step 3, not here. Rules: `text_pick_prompt` and `text_pick_answer` in `tools::scout`.
3. **Helper** (`ModelRole::Helper`, else the System default, then the Modes default). One bounded lane call with the
   focus and up to 120,000 characters of numbered text; it answers JSON with a summary and at
   most 3 line ranges. Each range is checked against the source (inside it, cut to 200
   lines) and its lines are copied from the source, never from the answer. 60 s limit.

If no step picks, the normal result comes back with `scout.picked_by: "none"` and the reason.
The whole-file text (`scout_source`) is always removed before a result reaches a model.

## `locate` on `file_edit`

A `file_edit` call with `path` and `locate` (3–300 characters) and no edit fields runs as the
`file_read` with `focus` = `locate` (keeping `broker_id`). The call keeps its `file_edit` name
in the run and the chat history (so its stored result matches the call), but policy, approval,
the schedule rules and the critical guard judge it as that read (`tools::scout::judged_as`, in
`runtime/run.rs` and `runtime/batch.rs`), and `Runtime::call` runs the read. Nothing is
changed; the result gives the kept lines, `scout.kept_lines` and the file's `sha256` for the
`start_line` / `end_line` / `expected_sha256` edit that follows. `locate` together with
`old_text`, `new_text`, `start_line`, `end_line` or `edits` is refused in `Runtime::call`.
The call is authorized as the model sent it; `call_foreground_inner` makes the swap (and
removes `focus` from tools that do not take it) only after `foreground_authorized`, which
also judges a `locate` call as the read. A background call with `focus` or `locate` is
refused: Scout narrows only foreground results.

## Result

`output` holds the kept lines (several ranges are separated by `--- lines a-b ---`).
`scout` holds `focus`, `kept_lines`, `total_lines`, `picked_by` (search, decision, text, helper
or none), `cached` for a remembered pick (Pick memory), `refined_from` after a second pass, the
`model` (and a decision pick's `confidence`), a helper's `summary_unchecked`, and up to 60
`other_sections` by line range. A `file_read` result's `offset` and `limit` describe
the first kept range, so the agent can read neighbouring lines by offset.

## Hints toward `focus`

A search then an exact range read stays the cheapest way to a named thing; `focus` is for text no
search word finds, and the tool skills say so.

A call without `focus` whose result was cut or paged gets a `hint` naming the next step
(`tools::scout::suggest`, and the worker for `file_read`):

- `file_read` default page (no `limit`) of a file over 400 lines with more to read: call again with `focus` or
  `outline: true` instead of paging. A `focus` read of a file over 2 MiB (too large for Scout):
  use `file_search` on the path. A file over the 32 MiB read limit is refused with the same advice.
- `shell` output cut (`truncated`): for a command that only reads, run it again with `focus`.
- `web_read` page cut at `max_chars`: pass `focus`.
- `build_work` log page with more left: pass `focus` to search the whole log.
- `file_edit` `old_text` matching nothing: call it with only `path` and `locate`.

A result that already carries a hint keeps it.

## Measurements

Each Scout step that leaves a `scout` field records one row in `app.db` table `scout_events`
(`crates/modules/engine/src/scout_stats.rs`): day, tool, `picked_by`, model, total and kept
lines, bytes Scout read and bytes that reached the agent, and milliseconds. Numbers and ids
only, no text. In a loop process the row is queued for the shared-database writer
(`usage_writer`, `Record::Action`), so a run never waits on `app.db`; rows older than 366
days are deleted by each day's first write. `GET /api/v3/admin/performance` adds `scout`
(totals plus one row per tool and pick for the window), shown in the Performance tracker's
Scout section.

## Live settings

The limits above (the decision model's confidence bar, 0.5; plain-text chunks, 60 lines; file
windows, 120 lines; the Helper's 120,000 characters; the 20 s and 60 s model limits; the second
pass's 12-line pieces and 24-line minimum; the text stand-in switch) and the pick memory's size and
age are the `scout` section of `config/engine/loop-runtime.json`, read at each
Scout call (`tools::scout::Limits`, descriptors `loop.scout.*` in All Settings). A missing section
or a failed read keeps the defaults; a value out of range is refused when saved
(`Limits::validate`). The section builders get the call's chunk and window sizes and the Helper its
text size through `tools::scout::with_limits`, which sets them for one synchronous call only.

## Pick memory

Each loop process remembers recent model picks (`scout_cache`): the line ranges and how they were
chosen, by who asked, the agent, the tool, the focus (case and spacing ignored), the SHA-256 of
the exact text Scout splits, the settings that shape a pick (chunk and window sizes, the Helper's
text size, the confidence bar, the second pass, the text stand-in) and the models that would pick
now (`scout_cache::models`: the Scout model and the Helper's, each as entry, entry revision and
upstream model, read from the agent's model catalog once per call). A repeated focused read of unchanged text uses the remembered ranges
on the fresh text instead of asking a model; the result adds `scout.cached: true` and keeps the
`picked_by` of the step that first made the pick (a Helper pick still says to read the lines again
before editing), and the Performance tracker counts it as `cache`. Changed text, settings or models
give another key and miss, so a pick is never applied to text it was not made on and an
administrator's change of model takes effect at once. Free search picks
and failed steps are not remembered. Settings: `scout.cache_entries` (256; 0 turns the memory off) and
`scout.cache_minutes` (30). Memory only: nothing is written to disk, and a restart forgets it.

## Planned

- Scout without `focus`, automatically above a size limit (roadmap).
