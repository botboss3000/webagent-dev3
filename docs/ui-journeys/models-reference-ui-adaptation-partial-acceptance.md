---
title: "Models reference UI adaptation — partial acceptance, 2026-10-03"
status: living (route registry)
summary: "Models reference UI adaptation — partial acceptance, 2026-10-03, a part of UI journeys"
index: false
---

# Models reference UI adaptation — partial acceptance, 2026-10-03

Part of [UI journeys](../ui-journeys.md).

Source changes: `ui/main-panel/agents/pages/model-table.js`,
`ui/shared/model-row-ordering.js` and `ui/shell/app.css` (legacy form styles scoped
away from the reference-style mount). No Rust changes or service recreation were
performed for this adaptation. Unrelated checkout edits were preserved.

Authenticated server-browser checks at `https://dev.webagent.live` used the
existing disposable agent `agent-523bff26b77d25c5c61b2bb2f47f2498`.
Model creation, Standard assignment, inline rename, keyboard roster ordering,
backup linking and unlinking were exercised; rename, order, role and linked
backup survived reload. Unlink retained the backup model and connection.
Empty DeepSeek key submission visibly returned
“Invalid API key: use 8–512 printable non-space characters”. No credentials
were supplied and no provider workload was executed.
The final dropdown edit was checked after navigation: open and Escape-close
both succeeded on an authenticated page at `agentView=agent-models&verify=lifecycle-final`.

Synthetic pointer ordering also survived reload at `verify=pointer-persist`;
this does not establish physical touch-device behavior.

This is not full reference-file parity or complete acceptance.
Detached browser checks additionally verified view-only role disabling, hidden
add controls, absent owner-only credentials, mount clearing on destroy, and a
delayed reload resolving after destroy without repopulating the mount. These
mocked checks are not live cross-account authorization acceptance.

Mobile layout, both-theme visual comparison,
live read-only/ownership regression journeys remain to be verified.
A read-only authenticated session API check confirmed the open conversation
`f4eaf62b-a242-440c-8bb0-f946101a2db5` remained bound to `shared_default`
while Models configured the disposable agent. This is a pinning regression
observation, not a provider execution test. Reference files are retained: discovery, usage/pricing,
account defaults, credential library, extra providers/endpoints and prompt
injections remain unported. Do not remove partially adapted reference files.

Final CSS navigation at `verify=css-final` displayed expanded model details
with no horizontal overflow at the desktop viewport. Post-change light-theme
roster assertion at `verify=closeout-2` also had no horizontal overflow.
Screenshots were captured; full visual reference comparison and mobile
acceptance remain open.
