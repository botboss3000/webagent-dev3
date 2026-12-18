---
status: open
summary: Legacy backlog. The ui_test failure notice redacts assertion values.
---

# ui_test failure notice redacts assertion values

Status: open. Source: session 18730e5f (report r19). Index: [docs/index.md](../index.md).

## 1. A deepEqual failure shows `[redacted]` instead of the differing value

- **What happened:** check `e4d89060` (task `composer-attachment-pop-in`) failed in
  `web/chat/core/composer-progress.browser.test.mjs:87` on
  `assert.deepEqual(result, { opening: true, one: [true], two: [false, true] })`. The notice's
  failure text showed `false, + false - [redacted] ]` and was cut at `at TestContex.`, so the
  key that differed (`opening`, `one` or `two`) was not visible. The agent had to guess the cause
  and split the assertion to make a rerun name it.
- **Cost:** one guessed fix plus a test rewrite per occurrence; a wrong guess costs another check.
- **Fix:** in the broker's ui_test failure summary, keep the node assertion diff lines
  (`+ actual` / `- expected`) for plain booleans, numbers and short strings, applying redaction
  only to values that match secret patterns; keep the assertion `message` and the first
  `path` of the difference. Cut the stack, not the diff.
- **Verified vs assumed:** the redacted text is verified from the notice; where the redaction is
  applied (broker summary vs notice formatter) is not yet located.
- **Release lane:** broker (`build-service/host.py` ui_test failure summary) + a
  `tests/test_*.py` case feeding a node deepEqual failure log.
- **Related:** `tool-failure-visibility.md` §1 (redact by source rather than everything).
