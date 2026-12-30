---
status: planned
covers: docs/build-lessons.md, build-service/lessons.py
summary: Automation of build lessons (drafting, publishing, removal, check conversion and reminders), each starting only when its stated number is reached and with the user's yes
---

# Build lessons automation (planned)

Nothing here is built. Build lessons are manual first: the user approves each lesson on
Admin > Builds > Lessons, and the first list comes from real failures. Automation starts one item
at a time only when its number is reached and with the user's yes. The design of manual lessons,
matching, flags, limits and numbers is in [build-lessons.md](../build-lessons.md).

| Item | Starts when | How it stays safe |
| --- | --- | --- |
| **A. Lessons drafted automatically** | More than 5 candidates a week for 3 weeks, or candidates waiting over 7 days | An agent drafts a hint from a candidate's stored fields only, marked as untrusted text; the backwards test from the first list runs by itself; the user still approves |
| **B. Lessons published automatically** | A runs for 4 weeks and the user approved at least 9 of 10 drafts unchanged | Only narrow lessons (a named test and a path); each lesson is shown to every second matching task first, so its effect is measured; the user gets a weekly list |
| **C. Bad hints removed automatically** | More than 3 flags a week for 3 weeks, or flags waiting over 3 days | Retired without asking only when the proof is mechanical: the name it cites is gone, or 2 different sessions named jobs that failed after following it. Everything else still asks. One press brings it back |
| **D. A repeated lesson becomes a real check** | A lesson is still needed after 60 days | File it as an issue for a check or a better error message, and retire the lesson when that check is live |
| **E. A reminder before finish** | The reports show hints seen early are often forgotten | Only for lessons with a mechanical test of the change itself |

Order: C may come before A and B. Never build B without C.
