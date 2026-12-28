---
status: current
summary: How an outside agent hears over MCP that its person must act - text, form, link, task
covers: crates/modules/outside_agents/protocols/src/person.rs, crates/modules/outside_agents/protocols/src/mcp/tasks.rs, crates/modules/outside_agents/protocols/src/mcp/forms.rs, crates/modules/outside_agents/protocols/src/mcp/links.rs, crates/modules/outside_agents/protocols/src/mcp/person.rs
---

# Outside agents over MCP: waiting for the person

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Section 6 of the protocols part. The words and short paths used here are explained at the top of [protocols.md](protocols.md).

## 6. Waiting for the person, over MCP

It covers approvals, credentials, Git access, website access and forms. Once the person saved, allowed, answered or refused, **the waiting action ends by itself** (C2); nobody has to tell the agent to continue:
- in an ask, the agent goes on with the outcome and the ask moves on to its answer;
- in a direct call to a request tool (`request_credential` and the like), that call ends: state `finished`, with the outcome as text: entered, already saved, allowed, closed without an answer, replaced by another request, or not answered in time. Never the secret. The outside agent then calls the tool that needed it;
- an approved direct call runs and its result is the answer.

One stored waiting request; how the person is asked depends on what **this one call** declared in `clientCapabilities`, on the kind of request, and on whether the person has an account:

| The call declares | A form or choice | Anything else, person with an account | Anything else, visitor |
| --- | --- | --- | --- |
| `elicitation.form` and `elicitation.url` | the form itself (6.2) | the link as a question (6.3) | text with the link (6.1) |
| `elicitation.form` only | the form itself | text with the link | text with the link |
| `elicitation.url` only | the link as a question; a visitor gets the text | the link as a question | text with the link |
| neither, or the older form | text with the link | text with the link | text with the link |

Each is the same in a call and in a task (6.4).

### 6.1 Ordinary text (always works)
Not an error:
> This needs the person you are working for: NEED
> Give them this link and ask them to open it: LINK (works once, until TIME)
> Do not open it yourself. As soon as you have shown them the link, call check_request with request_id "ID" at once, without waiting for them to write: it waits while they answer. While it says that they have not finished, call it again, for about 3 minutes in all; after that, ask them to tell you when they are done. Do not repeat the original call.

So the result arrives without a word from the person, as long as the client goes on after it showed the link. The page behind the link knows whether somebody waits for the answer (`handover.md` 6.2) and says so at its end.
A visitor never gets the link as a question: that form forbids a link that already gives access, and the visitor's link does, by the user's decision. As plain text no MCP rule is broken.
`cancel_request` always answers with text. So does `check_request`, except that a client that shows forms gets a form or choice it was not shown yet, or that nobody answered (6.2).
`check_request` gives the same unused link again; when it was opened, only that it was; with `new_link: true` a new one, which ends the earlier ones.

### 6.2 A form or choice, answered inside the outside agent
`mcp/forms.rs`. A question of `ask_user_form` or `offer_choices` is sent as MCP's form elicitation. It holds no link, so a visitor may have it too:
```json
{"resultType":"input_required",
 "inputRequests":{"open-1":{"method":"elicitation/create","params":{"mode":"form","message":"<title>: <prompt>",
   "requestedSchema":{"type":"object","properties":{"choice":{"type":"string","title":"Your choice","enum":["Blue","Red"]}},"required":["choice"]}}}},
 "requestState":"<request id>"}
```
- **Fields.** A choice is one field `choice` with the labels. A form's fields are `q01`, `q02` and so on, because clients may sort them by name; "something else" is a second field with `_other` after the name. Text, long text, email, number, radio, select and multiple choice are translated. A form that takes files, or whose options are empty or stand there twice, is not: it is handed over with the link.
- **The answer** goes through the chat's own admission and is checked there again (`ChatPort::answer_form`). The card then says "Answered through NAME". It is stored as given through the outside agent (`answered_through` on the message, the form and the run): it is **not** the person's own request for the Tool guard, and it approves nothing.
- **Closed (`cancel`, `decline`), or not taken by the app** (a missing field, a choice that is not on the list): the request stays open and the same call answers with the text and link of 6.1. The form is not shown a second time.
- **Not answered at all.** Clients drop a question after a while: claude.ai after 124 seconds. When the client asks for the same again at least a minute after it was shown, the form comes **once more**, under a new key (`open-2`); an answer to the first key still counts. After that, or when the same call is only sent again sooner, the text and link of 6.1 take its place.
- **Never by a form:** approvals, credentials, Git access, website access and "Let NAME continue". They are answered in the app alone.
- After the person's Stop a form is no longer taken from the outside agent; it stays open in the app.

### 6.3 The link as a question
```json
{"resultType":"input_required",
 "inputRequests":{"open-1":{"method":"elicitation/create","params":{"mode":"url","message":"<NEED>","url":"<LINK>"}}},
 "requestState":"<request id>"}
```
The client calls the tool again with `inputResponses` and `requestState`. `requestState` is only the request id: looked up, it must belong to this line, and the tool and arguments must be the same (ask: `body_digest`; direct call: `direct-tools.md`'s `call_key`), else `-32602`. It carries no authority, so it needs no signature.

| Answer | What happens |
| --- | --- |
| `accept` | means "the person said yes to opening the link", never an approval. A client with tasks gets a task, which brings the result by itself. Any other waits up to `WAIT`. Finished: the real result. Not finished: isError "The person has not finished yet. Call check_request with request_id ...". The same link is not sent again (Claude's documented rule) |
| `decline`, `cancel` | the request stays open: "Nobody answered yet", with the request id and "Call cancel_request to end it." `decline` is not taken as the person's no: Claude's documentation says it answers `cancel` or `decline` at once when it cannot show the request, and for a link it refuses the person can only decline. The person's no is given in the app |

A link is sent as a question once. The same call again, or an answer to another question than the one sent, gets the text of 6.1 with `isError`. `inputResponses` without `requestState`, and either of them in a wrong shape, is `-32602`: without its state the call would start the work a second time. Going on this way starts nothing, so it is not counted as a call.

If the client never calls again, nothing is lost: the server continues by itself once the person acts.

### 6.4 Tasks declared
After the task wait of 10 seconds (`ask_agent` and the agent's own tools only). A call whose person is needed within that time is **not** made a task first: it asks directly, because a question in the answer to a call is shown at once, while one inside a task is something the client's model has to bring up:
```json
{"resultType":"task","taskId":"<request id>","status":"working","statusMessage":"...",
 "createdAt":"...Z","lastUpdatedAt":"...Z","ttlMs":null,"pollIntervalMs":5000}
```
The ask or call is stored before the reply is sent. `ttlMs` is null: the task lives as long as its chat.

- `tasks/get` → `resultType:"complete"`, the task fields, and `result` (the exact tools/call result) when `completed`, or `inputRequests` when `input_required`.
- Statuses: `working`; `input_required` (a form or a link that this client can show, by the table above; it is repeated on every look, under the same key, until it is answered); `completed` (also for tool errors and refusals, with `isError`); `cancelled`. `failed` means a protocol error, which does not occur after a task exists.
- When a person is needed but this client cannot show the question (as in `claude -p`, or a visitor's link), or the person closed the question, the task becomes **`completed` with the text of 6.1**, and `check_request` follows the same request; later reads of the task give the link again. Not `input_required`, because Claude Code cancels a task whose question it cannot show; not `working` with the link in `statusMessage`, because that text need not reach the model, and the person would never see the link. A task that ended this way stays ended. One look that declares less than the one that got the question does not end it: it reads `working`.
- `tasks/update`: `accept` of a link hides the question; the task shows `working`, and the page behind the link says that it goes on by itself. A filled-in form is answered as in 6.2. Only `tasks/cancel` ends the work. Unknown or already answered keys are ignored. A new question for the same work gets a new key (`open-2`), because keys may not be reused. Result `{"resultType":"complete"}`.
- `tasks/cancel` → as `cancel_request`; result `{"resultType":"complete"}`.
- Unknown id: `-32602`.

A direct call that is only looked at as a task keeps the messages its person wrote until its text is read.

What the client answered to the present question (`accept`, `cancel`, `decline`), and whether a task was already completed with the text, are kept in table `outside_task` (10.2), so every restart gives the same view. A form is named there by its request; no word of the answer is stored.
