# Browser Control friction

Found 2026-12-06 in session "First User Bubble Positioning" while verifying the
first-bubble anchor fix (release job `40d36a47`) at phone and desktop widths.

## 1. The browser guidance never names the app's own address

- **Status:** open
- **Category:** guidance gap
- **Symptom:** to check the app, the agent had to guess its URL. `navigate` to
  `http://localhost/` is refused ("Private and internal addresses are not
  allowed") and a bare `/` is refused ("Navigate needs a full http or https URL").
  The user had to say the app is `https://dev.webagent.live/`.
- **Evidence:** the two refusals above; the `browser_read` skill says "The WebAgent
  app opens signed in only when enabled" but gives no origin, and no config file
  the agent can read names it.
- **Root cause:** the app origin is known to the server (`signs_in(args, origin, …)`
  in `crates/modules/browser/src/lib.rs`) but is never shown to the agent.
- **Code locations:** `abilities/Web/browser_control/tools/browser_read/` skill and
  `tool.json` hints; the `navigate` refusal text for relative URLs.
- **Proposed fix:** make the relative-URL refusal name the app origin ("use
  https://<origin>/..."), or accept a path starting with `/` as the app's own
  origin. Alternative: insert the origin into the skill text at load time.
- **Acceptance:** `navigate` with `url: "/"` either opens the app or its refusal
  names the full working URL.
- **Release lane:** refusal text is Rust (full release); a skill-only change is a live file.
- **Pitfalls:** never resolve relative URLs against an arbitrary site; only the app origin.

## 2. `emulate` and `viewport` are easy to confuse

- **Status:** open
- **Category:** tool refusal / guidance
- **Symptom:** the agent called `emulate` with a phone preset; size presets
  belong to `viewport`. One wasted call.
- **Evidence:** in this session, `emulate` was called with a phone size and refused;
  `viewport` with `preset: "phone"` then worked.
- **Proposed fix:** the `emulate` refusal for `preset` names `viewport` as the
  working call (tool.json hint), not just the unknown argument.
- **Acceptance:** `emulate` with `preset` is refused with text containing
  `action: "viewport"`.
- **Release lane:** live file (`tool.json` hints).

## 3. Browser opened as admin after `test_login`

- **Status:** open
- **Category:** bug (needs reproduction)
- **Symptom:** after Diagnostics `test_login` with tier `free` (account
  `test_free`), navigating to `https://dev.webagent.live/` showed the app signed in
  as `admin`, on `/app?tab=session-metrics&session_id=88850abe-…`.
- **Unknowns:** whether the test session cookie was dropped on navigation, or the
  app-sign-in path overrides a test login. Not reproduced a second time.
- **Code locations:** `signs_in()` in `crates/modules/browser/src/lib.rs`; the
  `test_login` handler (Diagnostics ability).
- **Proposed fix:** first reproduce: `test_login` free, `navigate` app root, read the
  account menu. If it shows admin, make the test login win over the app sign-in
  for that browser until `close`.
- **Acceptance:** after `test_login` free, the app shows `test_free` and admin
  pages are refused.
- **Release lane:** Rust (full release).
- **Pitfalls:** security-relevant: a test as a lower tier that silently runs as
  admin proves nothing about that tier's access.

## 4. Signed-in navigate refuses every form of the app address

- **Status:** open
- **Category:** bug / guidance gap
- **Symptom:** on 2026-12-07 (session "Mobile Swipe Navigation and URLs", verifying
  release `b74f81be` at phone width) `browser_read` `navigate` with `signed_in: true`
  was refused for every address tried, so the release could not be checked live:
  - `https://dev.webagent.live/web/index.html#/wiki` → "Only exact relative
    development routes are supported"
  - `/web/index.html#/wiki` and `/#/wiki` → "Navigate needs a full http or https URL"
- **Evidence:** the two refusals contradict each other: the signed-in path wants a
  relative route, the URL parser wants an absolute one. Unknown: which "exact relative
  development routes" are accepted (a list, a prefix, hash routes or not).
- **Code locations:** the signed-in navigate check near `signs_in()` in
  `crates/modules/browser/src/lib.rs`; `browser_read` skill and `tool.json` hints.
- **Proposed fix:** first find the accepted route form and state it in the refusal
  ("use url: \"https://<origin>/<route>\" with one of: …"); accept hash routes of the
  shell (`/web/index.html#/<route>`) if they are allowed pages. Extends item 1.
- **Acceptance:** a signed-in `navigate` to the app's Wiki page at phone width opens
  it, or its refusal names a URL that then works.
- **Release lane:** Rust (full release) for the check; skill text is a live file.
- **Pitfalls:** keep the closed pages (settings, Administrator, Builds, Host Admin) closed.

Back to the [improvements list](README.md).
