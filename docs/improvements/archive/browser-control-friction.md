---
status: done
summary: Archived, done. Browser Control friction found while checking the app.
---

# Browser Control friction

Found 2026-12-06 in session "First User Bubble Positioning" while verifying the
first-bubble anchor fix (release job `40d36a47`) at phone and desktop widths.

## 1. The browser guidance never names the app's own address

- **Status:** done (tasks `browser-strict-sites`, `browser-sites-chat`): every site refusal lists the agent's
  allowed sites and names `request_site`; knowing an address never makes it openable (item 8).
  Done (task `browser-sites-chat`, user choice 2026-12-11 instead of a per-turn context
  line): `browser_read` `allowed_sites` lists the saved sites, sites approved for this chat
  and, signed in, the app pages, without starting a browser; the guidance says to call it
  before the first navigate.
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

- **Status:** done (task `browser-rename-startup`): renamed so the names say what they do:
  `viewport` is now `screen_size` (presets phone, tablet, desktop) and `emulate` is now
  `display_preferences` (dark mode, reduced motion). The old names are refused as unknown.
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

- **Status:** done (2026-12-07, releases `49e887e5`, `b2cf75ea`, `8470278d`): not an admin
  sign-in. The page was the test account ("Test (free)", `identity_verified: true`); the
  result's `user_id` names the browser's owner. Results now also carry `signed_in_as`
  (the account the page is signed in as) and `test_sign_in` (`none`/`active`/`ended: …`),
  and a lapsed test sign-in is refused instead of falling back to the caller.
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

- **Status:** done (task `browser-strict-sites`): the signed-in refusal names the working form
  (full address, `/app` route, no `#`); the `browser_read` skill states it. Signed in, `navigate`
  accepts the full app address with an `/app` route and query, no `#` fragment and no
  `/web/index.html`: `https://<origin>/app?tab=<page>` (agent pages:
  `/app?tab=agents&agent=<id>&agentView=abilities`). A relative URL is refused as signed
  out. An ordinary signed-in browser opens only the pages in
  `config/browser/browser-pages.json` (today only `session-metrics`); a `test_login`
  browser opens any page and `/api/v3/` route as the test account. Remaining fix: put the
  address form and that file in the `browser_read` skill and the refusal texts.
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

## 5. `test_login` and browser calls in one step race

- **Status:** done (task `browser-closeout`, user decision 2026-12-11): `test_login` sets a
  pending marker (`test_persona_pending:{sid}`, the run id) while it writes the sign-in, and a
  browser call of the same run that finds it waits up to 5 s for the sign-in instead of opening
  as the caller or ending it. The live test (chat `367e3886`) showed the navigate usually
  starts first, before the marker, and opened as the caller; task `browser-signin-step-wait`
  also waits while the run record's current step (`batch`) holds an unfinished `test_login`,
  which holds whichever call starts first. The guidance (sign in first) stays.
- **Category:** guidance gap / race
- **Symptom:** 2026-12-07, same session: `test_login` and a `browser_read` `navigate` sent in
  one model step ran concurrently. The navigate found the previous run's stored test
  sign-in, refused it (`test_sign_in_ended: belongs to another run`, before release
  `c4c5b41d` only a generic "Execution/InternalError") and deleted it. Sent in a later step,
  the same navigate opened as `test_free`.
- **Proposed fix:** the `test_login` result and the `browser_read` skill say: call
  `test_login` first and make browser calls in a later step, never in the same one;
  optionally make `persona_authority` wait briefly for a sign-in being written.
- **Acceptance:** guidance names the rule; or a same-step pair opens as the test account.
- **Release lane:** skill and tool result text (live/plugin); host code for the wait.

## 6. App rows have labels, not the selectors agents guess

- **Status:** done (`9ee939f8`, `browser_input` skill)
- **Category:** guidance gap
- **Symptom:** same session: three `browser_input` clicks failed on guessed selectors
  (`.ac-category-summary`, `#g-core`, `[data-register-for="g-core"]`) on the agent
  Abilities page. `measure` showed the rows are buttons labelled "Open <ability>" and group
  rows carry `data-register-for`; `button[aria-label="Open Task Progress"]` worked.
- **Proposed fix:** the `browser_input` skill says to `measure` a broad selector first and
  click by `aria-label` (subpage rows are "Open <name>").
- **Acceptance:** the skill line exists.
- **Release lane:** skill (live file).

## 7. A new sign-in on an open browser fails to start; pages lost between calls

- **Status:** done, verified live 2026-12-11 (test chat `aa9c662a`: two `test_login` switches, no startup failure or crash, width kept at 390; tasks `browser-restart-wait`, `browser-session-handoff`). `browser-restart-wait` ended the startup failures, but 3 of 3 sign-in switches then failed once as `browser_crashed` (live test 2026-12-11)
- **Category:** bug
- **Symptom:** 2026-12-07, same session: with a browser open, a `test_login` (new cookie)
  followed by `navigate` often failed `browser_startup_failed`; closing the browser first
  avoided it. Some calls in a later step found a blank `/app` page (browser restarted).
- **Suspected cause (unconfirmed, no worker logs):** `kill` in
  `crates/modules/worker/src/browser/service.rs` sent SIGTERM, quit the driver and removed
  the profile without waiting for Chrome to exit; the restart reused the same profile folder
  at once. `005695c0` saves the leader pid, waits up to 3 s for the process group to exit,
  then SIGKILLs it.
- **To verify:** with a test-account browser open on an app page, call `test_login` again,
  then in a later step `navigate` and `read`; repeat three times. Pass: no
  `browser_startup_failed`, and the page is kept between steps.
- **Done (task `browser-rename-startup`):** startup and sign-in failures now name the failed
  step in `failed_step` and the output (for example `launch driver`, `driver did not answer in
  15 s`, `open Chromium session`, `app sign-in`). Was: `Fault::Startup` and `Fault::Authentication` carried no cause, so a failure
  cannot be told apart from the result; name the stage (launch, identity check) in the
  result without secrets.
- **Cause found (task `browser-restart-wait`):** `005695c0` waited on the driver's process
  group, but chromedriver and Chromium run in the browser session process's group (it calls
  `setsid`), so the check found no such group and returned at once; the old Chromium was
  still using the profile when the new one started there. `kill` now waits up to 3 s for
  every process started with `--user-data-dir=<profile>` (found through `/proc`) to exit,
  then SIGKILLs them. Waiting and then forcing frees the old browser's memory before the new
  one starts; a fresh folder per start would leave two browsers running.
- **Also fixed:** a restart (new account, sites or agent) keeps the chosen `screen_size` and
  `display_preferences`; they are applied again on the next navigate or capture.
- **Real cause (task `browser-session-handoff`, process trace 2026-12-11):** a sign-in
  change pins the chat to a new browser session process (`pool.rs` `authority`). With the
  browser container (`settings.host`), `terminate` only closed the connection and the new
  process started at once; when the old one exited about 2 s later its cleanup removed the
  chat's `chrome` profile folder, which the new browser was using, and it died. Now the host
  closes its side only after the old process is gone, and the worker waits for that (at most
  15 s) before starting the new one. The worker also keeps each chat's last `screen_size`
  and `display_preferences` and replays them into the new process (the `browser-restart-wait`
  carry only worked inside one process).
- **Release lane:** Rust (worker).

## 8. The browser opens addresses nobody allowed or approved (security)

- **Status:** done (task `browser-strict-sites`, user decision 2026-12-10): only the agent's
  allowed sites open, plus sites approved with `request_site` for this conversation while that
  tool is on; an empty list opens nothing; the app's own address needs an entry too (no
  sign-in or test sign-in otherwise). Lists are read on every browser call.
- **Category:** security
- **Symptom:** on 2026-12-09 (session `e46ddf96-d48b-483c-aa23-3a243be9f2e3`) the agent read the
  app origin `https://dev.webagent.live/` out of item 1 of this file and passed it straight to
  `browser_read` `navigate` (`/app?tab=session-metrics`, `signed_in: true`). It opened signed in as
  `admin`. The address came from neither the agent's allowed site list nor a user approval through
  `request_site`; the only gate it met was the app page list in `config/browser/browser-pages.json`
  (`tab=chat` was refused, `tab=session-metrics` opened).
- **Required behaviour (user decision):** a browser tool may open only an address that is (a) on
  the allowed URL list or (b) approved by the user through `request_site`. Any other address,
  including one the agent learned from a file, a page, a tool result or its own guidance, is
  refused inside the browser tools before the browser loads it. This covers `navigate`, `script`
  navigate steps and clicks or redirects that leave the allowed set (the existing "click that
  reaches a closed page closes the browser" rule extends to every address).
- **Root cause (assumed, verify):** the app's own origin is treated as implicitly allowed whenever
  `sign_in_app` is on, so `browser-pages.json` is checked but the site allow-list and approvals are
  not. Unverified: whether public sites outside the allow-list are also reachable.
- **Code locations:** the `browser_read`/`browser_input` navigation gate (Browser Control ability,
  search `Navigate needs a full http or https URL` and `This app page is closed to agent
  browsers`); `config/browser/browser-pages.json`; the `request_site` approval store.
- **Proposed fix:** one shared check before every load: address origin must be in the allow-list or
  have a live `request_site` approval for this user; the app origin needs its own explicit
  allow-list entry (then `browser-pages.json` narrows pages within it). Refusal text names
  `request_site` as the next step. Alternative: drop the app origin from the browser entirely and
  verify UI only through broker UI tests.
- **Acceptance:** with the app origin not allowed and not approved, `navigate` to
  `https://dev.webagent.live/app?tab=session-metrics` is refused and names `request_site`; after
  the user approves it, the same call opens. A test covers navigate, script navigate and a click
  that redirects to an unapproved origin.
- **Release lane:** browser ability source (broker task with tests); guidance text in the same patch.
- **Pitfalls:** item 1 proposes naming the app address in guidance; that must not by itself make the
  address openable. Do not weaken the page list in `browser-pages.json`.

## 9. The agent browser cannot check the chat at phone width

- **Status:** done, verified live 2026-12-11 (test chat `f032f581`: signed in as the owner at `phone`, `/app?tab=chat` opened at 390 px with the message box visible; tasks `browser-sites-chat`, `browser-viewport-first`): `{"tab":"chat"}` added to
  `browser-pages.json`; at `screen_size` `phone`, `/app?tab=chat` opens this conversation's
  chat page (the session id is forced to the browser's own). `main` is accepted as a route
  parameter (the shell sets it when moving to the chat page). Found and fixed on the way: the
  after-action page check ignored the `#` route the shell navigates by, so a click from an
  allowed page to Builds or Host Admin was not caught; the `#` route must now be the page the
  address names or the chat.
- **Live test 2026-12-11:** at `phone`, the signed-in `/app?tab=chat` landed on `#/sessions`
  and was closed: `navigate` applied the screen size only after the page loaded, so the app
  chose its desktop layout. Task `browser-viewport-first` applies it before the load as well.
  Under a test account the chat opened at 390 px.
- **Category:** verification gap
- **Symptom:** most use is on phones, but the agent browser cannot show the chat panel at
  phone width. `tab=chat` is refused (it is not in `config/browser/browser-pages.json`), and on
  `tab=session-metrics` at a 390 px viewport the chat composer is not rendered. Chat UI
  changes can therefore only be checked at desktop width (the panel is a fixed 288 px there),
  or not at all.
- **Evidence:** 2026-12-09, context-summary panel work. The s5 checks ran at 1280×900 only.
  Releases `1cd851c5`, `c7956ed5`, `4db1220f` and `2069e9b0` shipped with no browser check and
  wait on the user's phone.
- **Proposed fix:** allow a read-only chat view for the agent browser (for example
  `tab=chat` scoped to the current conversation or to the `test_login` account) in
  `browser-pages.json`, and document the phone address in the guidance. Alternative: a
  components-gallery page that renders chat controls standalone (see
  `stale-base-and-closed-gallery`).
- **Acceptance:** at the `phone` preset, an agent opens the chat, opens Chat options →
  Context, and measures `.context-panel-foot`.
- **Release lane:** live file (`browser-pages.json`) plus guidance; the route check is in browser ability source if needed.
- **Pitfalls:** this must respect item 8 (allowed or approved addresses only) and must never
  expose other users' conversations.

## 10. Follow-ups from the 2026-12-11 live tests

- **Status:** done, verified live 2026-12-11 (test chat `7e17d44f`): `allowed_sites` listed the sites; a whole-page read returned `areas` (for example `#sidebar`); a click from Session Metrics that reached `#/admin/functions` closed the browser with `browser_page_blocked`; the Components page opened at 390×844 and 1280×900 with no overflow; `load_skill` loaded `webagent_browser_read`.
- **Crash forgot the screen size:** `browser_crashed` now also closes the session process
  (`closed: true`), so the next call starts a fresh one that the pool sets to the chat's last
  `screen_size` and `display_preferences`; the message says so.
- **Whole-page reads:** a `read` without a selector of an app page returned 13,000+
  characters and was cut off. It now also returns `areas` (up to 12 landmarks and labelled
  regions, each with a selector and text length); the text itself is unchanged.
- **`load_skill` refused `webagent_browser_read`:** models add the `webagent_` prefix some tool
  lists show; `load_skill` now strips it before looking the tool up.

## 11. Clearer refusals (2026-12-11 live test)

- **Status:** done (task `browser-closeout`). "Target is not in the region last read" now names
  the target and the region last read; a click or typing that reaches a closed app page names
  the element used (tag, label, selector) before the page-blocked reason.

Back to the [improvements list](../README.md).

## Completion

Completed 2026-12-11. Items 1-11 done (item 5 by the same-step test sign-in wait). Releases: 1818efb, 58711b2, 5a3ed6b, a286c41, 9ebd212, 8aae4f9, eb03d2e, 8aabd1a, 1921aa5; verified live in test chats aa9c662a, f032f581, 7e17d44f and 2e4596e5.
