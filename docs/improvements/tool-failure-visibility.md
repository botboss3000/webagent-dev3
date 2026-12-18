---
status: open
summary: Legacy backlog. Hidden native tool errors; check=crate for ability crates.
---

# Tool failure visibility

Found in session 3a2ceb73 (2026-12-11) while releasing the `read_session`
user-messages change. Improvement reports r25, r27 and r28; r26 is listed for
completeness.

## 1. A failing native tool hides its own error text (r27, r28)

- **Status:** open
- **Category:** workflow friction, diagnosability
- **Symptom:** after release `80e5edd3`, every `read_session` call failed. The
  agent saw only `read_failed` ("The tool failed before returning a result; no
  data was returned. Check the arguments or try another tool.") and, on retry,
  `interrupted` ("Tool interrupted: Tool failure: Execution/InternalError").
  Neither named the cause, so the agent had to read the code to find it.
- **Evidence:** the real error was `Invalid chat page bounds` from
  `src/storage/mod.rs` `chat_page` (near line 1160, refuses `limit` outside
  1..=50), reached via `NativeHost::model_chat_page`
  (`crates/modules/abilities/host/native_host.rs` near line 481) from
  `abilities/Core/agent_management/tools/shared/orchestration.rs`
  `session_items`, which asked for 200 rows. Hotfix: job `5bf42a2f`
  (`CHAT_PAGE = 50` with a compile-time assert).
- **Root cause (to verify):** the native tool runner maps an `Err` from the
  tool to a fixed `read_failed` / `Execution/InternalError` result and drops
  the `anyhow` message. Find where those two strings are built (search
  `read_failed` and `InternalError` in `crates/modules/abilities` and
  `crates/modules/engine`).
- **Proposed fix:** return the error's message (first line of the chain,
  bounded to about 300 characters) in the result's `output`, for errors raised
  by the tool's own code. Keep the generic text only for errors that may carry
  secrets (provider responses, credentials) or other users' data; mark those at
  the source rather than redacting everything.
- **Acceptance:** a test tool returning `Err(anyhow!("Invalid chat page
  bounds"))` yields a result whose `output` contains that text; a credential
  error still shows only the generic text.
- **Release lane:** Rust (engine / abilities host), full release.
- **Pitfalls:** do not leak storage paths, SQL or secrets; do not change
  `error_kind` values, which the friction recorder keys on.

## 2. check=crate fails for ability crates excluded from the workspace (r25)

- **Status:** open
- **Category:** broker bug
- **Symptom:** `build_work check` `check=crate` on a task that changed
  `abilities/Core/agent_management/...` failed (job `7274e6ab`): "package ID
  specification `webagent-agent-management` did not match any packages".
- **Root cause:** the root `Cargo.toml` (line 11) lists
  `abilities/Core/agent_management`, `abilities/Web/web_search` and
  `abilities/Administrator/diagnostics` under `exclude`; they build only as
  optional dependencies (`webagent-agent-management`, `Cargo.toml` near line
  49). `build-service/executor.py` `crate_packages` (near lines 12-28) picks the
  nearest `Cargo.toml` package name without checking workspace membership.
- **Proposed fix:** in `crate_packages`, map an excluded crate's path to the
  workspace package that depends on it (or run `cargo check -p <root>` with the
  feature that enables it); if that is not possible, refuse up front with
  "this crate is outside the workspace; use check=check and check=test".
- **Acceptance:** a python test where a changed path under an excluded crate
  either selects the depending package or returns the named refusal, never the
  cargo error.
- **Release lane:** broker (`build-service/`), `python_test`, `broker_install`
  then `finish`.
- **Pitfalls:** `check=test` with a filter already compiles and runs these
  crates' tests (job `2990d5c1`); keep that path working.

## 3. One broad regex alternative floods file_search (r26)

- **Status:** declined (own query): the agent's pattern included the
  alternative `webagent-`, which matches nearly every file (31113 bytes). The
  tool behaved correctly and its budget note named the cut. Recorded only so a
  later per-alternative hit count can cite it.

Back to the [improvement specs](README.md).
