---
status: living
summary: How a tool or chat message is sent, stopped, undone or forked
covers: crates/store-host/src/conversation_history.rs, crates/modules/chat/host/api/conversation_history.rs, crates/modules/chat/host/api/session_stop.rs, crates/modules/chat/host/api/message_admission.rs, crates/modules/chat/host-storage/src/task_list.rs, crates/modules/engine/src/runtime/followup.rs, crates/modules/engine/src/runtime/cache_estimate.rs, crates/modules/models/host/harness_bridge.rs, web/chat/gutter/confirm-undo.js, web/chat/messages/bubble.js
---

<!-- doc-sources
verified: 2026-12-05
anchors: sending, stop, stop-and-undo, after-stop, undo, fork, cache, task-list
Each anchor is a `doc: message-policy#<anchor>` comment above the code it describes.
`python3 -B tools/doc-sources.py docs/message-policy.md` lists that code and what changed
in it since this file was last edited. Edit the verified date when you recheck the doc.
-->
# Message policy: sending, stopping, undoing and forking

How a chat's messages and runs behave when the user steps in: a message sent while the agent
works, Stop, Undo, Stop and undo, and Fork. It also covers what the model's cache does after a
fork or undo, and what happens to the task list. Details owned elsewhere are linked, not
repeated: queue storage in [workflow-foundation.md](workflow-foundation.md#durable-followup-queue),
recovery after an interrupted write in [recovery-policy.md](recovery-policy.md), messages between
sessions in [session-messaging.md](session-messaging.md), context layout in
[context-assembly.md](context-assembly.md), and folds, fork and Undo cache handling in
[compaction.md](compaction.md#major-reorder).

## Sending while the agent works  <a id="sending"></a>

- **Idle chat:** a message starts a run.
- **Running chat (today's only behavior, "interrupt"):** the message joins the run at its next
  model step. Tool calls the model asked for but that have not started are skipped; a tool call
  already running continues as a background task, and its result arrives later as a background
  update. The message is stored in the chat's follow-up queue until the run takes it; while it
  waits, its only choice is Cancel.
- **Messages from other sessions** (`message_session`) choose `steer`, which joins at the next
  step like a user message, or `now`, which also cancels the model call in flight (its partial
  response is thrown away) and continues the run with the message.
- **Reviewed or held messages:** message review and recovery holds
  can keep a queued message waiting. One that waited while review was off is withheld when review is on at its
  turn, and its writer is asked to send it again ([manager.md](manager.md)). One taken back stays in the chat, marked as not read by the agent. An explicit Stop holds queued messages until **Resume queue**.

## Stop  <a id="stop"></a>

There are three ways to stop, and they reach different amounts of work.

| How | What it stops | What keeps going |
| --- | --- | --- |
| **Stop button** (`POST /runs/{id}/cancel`) | The active run: its model call is aborted and a running tool call is cancelled toward the worker | Background tasks, sub-agents, queued messages (held until Resume queue), automations |
| **A typed stop word** ("stop", "wait", "hold on", "cancel", "pause" and a few more, alone) | The same as the Stop button; the word is not saved as a message and no model is called | The same |
| **Stop everything** (`POST /sessions/{id}/stop`, owner only) | Runs, sub-agent runs, background tasks, automations (paused), terminals and tunnels | A broker build keeps building but goes quiet; the next message tells the agent what was stopped |

In a chat that an outside agent started, the Stop button and a typed stop word do "Stop everything" and also hold that
agent in all its chats until the person presses **Let NAME continue** ([outside-agents/handover.md](outside-agents/handover.md), section 9).

The run is marked at once: `cancelled` with `stopped_by: "user"`. Two exceptions:
- a write tool that was executing leaves the run in **`recovery`**, because the write may or may
  not have happened. The chat shows the recovery panel (Run again, Use my result, End run) and
  holds queued messages until it is resolved. Continuing the run removes the `stopped_by` mark;
- a broker build that finished while the stop landed leaves the run **`stopped`** with the job
  reference kept.

A bridge model's stop also reaches its client: the server marks the bridge call cancelled, the
client's next poll returns it, and the client interrupts the harness (Ctrl-C, then a kill after
a grace period).

## Work that finishes after a stop  <a id="after-stop"></a>

WebAgent runs every tool call itself, including the ones a bridge harness asks for, so nothing
is executed after a stop. What can still arrive is **text the model had written**:

- **Streaming models** (ChatGPT subscription, DeepSeek): the text streamed before the stop.
- **Bridge models**: after interrupting the harness, the client sends what the harness had
  printed as a `late` reply. Claude Code and Codex clients also list the tool calls the harness
  asked for, marked "not run". The server waits up to 20 seconds for it.
- API models that do not stream have nothing to show.
- **A whole reply** stopped while its run status was asked ([task-progress.md](task-progress.md)).
  It counts for the day's usage; the ended run's own figures stay as they were at the stop.

That text is saved as its own chat bubble (`chat` row `after_stop:<run>:<n>`, with
`message_kind: "after_stop"`) labelled **"Completed after the stop request · not shown to the
agent"**, or **"…after the undo request"** when an Undo already removed that run's history. It
is written to `chat` only, never to `interactions`, so the model never sees it in later turns.
A fork copies it with its label; forking *from* it is refused. Undoing past it deletes it like
any other row. A shutdown or restart does not wait for it.

## Undo  <a id="undo"></a>

Undo rewinds the chat to just before one of the user's own messages (any earlier message, not
only the last). It asks first; the undone message's text returns to the composer (replace,
keep or append when the composer already holds text).

**Refused while** (409): a run is unresolved (anything but completed, cancelled or failed), a
message review is pending, a queued message is waiting, a background task is queued or running,
or a finished background result was never delivered. Stop and undo clears all of these except
a pending message review.

**Deleted** from the chat, for the chosen message and everything after it:
- `chat` rows (bubbles, notices, after-stop text);
- `interactions` rows (what the model saw: messages, tool calls, results) and their
  `activity_boundaries`;
- `run_index` rows and `chat_context_boundaries` of the removed messages;
- the saved keep-alive request and timing (`keep_alive:`, `keep_alive_request:`,
  `keep_alive_visit:`), so a later cache ping cannot resend undone text;
- the task-list request labels of the removed messages.

**Kept:**
- `run:` documents, marked `history_removed: true` (their status and usage stay readable);
- the conversation summary (fold), when it ends before the undone message; a summary that
  covered undone messages is reset;
- the model choice, mode and session settings;
- everything outside the chat: files written, commands run, messages sent, builds started.
  Undo changes the conversation, not the world.

**Archived:** the deleted rows are copied, encrypted, into the request's receipt
`receipt:session:history:<session>:<request>`, which also makes a repeated request return the
same result.

**Task list:** restored as it stood at that point. Open sections get a "verify the workspace
before redoing" line; steps finished after the point get a note that their work may still
exist, with their evidence.

## Stop and undo  <a id="stop-and-undo"></a>

When something is still running, the Undo dialog's confirm button reads **Stop and undo**
(**Stop, clear & replace** with a draft). If the dialog did not know and the server refuses
because something is running, the dialog then offers Stop and undo. The request carries
`stop: true`, and the server, before undoing:

1. cancels the chat's active runs and its sub-agents' runs;
2. cancels queued and running background tasks; a broker build keeps building quietly and the
   undo no longer waits for it;
3. ends any run left in recovery (its interrupted write may have happened; the dialog says so);
4. in the undo's own transaction, cancels queued messages and drops finished background results
   that were never delivered.

A pending message review still refuses ("Decide the message review before undoing").
Automations, terminals and tunnels are left alone. Fork never stops anything: it copies only
finished replies.

## Fork  <a id="fork"></a>

Fork copies the chat up to one of the agent's finished replies into a new chat and opens it.
The original is unchanged.

**Carried over:** the copied messages and what the model saw up to that reply; the model choice
and effort; the mode; the summary, when it ends at or before the fork point; the cache key the
ChatGPT subscription uses; attachments (remapped to new ids); the task list as it stood at that
reply. Its sections stay the original chat's: each is marked as inherited from it and shown
as read-only history (see [Task list](#task-list)).

**Not carried over:** runs that could still execute, approvals, queued messages, background
tasks, the workspace (the fork gets its own), keep-alive state.

Forking from a progress message without a recorded boundary, or from after-stop text, is
refused.

## The model's cache after a fork or undo  <a id="cache"></a>

Both moves write a `history_change` marker (`fork` or `undo`) into the chat's cache record
(`model_cache:<session>`); the next model call reads it and decides whether the provider's
cache still holds the beginning of the request:

| Model kind | Fork from the newest reply | Fork from an earlier reply | Undo |
| --- | --- | --- | --- |
| API and ChatGPT subscription | Kept | Kept | Kept |
| Claude Code and Codex bridges | Kept: the client copies the harness session (Claude Code copies the session file, Codex forks the thread) | Lost: fresh harness session | Lost: fresh harness session |
| Other bridges (OpenCode, Muse, Freebuff, Gemini, Antigravity, Grok, Copilot) | Lost: fresh harness session | Lost | Lost |

On any model kind the cache is also lost when the summary had to be reset. When it is lost and
the agent's **Fold when the cache is lost** setting is on, the chat summarizes earlier messages
before replying, as after an idle timeout, and the Compaction row names the reason ("this fork
can't reuse the model's cache"). Otherwise the full history is sent uncached once.

A bridge client starts a fresh harness session whenever the history revision changes, and
gives it the history up to the point. Keep-alive pings on bridges that cannot fork run inside
the chat's own harness session.

## Task list  <a id="task-list"></a>

Each task-list revision is stamped with the chat position it was written at. Fork copies the
revision at the fork point; Undo restores the revision at the undo point as a new revision.
Older revisions without a stamp are matched by time. Request labels follow the copied messages
(renamed in a fork, dropped in an undo).

In a fork every copied section records the original chat (`inherited_from`): the original
still answers for that work. The fork gets no turn-end reminder, step line, request filing or
reply settling for those sections, and a task write naming one is refused with the advice to
start a new section. Work the user asks of the fork goes in its own new sections, which work
as usual. An undo restores sections as the chat's own.

## Roadmap

- **Choose how a message sent during a run is delivered.** Let the user pick per message, with
  a per-agent default: **interrupt** (today's only behavior: joins at the next step, skips calls
  not yet started), **steer** (joins after the next step without skipping anything already
  planned) or **queue** (waits until the run completes, then starts the next run).
- **Real OpenCode session copy.** An OpenCode fork from the newest reply starts a fresh harness
  session (so the cache is lost). Copying the session through `opencode export`/`import` would
  keep it; untested, and a partial import would continue from a damaged history.
- **Shared fork-family task list.** One list for a chat and its forks. Settled: an agent claims
  an item when it starts it; claims are released when the owning chat is deleted, undone past
  the claim, or idle. Open questions are in the fork-and-undo handoff.
- **Partial text from more bridges.** Only the Claude Code and Codex clients send what an
  interrupted harness had written; the others send nothing yet.
