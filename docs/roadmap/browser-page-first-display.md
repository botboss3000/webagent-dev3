---
status: planned
summary: The browser inside the app still needs about 3 seconds at a stretch to show a very heavy page for the first time; where the time goes and what would shorten it further
---

# First display of a very heavy page in the browser inside the app

Measured on 2027-01-01 with an agent's Abilities page (about 600 script files), in Chrome on a desktop computer, at desktop
and phone width. How the browser works: [browser-page.md](../browser-page.md).

## Where the time goes

- Engine 0.0.29 took the longest wait for the agent, its first full read, from about 5.9 to 3.2 seconds (the middle of six
  runs each). The engine's layout no longer grows with the square of the page size.
- The whole page still takes about 24 seconds of processor time. Around 80 percent of it is inside the page's own scripts, and the engine work they
  ask for: the engine runs JavaScript in an interpreter, without a fast compiler.
- The engine does waiting work at the next call, whatever that asks for. A question as small as the page's title can
  therefore take seconds. Asking less often does not help: the next call pays.
- Two scripts of the app that looked costly were switched off in a test: the pass over all scrolling boxes
  (`web/components/scrollbars/scrollbars.js`) and the moving background. Neither changed the first display measurably.

## What would help

1. **A newer engine.** From 0.0.30 on all its calls are asynchronous. `worker.js`, `agent.js`, `pointing.js`, `screenshot.js` and
   `signin-watch.js` rely on answers at once, also for safeguards: nothing may change between the check of a control and its press.
   That makes it a large change with a security review. 0.0.30 and 0.0.31 name no speed gain, so wait for one that does.
2. **Fewer and smaller scripts on the app's own pages.** Joining the files of a page for this browser would save requests and reading. It
   helps only the app's pages, and not other heavy websites.

A single step over 20 seconds still ends the browser, on purpose: a stuck page cannot be told from a very slow one.
