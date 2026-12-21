---
status: roadmap
summary: Fold by completed tasks (maybe) - removed 2026-12; bring back only after testing, possibly without the verbatim tail
---

# Fold by completed tasks (maybe, removed 2026-12-21)

Removed with the slider Compaction card: the Fold boundary setting (`fold_tasks_retained`,
0 to 9) folded, at each task start, everything older than the current task + N finished tasks,
while still keeping at least the verbatim tail (the kept history was whichever reached further
back). Size folds at the trigger and fold point ran as well. The agent's own fold at a task
start (`fold_earlier`) stays.

Idea: bring it back as a choice on the card, possibly with task folds that keep only the
current task + N, with no tail minimum, so short tasks fold down further.

Not decided. Test and validate first:
- whether task folds keep context better than size folds with the verbatim tail on real runs;
- whether the agent loses context it needs when the kept tasks are short (a task that leans on
  the previous one, a task still being discussed);
- how often the tail decided the cut when both applied.

If it goes ahead: the card's Conversation history panel gets a Fold boundary choice and a
Tasks kept row (current task + N, 0 to 9) below the verbatim tail.
