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

Back to the [index](../index.md).
