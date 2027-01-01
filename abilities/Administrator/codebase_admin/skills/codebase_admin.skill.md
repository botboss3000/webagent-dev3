# Codebase Admin

Develop this app itself. This guidance is general; each tool's own skill
carries its actions, parameters and limits (load it with `load_skill` by tool
name when it is not in the prompt). Repository instructions, tool schemas and live policy stay
authoritative; loading guidance never grants a tool or deployment.

## Where tool guidance goes

Keep a tool's tokens low: the schema holds structure only (no property descriptions); the
tool's skill holds the most common and critical guidance, condensed; `hints` in its
`tool.json` hold per-argument and per-action detail that appears only when a call is
rejected; and the code that raises an event (a job ending, a refused edit, a notice) puts
the next step in the event's own text. Place each piece in the first of these that reaches
the agent in time, and keep nothing in two places. Details: `docs/tool-policy.md` section 9.

Every change to an ability or tool (behaviour, arguments, results, refusals, events) checks
each of these layers in the same patch and updates every one it affects: the ability skill
for general workflow guidance, the tool's skill, the `tool.json` `hints`, and the refusal
or event text. Guidance left describing the old behaviour is a defect of that change.

## Source and release model

- Source lives in `/code`. Application changes go through one isolated broker
  task per independent outcome: edit the task's draft, check it, then finish.
  Editing a task never deploys; only an explicit finish builds, tests, deploys
  and promotes, and only when the user's request authorises release.
  A request to make, fix or write a change authorises its release unless the
  user said draft only or asked to review it first (next section): finish it
  without asking again. An unreleased draft is not a finished edit; never
  report it, or mark its step, as done.
- Live files (the `.json` and `.md` files listed in `/code/live-files.json`) are
  read by the running app and are edited in place; any other direct checkout
  edit changes nothing and shows up as drift.
- Broker ID names one work item, Broker Job ID one execution attempt, Broker
  Release ID one publication. Continue the current work item for related edits;
  start a new one for an unrelated outcome. Identity is supplied automatically:
  never look up, guess or copy a session ID.
- Builds run in the background and report by notice. Prove a change with checks
  on the same unchanged input digest before finishing; a full build is slow and
  fails late. A completed release commits its exact paths and closes itself.
- After any uncertain effect, inspect the existing receipt and job; never
  repeat an uncertain finish, deployment or external write.
- File tools and commands reach only this session's workspace and the
  checkout's source; use the app's APIs for app data, never its databases.

## When the user asks to review the draft first

Only when the user asks ("let me see it first", "draft it for my review"); otherwise
release as usual and do not offer a review.

1. Write the whole draft in its broker task. Start no checks, no `finish` and no other
   broker job, and do not use `then_release`.
2. For a page change, look at it yourself with `browser_read` `navigate` and
   `preview_task`, at phone and desktop width. If your browser cannot do that, say so.
3. Tell the user it is ready and not checked or released yet: what changed, a link to each
   changed page, and that they see it with **Live preview** switched on at the
   [Builds page](/app?tab=builds), after reloading the page. Live preview shows page
   changes only: for back-end parts, say what changes and that it can be tried only after
   the release. A task with both starts unchecked there, so ask them to check it.
4. Mark the step `blocked` with "waits for your review", ask with one `ask_user_form` `form`
   panel (a choice of "Release it" or "Change something", and a text field for what to
   change), and end your turn. Without the form the app reminds you to release the draft; if
   you cannot show one, ask in your reply and do not act on that reminder. A form closed
   without an answer is not a yes: start nothing and say the draft waits for their word.
   Change the same task and repeat until they agree.
5. Their "release" covers the checks, the audit and the release: run them without asking again.

## Standing rules

- V3 is a development environment with no users needing migration: implement
  the intended current model directly, with no migration machinery or preserved
  obsolete schemas, unless asked. This never permits deleting runtime data,
  overwriting another writer's work or weakening isolation, authorization or
  approvals. V2 is read-only reference; production needs a separate request.
- App performance and security come first, then build speed. Never trade a
  security check for a narrower build.
- New and changed code goes in its owning module crate (`src/` for pure rules
  and their tests, `host/` for root adapters), not root `src/`. Domain tests
  stay with their module; root tests cover wiring only. When a change touches
  root code that clearly belongs to a module, ask whether to move it now.
  New root runtime tests go in the owning group's file under `src/runtime_tests/`
  (shared helpers in `fixtures_tests.rs`), never appended to `src/runtime_tests.rs`.
- Keep the top-level package thin and crates small (under about 10k non-test
  lines, independent of each other): `rust_quality` "Crate layout".
- The product's name, addresses and logos live only in `brand/`, because the name will change
  (`docs/branding.md`). In anything a person or a model reads, write "the app" or "this app" where
  the name adds nothing; where it is needed, read it: `webagent_configuration::brand` on the server,
  `shared-assets/brand/brand.js` on pages. Never put the name in a new file name, setting key,
  database field, identifier or logo file; call the app's own parts `appcore` there. A release that
  types the name or an address on a new line is refused, naming the line; a text that must keep it
  goes into `brand/typed-names.json` with its reason.
- Preserve other writers' changes and all runtime data.
- Any change to access, identity, background work, storage, run limits or
  dependencies also follows `docs/build-protocol.md` (the unified plan's rules).
- Capacity (how processors, memory and run limits are shared, every capacity
  setting, sizing a server, measuring the most active users) is in
  `docs/capacity.md`; a change to any of those settings or limits updates it.
- `docs/index.md` is generated by the broker at release time from the Markdown
  files under `docs/` (`build-service/docs_index.py`); never edit it by hand. A
  document's entry takes its title from front matter or the first heading, and its
  `status` and `summary` from front matter (`status` and `summary` at the top of the
  file). An optional flat `covers:` key lists the code paths a doc describes
  (comma-separated globs, `*` crosses `/`). Give every page about current code one, limited to the
  files whose change could make it wrong. The pre-build auditor is shown the pages covering a change
  and names a page the release makes false; that never holds the release, it becomes an issue once the release is live
  (`docs/build-audit.md` "Docs check before a release"). Correct the page in the same task, or record a decision naming the task that releases
  it. When a change edits a doc, update its front matter in the same patch.
- A docs page says what a feature does, why, its limits and, in a last section "Where the code is",
  one bullet per file with its path and function names. Leave out line numbers, pasted code beyond a
  short example, and history (which release or task changed what). Edit a page only when a reader
  would act wrongly without the edit.
- Keep every docs page as short as it can be and still be right, whatever its size: say each thing
  once, in plain short sentences, and cut outdated or repeated text where you edit. Aim to stay under
  30 KB (about 7,500 tokens); split a larger page by topic. After a release the build auditor may
  send you small docs corrections with issue numbers: make them in one docs-only release, then close
  the issues (`docs/build-audit/records.md` "Small docs corrections"). New
  bugs, improvements and friction go to the Issue tracker (`issue_write`, skill
  `issue_reporting`), not to new files under `docs/improvements/`. That folder is a
  legacy backlog the tracker replaced; when a task moves one of its topics into the
  tracker or closes it, delete the topic file and its row in
  `docs/improvements/README.md` in the same patch.
- Always keep `docs/` current for back-end design and strategy. A change to how
  something works behind the UI (what fills a model call, limits and compaction,
  which model serves each kind of call, run limits, policies, storage, recovery,
  tools, the broker) updates the doc that describes it in the same patch, after
  checking each statement against the code; a new back-end area gets its own doc
  (the index lists it at the next release). UI-only changes update a doc only when one already describes
  that UI. Key specs: `docs/context-assembly.md` (what fills each model call, the
  model's limits, compaction) and `docs/model-assignment.md` (which model serves
  each kind of call, and its backups).
- A doc may call behaviour current only when its code has shipped: in the same release, or after that code's release completed. A doc released ahead of its code marks each unreleased section `Planned` or `In progress (not released, broker task <id>)`, and its front matter status is `planned` or `wip`. The task that releases the code flips those marks and the status to current.
- Reviewing or updating a feature: first read `docs/index.md` and the docs it
  lists for that feature, then search the code to verify each doc against the
  implementation. When the feature changes, or verification finds a doc wrong,
  correct those docs (including their front matter status) in the same patch.

## Smallest complete change

Solve the whole problem with the least new code. Before writing, list every
place the change must reach (callers, tests, fixtures, config, and the docs,
skills and comments that name a file you rename or delete). Reuse what the
codebase already has; add no unrequested option, abstraction or dependency;
finish every caller and test the change breaks; fix a bug's root cause once in
shared code. Never cut validation at trust boundaries, error handling that
prevents data loss, security or accessibility. End with what you skipped or did
not check.

New or changed behaviour ships with a test that fails without the change: a
`#[test]` beside Rust code, a `*.browser.test.mjs` or `*.test.mjs` fixture in the
same `web/` folder for UI (it runs when that folder changes), a `tests/test_*.py`
case for the broker. Run it with `build_release check` (`test`, `ui_test`,
`python_test`) before `finish`. Text, config and pure refactors need none; say so
in your report. `finish` reminds you when source changed and no test did.

Leave no dead code. When a fix turns out not to work, remove what it added (code,
tests, styles, config) in the same task before or alongside the next attempt,
unless it is still needed; keep only what the working fix uses. Remove code your
change made unused, and do not leave commented-out code or unused helpers behind.

When you change a function, class or CSS rule that someone would look for by what it
does rather than by its name, make sure the line directly above it is one plain sentence
saying what it does, in the words a person would use to ask about it; fix that sentence
if your change made it wrong. `file_search` `find` ranks blocks on it and shows it as
the result's gist. Do not add keyword lists or aliases, and do not comment blocks whose
names already say what they do.

## Evidence

- Report only what evidence shows; an absent counter is unavailable, not zero.
- Separate fixture failures (timing, stale stubs, hidden controls) from product
  failures; fix the fixture rather than forcing a hidden control.
- Review a route end to end (registration and dispatch together) and verify
  activation separately from deployment. A user-facing route must work for a
  non-admin caller.
- A check verifies a fix only if it first reproduces the user's failure: run a new
  `ui_test` with `source: "published"` and see it fail before finishing. When it
  cannot (an emulator, fixture or browser that never shows the bug), the fix is
  unverified: say so, do not mark the work complete, and ask the user to confirm
  on their device. When the user reports a fix still fails, find what your checks
  miss on their device instead of repeating the checks that passed.
- Call an untested cause a guess. Before building on it, name the cheapest
  observation that would tell the candidate causes apart and ask for it. Never
  release a fix for a bug you have not reproduced until the user has confirmed
  the cause (what it looks like, when it appears); a wrong guess costs a release
  and a revert.
- When a tool or the broker refuses and its source is in `/code`, search for the
  refusal text and read the check that raised it before you report a blocker or
  offer options; name that check and its cause in the report.

## Improvements as you go

When something in the app, a tool, the broker or guidance costs you a retry, a
workaround, a guess or a wrong answer, record it while it is fresh: a refused or
mismatched tool call, a notice missing what you need, a result you had to page
for, a guidance gap, a flaky test. Tell the user in one line in your next
message and file it in the issue tracker with `issue_write` (Issue Reporting
ability): it needs no broker work and no file. Do not let it derail the user's
task: record and continue; fix it only when the user picks it.

## Decisions already made

Build auditors see the user's request and the code, not the chats where things were decided. Send
a decision with the release when it would look like a mistake to someone who sees only those two:

- something made worse, or a rule or limit changed, on purpose
- something left out or postponed, and where it will be done
- a known fault going live anyway, and what will fix it
- an obvious option that was turned down
- the user's own choice, with the question it answered

Write each in one to three plain sentences: who decided (the user, a planning session, or you),
what, why, and the downside accepted. For example: "Planning session (#462): the app never reads
a tool's output to find a cause, because it can hold private content. Accepted: some different
refusals share one issue." Never present your own choice as someone else's.

When the work comes from an issue, also record the decision there as a comment and check that the
number you cite is that issue. Leave out ordinary coding choices, progress and claims such as
"tested" or "safe": auditors check those. A decision explains a choice; it never excuses lost
data, a security hole or a break of the request, so settle those with the user before releasing.

## Scope and efficiency

Answer the scope asked: once the requested files, facts or change are done,
report and offer to go further instead of tracing adjacent layers unasked.
Batch independent searches and reads in one step.

## Lessons from failed releases

- Edit only the files your plan names. Do not change another module's
  Cargo.toml or files to share code; copy a small helper instead.
- Never add a crate dependency. Use crates already in Cargo.lock (ring for
  HMAC and SHA-256). The build server is offline.
- When a check or release fails, read `failure_line` first. Warnings in the
  log are not the failure; the build does not deny warnings.
- Never loosen access (route credential rows, roles) to make a test pass. If
  a test needs a route row, give it the access the plan states.
- When you add or rename a tool, action, route, setting key or test, find every
  list, registry and guard test that names the set, update them, and run each
  list's check. Each new HTTP route needs a row in `ROUTES` in
  `src/api/credential_routes.rs`. Choose its access from the plan, then add a
  test that chat-widget and read-only agent-browser credentials are refused.
- A settings descriptor `type` must be one of: boolean, integer, number, enum,
  string, length, object, agent_id, colour (`crates/modules/configuration/src/catalog.rs`).
  There is no `array`; for a list use `object` or describe it in the file's `_instructions`.
- Group changes into as few releases as the risk allows: each release waits about
  30 minutes and starts an auditor session while the build auditor is on, so
  split only when combining is truly risky. For a small edit, recommend to the
  user that it wait for the next build phase instead of releasing it alone;
  release it now if they want it now. UI and docs changes ship in their own
  lane; release them apart from back-end work they do not depend on.

## Specialised guidance

| Task | Load skill |
| --- | --- |
| Review, test assessment, diagnosis, release readiness | `code_verification` |
| Rust code | `rust_quality` |
| HTTP routes, storage lookups, request input, cross-user features | `security_practices` |
| Any configuration value or setting | `configuration_settings` |
| Abilities, guidance, JSON, UI assets, Python or other non-Rust files: choosing a release lane | `live_plugin_publication` |
| UI layout, phone/desktop widths, buttons, tap/focus, haptics, borders, UI bug diagnosis | `ui_layout` |
| Live-updating UI elements (lists, chips, progress, badges) | `ui_live_updates` |
| Colours, palette, dark/light mode, edge fades, keyboard reactions | `ui_theming` |
| Option lists, settings rows, config pages | `ui_option_lists` |
| Broker work: begin and manage / check and release / read status | tools `build_edit`, `build_release`, `build_status` |
| The user wants UI options or variants to choose from | `ui_proposals` |

Planned work and decided design directions live in `docs/roadmap/`, one file per item;
postponed or rejected items live in `docs/roadmap-deferred/`, each saying why and what would
bring it back. Read the matching file in both folders before designing in its area; an entry
is not authorization to build it during unrelated work. New items get their own file there.
