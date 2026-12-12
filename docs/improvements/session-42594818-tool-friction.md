# Tool friction from session 42594818 (chat header tap highlight)

Found 2026-12-12 while fixing an Android Chrome tap flash on the chat header
(broker task `chat-head-tap-highlight`). Each item cost a retry or an oversized
result. Re-verify against current source before fixing; nothing here was traced
into code yet (all root causes are assumed).

## 1. file_search: broad regex returns 33 KB, cut short (reports r1, r2)

- **Status:** open
- **Category:** workflow friction, token cost
- **Symptom:** `file_search` query `chat-header|tap-highlight|focus-visible`, path `web`, glob `*.css` returned 33319 bytes, truncated, mostly admin pages unrelated to chat.
- **Evidence:** result `full_output_bytes: 33319`, `context_truncated: true`.
- **Root cause (assumed):** no per-call `limit`; truncated output lists lines rather than per-file counts. Archive item `file-search-budget` added a `Next:` hint, but the preview here did not show it before cut-off.
- **Code locations:** file_search tool implementation and its `tool.json` hints (search `context_truncated`).
- **Proposed fix:** when output exceeds the budget, return per-file match counts first (so the caller narrows path/glob), and accept an optional `limit`. Alternative: guidance only.
- **Acceptance:** a fixture search over `web` with a common token returns under 8 KB with per-file counts and a `Next:` call.
- **Release lane:** Rust tool + test.
- **Pitfalls:** keep the existing `Next:` hint; do not drop matches silently.

## 2. browser_input: read-before-input rule not in the skill (report r3)

- **Status:** open
- **Category:** guidance gap
- **Symptom:** `browser_input` click on `.chat-panel-head` refused: "Read the current page (a region containing the target) before each input action". A prior `navigate`, `screenshot` and `measure` did not count.
- **Proposed fix:** state the rule in the browser_input skill and name the working call in the refusal (`browser_read` `action: "read"` with the same `selector`).
- **Acceptance:** refusal text contains the exact next call; skill mentions the rule.
- **Release lane:** live-file (skill) plus the refusal text.

## 3. browser_read script: `text` taken for the script body (report r5)

- **Status:** open
- **Category:** guidance gap
- **Symptom:** `browser_read` `action: "script"` with a JS body in `text` refused: "a script needs 1 to 20 steps".
- **Proposed fix:** the refusal shows the `steps` shape and lists the step actions; the skill gives one example.
- **Release lane:** refusal text + live-file skill.

## 4. Many one-call round trips (report r4)

- **Status:** open
- **Category:** token cost
- **Symptom:** 15+ tool calls, largely read → click → screenshot round trips in the browser.
- **Proposed fix:** document batching read+input+screenshot in one `browser_input` `steps` call (if supported) in the skill, or support it.
- **Release lane:** live-file skill (or Rust if unsupported).

## 5. build_work finish exposes fields it refuses (report r6)

- **Status:** open
- **Category:** guidance gap
- **Symptom:** `finish` with `summary` and `acceptance` refused: "finish takes broker_id and expected_inputs_sha256 ... and nothing else". The schema offers both fields.
- **Proposed fix:** the build_work skill shows the exact two-field finish call; `acceptance` docs say which action takes it.
- **Release lane:** live-file skill.

## 6. docs/improvements/README.md over the read budget (report r7)

- **Status:** open
- **Category:** token cost
- **Symptom:** reading the README (template + topics + archive list) returned 10846 bytes for 80 lines.
- **Proposed fix:** move the Archive list to `archive/README.md` so the template and open topics stay small.
- **Release lane:** live-file (docs).

---
Index: [docs/index.md](../index.md)
