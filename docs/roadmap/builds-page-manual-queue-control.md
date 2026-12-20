---
status: roadmap
summary: Builds page manual queue control (user request 2026-12-20); after the general build optimisation; open question on a bumped release's partial work
---

# Builds page manual queue control (user request 2026-12-20)

Requested by the user on 2026-12-20, to follow the general build optimisation (the broker speed
work in progress that day).

On the administrator Builds page (`/app?tab=builds`), controls to:

- **Move a queued release up or down** in the queue by hand, so an urgent release can go ahead
  of routine ones.
- **Bump a running release back into the queue**, freeing the build slot for a more urgent one;
  the bumped release starts again when its turn comes.

Both act only on releases, through the broker's own queue (one ordered queue grants the build
slot); the buttons follow the `ui_design` skill and work at phone width and desktop.

## Open design question

What happens to a bumped release's partial work:

- **Keep it:** its finished compile stays in the compiler cache, so when it runs again it reuses
  the verified compile and replays its tests, and the bump costs little. A compile that had not
  finished is lost either way.
- **Discard it:** the release starts again from nothing; simpler, but a bump late in a release
  wastes the whole compile.

Keeping looks cheaper, since the cache already serves retries and identical inputs. Still to
settle: whether work that ran beside the compile (early UI tests, rollback save) is kept too.

**Waits for:** the general build optimisation.
