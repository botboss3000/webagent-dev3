---
status: living
covers: crates/modules/engine/src/runtime/critical_guard.rs, crates/modules/engine/src/tools/critical_guard.rs, crates/modules/engine/src/tools/money_guard.rs, crates/modules/engine/src/tools/automation_approval.rs
summary: The critical tool guard: did the user ask for this call, approvals at automation setup, and the whose-money answer (record only)
---

# The critical tool guard

Section 8 of [tool-policy.md](tool-policy.md), the path every tool call takes, kept on its own page.
The whose-money answer below is record only: it is written to the server log and nothing is held,
refused or routed by it.

Before a critical call reaches the action ledger, one model request asks whether the user
asked for this action and which of their messages did
(`crates/modules/engine/src/runtime/critical_guard.rs`, rules in
`crates/modules/engine/src/tools/critical_guard.rs`).

- **What it sees:** the user's newest own messages in order, the last marked newest, each with
  its label (`u1`, ...), and the call's arguments. A message longer than
  `guard.message_max_chars` is shown by its start and end. Messages of other agents and
  automations are never shown (`typed_by_person`). It never sees tool results or the agent's
  reasoning.
- **Not shown whole:** an argument longer than `guard.argument_max_chars` (20,000 characters
  when the tool's `guard.show` names it) is shown only as its size, and the call is held
  whatever the model answers. So is a call whose linked message, or a later one, had its middle
  left out. A `guard.hide` argument never holds a call: the tool declares it does not matter.
- **Automations:** the prompt of an automation is shown in its own runs as `task` ("The user set
  up this scheduled task and asked: ...") only when it is `endorsed`: the person wrote it on the
  Automation page, or the call that saved it passed the guard or was approved by the person
  (`accepted_call`). It is listed first, followed only by what the person typed since then
  (`endorsed_ms`), which counts as newer and may take it back. When more was typed than
  `guard.messages`, a call linked to `task` is held. New words need a new acceptance; a call
  let through by an automation's own approval (next item) gives none. Without it the run's critical calls wait for the person; saving the automation on its page endorses it.
- **Tools approved at setup:** `schedule_task`, `event_subscribe` and `update_automation` take
  `critical_tools`, the critical tools the automation's task will call, each with a purpose and,
  in `only`, the argument values every call must have (`tools/automation_approval.rs`). A call that
  names any always waits for the person (`pending.automation_tools`), whatever the mode, the
  guard's answer or an earlier approval, and its card lists them. Approved, they are kept on the
  automation (`critical_tools`) and copied to each of its runs. There a covered call is put to no
  model, passes the guard (its record names the `automation`) and is not asked about by an Ask
  policy either (activity row "Approved when the automation was set up"). It lasts until the
  automation is cancelled, removed or ends, and does not come back when that automation is
  restored or run again; a run already going keeps it until it is stopped.
  An agent that changes the prompt, timing, source, filter or destination must name the tools again
  for a new approval, or `[]` to give it up (`critical_tools_required`); the person's own edit on
  the Automation page keeps it, and "Remove tool approvals" there ends it. It never covers an
  Off permission, Plan mode, an outside agent's run, a call with other values, or a call that
  itself asks for tools to be approved. Repeat and separate-action confirmations still ask.
  `mcp_call_tool` reaches any remote tool, so its entry must fix both `connection_id` and `tool`
  in `only` (`MUST_FIX`); an entry without them is refused with what to add.
- **MCP call card:** a pending `mcp_call_tool` card names the remote tool and the connection in
  plain view ("Remote tool X on connection Name (id)", `web/chat/core/approval-card.js`); the name is
  read from the agent's MCP settings, and a person who may not read them sees the id. A person the
  call's input is private from (`waiting_call`) sees only the tool name `mcp_call_tool`, as on any card.
- **Rule:** one universal rule. A tool's `tool.json` may add a `guard` object: `check`
  (details that must match, at most 300 characters), `show` (parameters shown up to 20,000
  characters) and `hide` (never shown). Only a critical tool may have one, and it cannot loosen
  the rule.
- **Runs of an outside agent** (`run.outside`, docs/outside-agents.md; no address
  starts one yet): no model is asked and the call never passes, because words an outside agent sent are not
  the person's own request. Enforcing, it waits for the person in every mode; recording, it is
  recorded and the execution mode decides (`outside::guard_record`).
- **Models:** the agent's Decision model (a System One decision model such as TypeSafe
  Jev; the request goes to `{base_url}/v1/systemone` from its provider file), then that
  model's aliases in order, which may be decision or text models, then the System default (else
  the Modes default) and that model's aliases. The next model is asked only when the one before
  gave no answer; an answer, also "unclear", is final. A catalog model the agent
  owner's plan excludes is passed over, and the models the run answers with come last
  ([model-assignment.md](model-assignment.md#the-owners-catalog-switch)). A text model answers in one line
  (`requested u3`). Each model gets `guard.model_seconds`, all together
  `guard.total_seconds`. Every question carries an `instructions` text.
- **Local models:** self-hosted decision models (Laya, Kev on the sidekick) are the `local`
  provider ("Local models"). The containers cannot reach the private network, so the
  request goes over `/runtime/local-models/relay.sock` to the host's local models relay
  (`build-service/local_models_relay.py`; registry, keys and install in
  `build-service/README.md`), which holds each model's address and key. The administrator
  adds them in the Model Catalog from the relay's list (`GET
  /admin/models/catalog/local-models`, no key) as decision-only entries; once published,
  each is offered on every agent's Models page and is stored for an agent when its saved
  roster uses it. Such a model reads only `max_input_tokens` (from the relay's list), so
  the guard shows it the newest messages whose whole request still fits (about four
  characters a token). The `decide_with_jev` tool stays TypeSafe-only; the app sends its request
  for it, like every other decision request to a provider (`Provider::decide`), with the tool's own
  limits: HTTPS only and 20 seconds.
- **When:** the question is asked with the loop's lock let go, so other chats go on meanwhile; the
  critical calls of a parallel turn are asked together. The answer is saved on the run, bound to
  the call and its arguments, and the step starts again with every check made afresh. A run
  stopped or taken over meanwhile drops the answer, and a missing answer never counts as passed.
- **Outcome:** a `requested` answer that names the message asking for the call, at or above
  `guard.pass_confidence` (a text model's answer has no confidence), lets the call continue. Anything
  else, including no model answering, holds the call for the user's approval
  (`pending.guard_hold`): Auto mode does not convert it and only a human approval
  dispatches it. The approval card shows the verdict line. An approved call is not checked
  again.
- **Broker coordination exception:** a held `message_session` is released without approval
  only when, after its destination is resolved in the sender's own store
  (`pending.messaging_binding`), the target is a different session on the same agent and
  is one of the server-issued session IDs the broker lists in `linked_sessions` for the
  sender's own tasks (`reservations`): the same user's open tasks that share a claimed
  draft path with it (the case behind an automatic overlap note), block it, or wait
  behind it. Docs edits share one advisory docs claim, so two tasks that only share a
  doc are not linked; queue and install holds are not linked either. The rule is `coordination_message` in
  `tools/critical_guard.rs`, applied in `runtime/batch.rs` and `runtime/run.rs`. The guard
  record is kept with `coordination: true`. Every other cross-session message, and any
  case where the broker cannot be read, keeps the hold.
- **Record:** the verdict, confidence, linked request and model are kept on the pending
  call (`pending.guard`) and in the ledger record (`guard`, `request_link: guard`).
- **Whose money (recorded only, broker tasks shop-money-guard and money-answer-fix):** at the same
  moment a second, separate request asks the same guard models whose money or value the call moves
  (`tools/money_guard.rs`, asked in `runtime/critical_guard.rs`). It is shown only the action:
  the tool, its `tool.json` description and the arguments as the guard shows them, never the
  chat. Answers: `none`, `customer_pays`, `business_pays`, `unsure` (a text model replies with the
  one word). The question's options say that using a code, voucher or gift card the customer
  already holds in their own checkout is `customer_pays`; that creating, issuing or topping one up that nobody pays for,
  accepting a chargeback and spending on advertising are `business_pays`; and that looking up
  refunds, payouts, balances or gift cards is `none`. Fixed rules that settle the answer: no answer,
  or an argument too long to show, is `unsure`; `none` or `customer_pays` below
  `guard.money_confidence` (default 0.85) is `unsure`. Only a decision model's own answer can be
  `business_pays`: a text model (the fallback) never settles `business_pays`, its answer is
  recorded and the call goes to the normal guard; the same when no model answers. A word such as
  refund, payout, gift card or mark as paid in the tool's name, an argument's name or the remote
  tool named in `tool` turns `none` or `customer_pays` into `unsure`, never into `business_pays`,
  except when the acting name (the remote tool for `mcp_call_tool`, otherwise the tool) opens with
  a whole reading word (get, list, search, find, read, fetch, retrieve, lookup, check) or closes
  with status or balance and the model itself answered `none` at or above
  `guard.money_confidence` (a text model's `none` has no confidence, so it stays `unsure`).
  `voucher` and `gift card` count in an argument's name only when it does not end in code or
  number (a customer's own code). A critical tool whose own `tool.json` sets `guard.moves_no_money: true` is
  not asked; its record is `none` with `skipped`. Only a definition shipped with the app can set
  it (today `shop_refund_request` and `user_message_send`; `shop_checkout` and `shop_order` are not critical, so the
  question is never asked for them); `mcp_call_tool` is always asked, whatever the remote tool's
  name or arguments say. The result is written only to the
  server log (`money question (recorded only)`: tool, answer, the model's own answer, confidence,
  model, the name findings, milliseconds, error, skipped; never the arguments or the chat). It is
  kept off the pending call, which reaches the person chatting whole, and off the ledger.
  **Time:** the call waits for both answers, so while nothing depends on it yet the money question
  can add time up to its own limit (`guard.model_seconds` per model, `guard.total_seconds` in
  all); the log line records how long it took. **Not built, record only:** a refusal when the
  person asking is not the agent's owner or an operator and the settled answer is `business_pays`
  (the call refused before any approval card, telling the agent to pass it to staff; every other
  answer to the normal guard) was agreed on condition of a retest on new cases. Two retests on
  2026-12-28 failed their marks (customers' own codes answered `business_pays`, under 95% of
  business cases caught), so the answer stays record only until the user asks again. An
  administrator's `POST /admin/guard/probe` with `question: "money"` asks it of one model, for the
  benchmark (`messages` is still required and may be an empty list). Calls an automation's own
  approval covers, and outside agents' calls, are not asked yet.
- **Training examples:** an approval card for a call a model judged has a checkbox "Save this
  check for training", ticked by default. Approve or Deny then sends `save_example`, and
  `tool_approval.rs` keeps what the guard was shown (rule, messages, arguments), its answer and
  the person's in `guard_examples:{session_id}`, encrypted in the chat owner's store, at most 50 a
  chat, erased with the chat. Unticked, or without the field, nothing is kept. Only the signed-in
  owner of the chat is offered it. Until the decision the guard's question waits on the run
  (`guard_inputs`), never in a page or the ledger. Nothing reads or trains on the examples yet.
- **Mode:** the agent's Task Progress setting `critical_guard`: `enforce` (default),
  `record` (checked and recorded, never held) or `off`. It is changed by whoever may change
  the agent's ability settings. When the caller's capability level turns the guard off,
  `enforce` acts as `record`.
- **Settings:** the `guard` section of `config/access/policy.json` (defaults: 0.85, 12
  messages, 4,000 characters each, 8,000 characters per argument, 5 s per model, 10 s in total;
  `money_confidence` 0.85, timed apart from the guard's own question).
