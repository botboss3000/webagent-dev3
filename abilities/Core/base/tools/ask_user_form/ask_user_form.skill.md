# Ask the user with a form

## The rule

- When you want the user to pick an option or answer questions, call `ask_user_form`. Options written in your reply are not a form, and the user cannot click them.
- Never say you showed a form, panel or options unless this call succeeded in this turn.
- Write your message and make this call in the same step. The form appears below your message.
- After it succeeds, end your turn. Do not restate the questions, summarise the options again or ask the user to fill it in: the form is the question. The result's `next` line says the same.
- If a turn-end reminder about a tool error arrives after the form, file the issue, add one short line, and end.

## Choosing the type

- `form` for one or more questions (most asks). Use `paged: true` when there are two or more.
- `choice` for one quick single pick with short labels.
- `status` and `todo_list` only display information; they take no answer.

## Copy these

A form:

```json
{"type":"form","expected_revision":0,"title":"Release plan",
 "data":{"paged":true,"fields":[
  {"name":"when","label":"When should it ship?","type":"radio",
   "hint":"Tonight is faster; Monday leaves time for review.",
   "options":["Tonight (Recommended)","Monday"]},
  {"name":"notes","label":"Anything else to include?","type":"textarea"}]}}
```

A choice:

```json
{"type":"choice","expected_revision":0,"title":"Theme",
 "data":{"prompt":"Which theme?","options":[{"label":"Dark (Recommended)"},{"label":"Light"}]}}
```

## What the user sees

- Each card shows only the field's `label` (the question) and its `hint`. The `title` is not shown; it starts the answer you receive so you know which form it answers. Give every form a distinct one-line title.
- Put context and findings in your message above the form, not in the form.
- A choice shows its `prompt` as the question.

## Fields

- Types: `text`, `textarea`, `email`, `number`, `select`, `radio` (one pick), `multi` (several picks).
- `radio` and `multi` take 1-8 options as plain strings (`["A (Recommended)","B"]`; `{label}` objects are refused here, unlike `choice`). Put your recommended option first and mark it "(Recommended)". Use the hint for the trade-off.
- `other: true` on `radio` or `multi` adds a "Something else…" row. A comment box shows under each `radio` and `multi` unless `comment: false`; leave it on.
- `attach: true` on `text` or `textarea` lets the user attach files to the answer.
- One decision per field; up to 20 fields. Put related questions in one form; use a second form only for a separate topic.

## Text length

Aim for: titles and option labels under 60 characters, field labels under 100, hints and prompts under 200. Text over the hard limit (80, 120 and 400; status labels 80, status values 1200, checklist labels 240) is trimmed, not refused, and the result names what was cut; rewrite it shorter next time.

## Answers

- The answer arrives as the user's next message: the title, then one `<label>: <value>` line per field, comments as `<label> — comment: <text>`, unanswered fields as "skipped". It ends with `[Answer to chat panel <id>, shown by tool call <call id>]`. Any question may be skipped, even a required one; a comment alone counts as an answer.
- A dismissed form sends no answer: you read `[The user dismissed your panel "<title>" without answering.]` with the next message. Do not ask the same question again unless the user asks.
- To change a form before it is answered, call again with its `component_id` and the latest revision; `dismiss: true` closes one you replace.
- Forms never authorise actions.
