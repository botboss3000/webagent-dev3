---
status: done
summary: Archived, done. Remaining compiler warnings after the build warnings cleanup.
---

# Remaining compiler warnings

**Status:** done (broker job `7d9dbcdf`, commit `07e1146`) · **Category:** code quality (no build fails today)

## Symptom

After the [build-warnings](build-warnings.md) cleanup, a local
`cargo test --locked --workspace --no-run` (Rust 1.99.1, 2026-12-06) still prints
171 warning lines (with duplicates per build target). They hide new problems in
build logs as the old 324 did.

## Evidence (grouped, most frequent first)

- Fields never read: `crates/modules/cloudflare/host/cloudflare.rs` (9).
- Unused imports: `models/src/account_catalog.rs`, `models/src/platform_catalog.rs`
  (`super::*`), `agents/host/api.rs` (`sqlx::Row`), `manager/src/tests.rs`,
  `manager/src/runtime.rs`, `engine/host/policy.rs`, `engine/src/tools/dispatch.rs`,
  `models/src/api/{account_catalog,selection}.rs`, `models/src/transport/mod.rs`,
  `src/runtime_config.rs`, `src/engine/context/assembly.rs`.
- Unused variables: `src/runtime_tests/context_tests.rs` (`root`),
  `src/plugin_packages/diagnostics/recorder.rs` (`r`), `engine/src/components.rs`
  (`stop`, `run`), `engine/src/runtime/background.rs`, `engine/src/context/assets.rs`,
  `webapp/src/web_config.rs`, `src/runtime_tests/approvals_tests.rs`.
- Needless `mut`, a never-read assignment (`held` in `engine/src/runtime/run.rs`).
- Deprecated `Atomic::fetch_update`: `engine/src/runtime/shadow_sampling.rs`,
  `src/api/media_lane.rs`, `media/host/voice.rs` (new in Rust 1.99).

Regenerate the full list with that command and
`grep -E '\.rs:[0-9]+:[0-9]+: warning' | sort -u`.

## Root cause (or Unknowns)

Leftovers from module extractions and refactors; the deprecations come from the
Rust 1.99 toolchain bump. Unknown: whether the never-read Cloudflare fields are
kept for deserialisation (then `#[allow(dead_code)]` on the field with a reason, or
drop them).

## Proposed fix

One broker task per owning module (engine, models, manager, cloudflare, root
`src/`), each: remove or `_`-prefix, replace deprecated atomics with the suggested
method, `check=crate`, then `finish`. Alternative: one task, but it claims many
modules at once.

## Acceptance

The local warning count drops for each task; no warnings from the grouped files.

## Release lane

Normal app release (`build_work finish`).

## Pitfalls

- An unused variable can mean a missing check; read the code before prefixing `_`.
- No blanket `#[allow]`.

## Completion notes (2026-12-06)

`cargo test --workspace --no-run`, `cargo check --no-default-features --features live-context`
and `cargo check --workspace` all print 0 warnings (were 171 lines, 124 and 133).
Unused imports, variables and `mut` removed; `fetch_update` became `try_update`; about 40
functions dead in every build deleted; items used only by tests gated `#[cfg(test)]` and
live-only engine component code `#[cfg(feature = "live-context")]`. The Cloudflare argument
types keep their unread fields under `#[expect(dead_code, reason = ...)]`: `deny_unknown_fields`
needs them to accept what `tool.json` allows. Check all three profiles after any automated
`cargo fix`: run on the default build it removed names only the live build uses.

Back to [improvements](../README.md) · [documentation index](../../index.md).
