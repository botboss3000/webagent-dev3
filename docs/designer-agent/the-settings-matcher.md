---
title: "The settings matcher (designer-matcher.js)"
status: wip
summary: "The settings matcher (designer-matcher.js), a part of Designer agent"
index: false
covers: abilities/Core/designer/*, web/pages/agent/chat-designer/designer-matcher.js
---

# The settings matcher (`designer-matcher.js`)

Part of [Designer agent](../designer-agent.md).

Every typed request goes to the settings matcher first, in the page: no session, no message review, no model call,
nothing counted. It reads the clicked element's own option list (`designer-model.js` `partOptions`, the list
Options shows) and each option's value now (the draft over the inherited values, Common layer), and answers with
plain rules: colour names and typed hex (kept exactly as typed; named colours are one hex each, `COLOUR_NAMES`, every
"dark X" darker and every "light X" lighter than "X", "dark grey" #444444), numbers with px, %, rem/em, ms or s,
more and less (one step from the value now; no value now, no step), on and off, alignment, named fonts, and choice
values by their names. Each candidate setting gets a score from the words that name it (its label, its
sub-heading and its section). It answers whole requests only:
- **Sure** (one candidate clearly ahead): the change enters the draft exactly like a Designer proposal (same merge,
  result line, Undo), with a "Not what I meant" chip, which undoes it and hands the request over.
- **Unsure**: its best two or three settings as chips (a chip applies that setting) and "Ask the AI designer",
  which hands the request over. A label two sections share (Corner radius under the bubble and under Appearance)
  is sure only when the request names the section; the element's own name names none.
  A request that holds a tone word (accent, muted and the like), or a colour for an option whose own name holds a tone
  ("Accent colour", "Accent line"), is never sure: a chip carries the colour named, never the label's word. A choice
  named only by a word that is also an option's title or sub-heading word ("line", "outline", "box"), or in a request
  with a placement or motion verb, is not sure either.
  A request that names a colour never applies a setting that is not a colour alone, and an option's own value words
  (inherit, auto, theme, muted and the like) beside a colour are never sure.
- **Hand over**: no candidate, or a request that is two changes in one sentence, a comparison, a mood, a picture, a
  question, a reset, a layout (mobile, phone, desktop, tablet, laptop, small, wide, big or narrow screen: the matcher
  writes only the Common layer) or transparency (the opposite of the fill-opacity setting). Make with AI is always a
  hand-over.

A hand-over is the Designer path below while `available` is true. Otherwise the page shows "This change needs the AI
designer, which is not available yet. You can still change it in Options." and keeps the typed text.

The matcher answers alone only for the elements in `MATCHER_ELEMENTS` (designer-matcher.js); every other element
hands every request over. The widget window and the Send button are off the list: their first fresh sets had 2 and 3
wrong applied changes, so they hand over until a new fresh set passes. An element stays on the list only while its fresh sample set passes:
`designer-matcher.test.mjs` runs every `matcher-samples.<element>.json` beside it (requests written apart from the
matcher's rules, each with its expected change, chips or hand-over, option ids mapped to real keys by
`matcher-sample-keys.json`) against that element's real option list built from the shipped config. A wrong applied
change is an applied change other than the expected one (another option, another value, the wrong direction), or any
applied change where chips or a hand-over were expected. Pass: at most one in 40 (floor(n/40)) per listed element;
chips and hand-overs are counted, never wrong. It prints a table per element (n, applied alone, wrong, chips,
hand-over) and also reports the tuning set `matcher-tuning.json` (no pass mark), plus fixed cases for whole-request
refusal, units, inherited values and the colour-name order. It runs in the server's page check.

The person's words come first; the page's description of the element (its options with what each allows and the
draft's current value, the theme it inherits, its container, the other elements and the last three changes) follows
under the app's `[Untrusted page context selected by user]` marker, cut to 8000 characters, the options first.
Each clicked element has its own hidden session, made on its first Send; a session the server erased (404 or 410) is
replaced once. One request runs at a time. While it runs, that element's options, its Content and the canvas
part are locked, and Send is Stop, until the answer or `unlock_seconds`. Leaving the page or switching agents
stops the run; going offline unlocks the element and stops it once back online.

A proposal arrives while its run is still finishing. A follow-up or chip to the same session therefore waits, with
the element shown as working, until that run has ended; sent earlier, it would join that run and never be answered.
A run that does not end within four unlock times gives up with "still finishing" and the typed text kept, and a
cancel during the wait sends nothing, so neither counts a message. Snapshot reads give up after one unlock time.
The message itself is sent once and never again; it gets a full unlock time from when it is sent, and unanswered by
then the page says it could not confirm the request was sent, keeps the text and cancels the request if it arrives. A message the server still queues is watched, not
sent again: the first new run in the session is taken as its answer.

A result enters the draft as one Undo step. Undo puts back only values still as the request set them. If the person
changed a value the result also changes, the result waits ("Ready: …", Apply or Dismiss). Removed
buttons are listed by the server's own rule (`controls::placed`); the cases in
`crates/modules/chat/src/removed-controls.cases.json` are run by both sides (the page reads its own copy beside it; a Rust test keeps the two the same).

**Make with AI** stands beside Upload wherever the Chat designer offers the agent's images, while there is a Designer. It
readies the message box for a picture ("Describe the picture", with what it is for already typed) and sends nothing by itself.
The picture has a session of its own, with the task `picture`; "Change the look instead" goes back to the element's
own. The picture picker on the Dashboard's profile card has no such message box, so it does not offer it.
