---
status: planned
summary: Ideas for the chat on a client's website - notices on the website itself when something happens in the chat, and "Hide similar" for the bubbles by the closed button
---

# The chat on a client's website: later features

The closed chat button already shows in general words that the agent answered, that staff joined or wrote and that a request for
a person ended ([widget-triggers.md](../widget-triggers.md), "The closed launcher"). Two ideas go further. Neither is scheduled.

## Notices on the website itself

**Now.** News from the chat shows only by the chat button, in the widget's own look, while a page with the widget is open.

**Idea.** The client's website shows its own notice when something happens in the visitor's chat: a line in its header, a mark
beside "Support" in its menu, a message in its own style.

**What exists.** The widget sends the website an `attention` event with a flag and a general line
(`on('attention', …)` in `web/embed/loader.js`). A website could draw a notice from that today. No setting, example or promise that the event
stays as it is goes with it.

**To decide.**

- Which happenings a website may hear about, and whether the agent's owner picks them for each website.
- What it learns. Today no name and no message text; that should stay unless the visitor agrees to more.
- Whether a notice may reach a visitor who has left the website, which needs the browser's own notifications and the visitor's yes.

**Keep.** A notice may open the chat. It never sends, decides or stops anything in it
([chat-widget.md](../chat-widget.md), "What the website's code can do").

## Hide similar

**Now.** The cross on a bubble takes away that one. The next of its kind shows again.

**Idea.** Beside the cross, "Hide similar" keeps bubbles of that kind away: suggestions from the same rule, or one kind of news
such as "The agent answered in the chat".

**To decide.** How long it holds (this visit or longer), where the visitor brings them back, and whether news from staff can be
hidden at all, since somebody waits for the visitor then.
