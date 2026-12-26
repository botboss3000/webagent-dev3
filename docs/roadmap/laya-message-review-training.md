---
status: planned
summary: Train the local Laya model on the sidekick computer to review incoming messages, measured first against Jev and a text model
---

# Training Laya for incoming-message review (roadmap)

Category: model assignment, local models.
Related: `docs/manager.md` (incoming-message review), `docs/model-assignment.md`.

Not built. Agreed with the user on 2026-12-26 as roadmap work, after the review itself can use a decision model with a
text model as its fallback.

## Goal

Incoming-message review decides whether a visitor's message fits what an agent accepts. A small model on our own
computer would answer without a provider: no cost per message, and visitors' text stays on our machines. Laya, untrained,
answered the tool guard's questions in about a second but was never confident, so it needs training for this job.

## Steps

1. **Measure first, without training.** Run Laya, Kev, Jev and the text model on the review's own test set. Stop here if
   Jev is good enough and cost, privacy and independence do not justify the work.
2. **Time a small run.** Train about 100 rows on the sidekick (processor only, 15 GB of memory). Saving progress during a
   run needs a small script of its own.
3. **Choose the base model by how much it can read.** The English Laya reads about 512 tokens, while an agent's
   acceptance criteria may be 8,192 bytes. The multilingual Laya or Kev (2,048 tokens) may fit better.
4. **Train on invented examples.** Several thousand rows, built by the same code that builds the live request. Refuse a
   model that gives one answer to everything. Store the pass mark with each version, and give each version its own id.
5. **Run it in the shadow.** Record its answers beside the real decision without deciding anything. Then let it decide
   only above the confidence it was tested at. Never make it an agent's Decision default.

## Rules for the data

- One shared model for all agents, trained on invented examples first.
- Real messages only when the agent's owner opted in and a person corrected the review ("This was wrong").
- Training and data stay on our own computers.

The labelled data, the training script and the evaluation tool are shared with the tool guard's Laya idea.
Since 2026-12-26 a person can keep a guard check and their own answer as an example, from the approval card
(`docs/tool-policy.md` section 8, "Training examples"). Nothing collects or trains on them yet.
