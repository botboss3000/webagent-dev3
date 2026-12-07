# Reset the run status flag and note when a new run starts

Requested 2026-12-07 by the user (administrator) in session "Mobile Swipe Navigation and
URLs". Status: open. Not investigated; written as a quick handoff.

## Symptom

The chat showed a run status flag "waiting" with the note "tracing test_login sign-in
storage" after the run that set it had ended, while the agent was no longer waiting on
anything. The user asked whether the flag and note were stale; they were.

## Proposed fix

When a new run starts in a session, clear the previous run's status flag and note (or mark
them as belonging to the ended run), so the chat only shows status from the current run.
Optionally clear them when a run ends without setting a fresh status.

## To find out

- Where the flag and note are stored and rendered (run record vs session state).
- Whether bridge-model runs set them through a separate status call and never clear them.

## Acceptance

After a run ends and a new one starts, the chat shows no flag or note until the new run sets
one.

## Release lane

App code (broker build); UI only if the render keeps its own copy.

Back to the [improvements list](README.md).
