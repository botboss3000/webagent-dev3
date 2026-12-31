---
title: "The owner's catalog switch"
status: living
summary: "The owner's catalog switch, a part of Model assignment"
index: false
covers: crates/modules/models/src/selection.rs, crates/modules/models/src/catalog_switch.rs
---

# The owner's catalog switch

Part of [Model assignment](../model-assignment.md).

Whether an agent may use catalog models is its **owner's** property, whoever chats (on the built-in
Designer, that of the person it works for): `LiveAccess::owner_catalog`, always allowed for an
administrator, else the administrator's own setting for the account (`catalog_models`), else, once
billing is connected, billing's switch, else the tier's `owner_limits.catalog_models`
(`config/access/policy.json`; Free: false). The full order, the pause while billing makes no progress
and who pays are in [billing.md](../billing.md). `catalog_switch.rs` asks it and holds the texts.

- **Covered:** every platform entry except the self-hosted ones (`Transport::Local`). The owner's
  own connected models are never covered, except on the built-in Designer once billing charges:
  there they are refused to everyone who is not an administrator, wherever a plan holds them.
- **For administrators only:** a catalog model marked so, and every bridge model once billing charges, is
  refused with `AdminsOnly` before the switch is asked, whatever the payer has, for pictures as for replies
  ([billing.md](../billing.md#models-for-administrators-only)). It is the model that is closed, not the
  catalog, so any other model of the plan may take over, catalog ones included.
- **Asked at every new model call,** where its credential is read: `Runtime::tokens_for` (replies,
  summaries, run status, naming, guards, Scout, Helper, Manager, images, voice) and
  `platform_dispatch_tokens` (`decide_with_jev`). Never where a run's right to go on is checked
  (`run_candidate`): tools of an answer already received still run, approval cards can still be
  answered and runs still recover. An answer that arrives after the switch went off is used.
  Changing the switch alone does not raise the account's access revision, for the same reason.
- **Picking models** (`pin_model_plan`): refused models are left out of the pinned plan, so the next
  allowed backup answers. With none left the plan's `stand_ins` do (`selection.rs`): the job's own
  appointment, its defaults, then any other own or self-hosted model on the agent's list that can
  do the job, so a model the owner just connected answers before it is appointed, also in a chat
  that had picked a catalog model and for its compactions. An own model without a saved key or
  finished sign-in is passed over. The saved order and the chat's pick are not changed.
  With none left a message is refused before it is saved or replaces a stopped run of its chat,
  which stays ready to resume.
- **Effort:** in a chat that picked the refused model, a stand-in uses its own default effort, not
  the one chosen for that model. In a chat on "Mode default" the chosen effort belongs to the mode
  and stays, as when the owner changes the mode's model; the composer shows it with the stand-in.
- **`decide_with_jev`** asks only the appointed Decision model, never a backup or stand-in: while the
  switch refuses that model the tool returns the refusal, also with an own TypeSafe model on the
  agent's list. The owner appoints that one to use it.
- **Automations:** a due time whose message is refused this way ends with the neutral sentence, shown as the
  automation's last error until a later one starts, and is not tried again. The automation keeps its
  later times and Run now; a one-time automation has none and is paused, and Resume runs it.
  When the switch refuses the run after it started, the run waits as below: the automation shows no
  error, and its later times wait until that run goes on or is cancelled.
- **Background notices** (sub-agents, builds, background calls, answers to requests) are stored in
  the chat with the second text below as their reason and start no run; the agent reads them in its
  next run. While the chat has an unfinished run they wait, not shown yet, until the agent has a
  model again or that run ends (docs/session-messaging.md).
- **Runs paused at a daily limit** are not tried again every hour: the first refused automatic
  Resume makes them wait for the switch like the runs below.
- **During a run** (`catalog_stop` in `failure.rs`): the run moves to the next own model of its plan.
  An own model refused on the built-in Designer gives way to the next catalog entry instead.
  With none it waits ("A run that waits" below), and so does a refused summary: when every call of it
  that failed was refused, whatever its earlier blocks answered. No retry is used up
  and no provider fault is reported. Resume picks the models again. A run that waits while tools of a
  received answer are left resumes on the plan it had, runs them, and is refused only at its next
  model call.
- **Guard:** a refused model gives way to the guard's next one (its backups, then the default text
  model), then to the models the run answers with. With none, the call waits for the person's
  approval, and its card says no model is available for the safety check.
- **Offering and saving:** the composer's model list, a new agent's first model and adoption leave
  out or refuse catalog models, and single ones closed to the owner. The Model page still names the ones to the
  payer that Plus or credit would open. A saved roster keeps the ones it has but takes no new ones. These
  choices ask only whether the plan and balance include catalog models, not whether billing is away
  right now, so a pause takes no model from an agent.

## A run that waits

A run left without a model is `paused` and continues by itself once its payer's catalog models may
run again (`crates/modules/engine/src/balance_wait.rs`):

- **The mark** `run.balance_wait` holds the wait's number, when it began, the reason and whether the
  person it runs for pays. The number never repeats within a run. The same wait is a row in
  `balance_waits` (`app.db`: run, chat owner, payer, agent, number, time), written before the run is
  saved. Both hold ids, never text.
- **The pass** runs with the API's minute jobs (`resume_waiting_runs` in `src/access_jobs.rs`). It asks
  the switch once for each payer with waiting runs, then continues their oldest runs in turns, at
  most 100 in one pass, through the ordinary Resume with the request id `balance-resume-<number>`.
  That id is refused unless the run still waits under this number, so a run continues once, also after
  a crash between the Resume and the removal of its row.
- **As whom:** the person the run is for, a guest or someone in a shared chat too. Whoever may no
  longer use the agent or the chat is not continued: the row is removed and the run stays paused.
- **24 hours.** After that the row is removed and only a person continues the run, with Resume.
- **It does not wait** when no balance helps (`AdminsOnly`: only models closed to the payer are left; on
  the Designer also a model its owner connected while catalog models are allowed), while a tool's effect is uncertain, or as one tool call of an
  outside agent: it stops. A hidden Designer run ends as failed. A run that already waits is looked at
  again after each change of the catalog, and stops when only closed models are left.
- **Until then:** Stop in the chat's notice, a typed stop, Stop everything and the end of a parent run
  cancel it. A message that the switch, a message limit or the daily calls refuse leaves it waiting;
  one that is accepted replaces it.
- A Resume that is refused leaves it waiting under the same number; the pass tries again after 5 minutes.

## Texts

`catalog_switch::text` holds every sentence. **Only the person who pays reads why**: the agent's owner,
or on the Designer the person using it. Everybody else, agent administrators included, reads "This
agent can't reply right now. Please try again later."

| Reason | The payer reads |
| --- | --- |
| `NotIncluded` (billing charges nobody, or an administrator switched them off for the account) | Catalog models aren't included in your plan. Connect your own model on the agent's Model page. |
| `BillingAway` | Catalog models are temporarily unavailable, then: This chat continues by itself. / Press Resume to try again. (after 24 hours) / Please try again later. (a refused message) |
| `UsedUp`, `NoBalance` | That the usage and credit are used up, or that catalog models need Plus or credit (also a Free owner who never bought any, once billing charges). It offers credit only while it is for sale to this person and their buying is not paused (`can_buy`) |
| `AdminsOnly` | This model isn't available for your account. Choose another model. |

- `NoBalance`, `UsedUp`, `BillingAway` and the button need billing connected and charging
  ([billing.md](../billing.md)). Without it every refusal is `NotIncluded`.
- A run, its notice row, the chat list and every error or log line hold the neutral sentence, since
  everyone in a chat reads them. The payer's sentence is made when they read the chat
  (`refusals` in `crates/modules/chat/host/api/sessions.rs`, `shared_projection::runs_with`), so it changes by itself
  after 24 hours. Outside the chat it is always the neutral one, also when the payer asks: an outside
  agent's answer, a tool result and an automation's last error (`catalog_switch::neutral`). Their notice then also carries `add_credit` when the sentence offers credit.
- `add_credit` shows **Add credit** beside Resume, and beside a refused message, whose text goes back
  into the box. It opens the Plan row of Manage account, which leads back to the chat
  ([billing.md](../billing.md#what-people-see)). An embedded chat never shows it. While a run waits, its
  notice carries `waits` for everyone and leaves out "write a new message", which would replace the
  run. With `can_stop` (the chat's owner and whoever asked for the run) it offers **Stop**.
- The administrator detail says only that the payer's plan or balance does not allow catalog models, or
  which model is for administrators only.
