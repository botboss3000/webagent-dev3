---
status: roadmap
summary: The top of each run step resolves the ability catalog twice under the loop gate (parked 2026-12-20, not changed)
---

# Run step: the ability catalog is resolved twice at the step's top (parked 2026-12-20)

In `execute_run_inner` (`crates/modules/engine/src/runtime/run.rs`) the step calls
`asset_catalog()` once after the participation check and again after the access check ("Reload
validated declarations and bodies each loop"). Each call reads the selected source and the
optimization declaration and looks the catalog up in its cache (`crates/modules/abilities/src/cache.rs`),
loading it from disk when the key changed. Both run inside the gate hold taken at the top of the
step. Found by the gate hold study of 12-20 (`gate-hold-study.md` in the control project); left
unchanged by broker task gate-step-turn on purpose.

- **Resolve the catalog once per step.**
  - Benefit: one source read and cache lookup fewer per step under the gate; not timed. The
    `checks` part of the step hold counters (`docs/logging.md`, "Step hold counters") holds both.
  - Risk that stopped it: the second call is the one the step's tool decisions use, and the user
    requires availability to be decided fresh on every step. Keeping one result across the access
    check must be shown to decide nothing differently (a release landing between the two calls
    pauses or reloads today), which needs its own review.
