---
status: deferred
summary: Chat page check on a real phone after the live-rows release, postponed 2026-12-23
---

# Chat page: real-phone check (postponed)

**Deferred 2026-12-23** (roadmap triage with the user). The live-rows release (`731bf09c`) was checked at phone width
in a desktop browser, not on a real phone. The other leftover checks (saved-copy reopen, dark theme, embedded widget)
were done 2026-12-23 at phone width and desktop in a desktop browser; their fixes shipped in `2d4294ee` (the corner
launcher no longer covers the composer's Send, native controls follow the theme) and the follow-up that hides the
launcher while a draft is in the composer. What would bring it back: a phone user reporting a transcript problem, or the
Android app work (`docs/roadmap/android-edge-swipes.md`) giving a real device to check on.
