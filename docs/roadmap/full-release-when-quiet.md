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

Not built: it comes after the trial of the fast releases, which shows whether they stay. Until then the next full release, or
switching `fast_lane.mode` off, brings the optimised build back.
