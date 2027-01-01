---
status: planned
summary: After a fast release, make the full optimised release by itself once nothing is waiting
---

# A full release after a fast one, when the broker is quiet

A fast release (`build-service/README.md` "Fast releases") runs the app from a quick build, which answers more slowly. Until
the next full release it stays that way. Planned: the broker makes the optimised build of the same source by itself when
nothing is queued.

- Start after a few quiet minutes, or after a longest time in hours even when it is never quiet; both are settings.
- It gives way to any release that arrives.
- It reuses the tests that passed: only the build differs.

Not built, and not needed while fast releases are off: the trials of 2027-01-01 showed too little gain
(`docs/fast-builds.md`). Build it first if they are ever switched on for good. Until then the next full release brings the
optimised build back.
