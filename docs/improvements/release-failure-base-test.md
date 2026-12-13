# Release failure notice: say when a failing test also fails on the published base

Status: open. Source: session 18730e5f (report r18). Index: [docs/index.md](../index.md).

## 1. A Rust test failure the task did not touch reads like the task's own failure

- **What happened:** releases `92144c2f` (task `source-write-hints-refusal-only`, only
  `crates/modules/administration/host/src/tools.rs`) and `30daa725` (task
  `ui-tests-accept-cjs-files`, only `build-service/host.py` plus a broker test) both failed on
  `api::chat_controls::tests::active_run_picks_up_composer_model_and_mode_on_next_call`
  (`crates/modules/chat/host/api/chat_controls.rs:727`). Neither task touches that crate. The
  test fails on the published base too (suspected cause: release `6c749763`
  `remove-tier-model-lists`, unconfirmed).
- **Cost:** each failure cost a release cycle, then several reads and a diagnosis before the
  agent could tell the break was pre-existing; two unrelated fixes stayed blocked.
- **Fix:** when a release's `test` stage fails, rerun (or look up a cached result of) only the
  failing tests against the published base commit, and put the verdict in the failure notice
  and `failure_line`: "also fails on published <commit>: pre-existing, not caused by this
  task" or "passes on published: caused by this task". Python already splits
  `new_failures` from pre-existing ones (archive `session-42594818-release-friction.md` §9–10);
  apply the same to the Rust `test` stage.
- **Also:** a pre-existing failure in a crate the task does not change should name the
  release that introduced it (first published commit where it fails), when known.
- **Release lane:** broker (`build-service/host.py`, test stage reporting) + a
  `tests/test_*.py` case with one failing test that also fails on base.
- **Related:** `shell-edge-swipe-test.md` §1 asks the same for one UI test.
