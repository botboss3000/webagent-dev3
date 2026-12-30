---
status: planned
summary: The Designer for agent owners who are not administrators - a free settings matcher first, then the AI designer paid by the person using it, opened only once billing charges
---

# The Designer for members

Decided with the user on 2026-12-26. Today the Designer (`docs/designer-agent.md`) answers administrators only (its audience setting).
Section 1, the settings matcher, is built (release M1, docs/designer-agent.md "The settings matcher"); everything else below is planned.

## 1. The settings matcher (first, independent of billing; built)

- In the Chat designer's message box, a typed request (or a chip) is matched to setting changes on the clicked part,
  in the page itself: no model call, no hidden chat, no review, no charge.
- Free for every signed-in person who manages the agent, whatever their plan. Guests never see the message box.
- Sure: the change goes onto the unsaved draft with its result line and Undo, as a Designer proposal does.
  Unsure: two or three setting chips plus one chip that hands the request to the AI designer.
- Measuring bar: the matcher answers alone for a part only after at most 1 wrong applied change in 40 on a fresh
  sample set for that part, written apart from the matcher's own tuning and scored by the page check on the server.
  Until a part passes, its requests go to the hand-over.

## 2. Who can use the AI designer

The typed text is always kept, and a refusal appears only at the hand-over, never before typing.

| Person | AI designer | What the others see at the hand-over |
| --- | --- | --- |
| Administrator | Yes | - |
| Paid member with plan allowance left | Yes | - |
| Paid member, allowance used up, with credit | Yes | - |
| Paid member with neither | No | Top up |
| Free member with credit | Yes | - |
| Free member without credit | No | Upgrade the plan or top up |
| Any member while the AI designer is for administrators only | No | Not available yet; the change can still be made in Options |
| Billing temporarily unavailable | No | Try again later, with no buying words |
| Guest, website visitor, test sign-in | No message box | - |

Buying links show only where buying is actually possible.

## 3. Who pays

The person using the Designer pays, never the agent's owner and never the app: their plan allowance first, then
their bought credit. Administrators are never charged. The message review that checks each request is a real model
call and is charged the same way. A request that runs out of balance part-way ends with a plain sentence saying so.

## 4. When it opens

Billing starts charging first. The AI designer then opens to members in a later billing release of its own,
"Open the Designer to members", and only when all of these hold:

- the Designer and its review run for members on a catalog model paid by API key, never on an owner's or a bridge
  connection, with no fallback to one;
- the old per-day and per-week Designer message and picture limits are removed in that same release;
- that release first adds a short list of named test accounts to the audience, for the live proof;
- every row of the table above has been proven live;
- message review is on again for the Designer and re-tested (section 6);
- the user has asked for the audience to become everyone.

## 5. Pictures from a paid image model

Drawn pictures are ordinary requests. Pictures from a paid image model stay administrator-only until image prices
exist.

## 6. Message review re-test

"Review incoming messages" was switched off for the Designer agent on 2026-12-30 (user decision): only administrators can
use it. Its acceptance prompt is kept. Before the audience becomes everyone, switch it on again and re-test the Designer's
held messages (accepted, rejected and follow-ups).
