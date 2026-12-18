---
status: done
summary: Archived, done. request_site refused the _action its published schema listed.
---

# `request_site` refuses the `_action` its published schema lists

## 1. `_action` is offered to `request_site` and then rejected

- **Status:** done (task `site-action-arg`, 2026-12-11). Root cause: `request_site` and
  `save_site` are `critical: true`, so the native schema builder (`normalize_native_schemas`
  via the host `actions::supported`, which counts critical and repeat-protected tools) adds
  `_action`, while the argument check (run loop and `dispatch`) validated against the bare
  `tool.json` schema before the ledger strips it. Both checks now pass the arguments through
  `arguments::for_schema`, which sets `_action` aside for critical and repeat-protected
  tools only; a `live_assets` test asserts every published `_action` passes the check.
- **Category:** bug, guidance gap
- **Symptom:** the tool list the agent sees gives `request_site` a `_action`
  property (stable intended-action ID), and a call that sends it is refused:

  ```
  request_site: unknown argument '_action'; expected one of reason, site.
  Call only when browser_read refused a site because it is not on the agent's
  allowed sites. The tool never edits the list: the user decides.
  ```

  The identical call without `_action` succeeds and records an action
  (`action-3c5b4fb1-…`, state completed, attempt 1), so the argument is
  accepted by the action layer but rejected by the tool's own validator.
- **Evidence:** result `call_d39362e83be5463e87521c5e` on 2026-12-11
  (`status: rejected`, `error_kind: invalid_arguments`), then
  `call_2639812523b44d6eb0e976d7` (`status: success`, `state: requested`).
  The refusal is cheap (no uncertain effect, the retry ran), so this is
  correctness and prompt-noise, not data loss.
- **Root cause (partly found):** `request_site.tool.json` declares only `site`
  and `reason` with `additionalProperties: false`, while the client-side tool
  list the model is given adds `_action`. `archive/agent-tool-gaps.md` item 1
  found the same shape on `request_credential` on 2026-12-06 but concluded no
  schema offered `_action`; since then the schema builder or the tool list
  exposes it, so the mismatch is live again.
- **Unknowns:** which side adds `_action` to the published schema for write
  tools (the archived note points at `crates/modules/actions/src/lib.rs`
  `supported`, where only `test_owner_purchase` was listed as of `ef1d7d4e`);
  whether `save_site`, `request_credential` and the other critical write tools
  behave the same. Cheapest check: search the tool-schema builder for
  `_action` and diff it against each tool's `tool.json`.
- **Code locations:** `abilities/Web/browser_control/tools/request_site/request_site.tool.json`
  (`parameters.properties`, `additionalProperties: false`); the tool-schema
  builder that injects `_action`; `docs/tool-policy.md` section 9
  (`arguments::add_action_hint`).
- **Proposed fix:** decide one contract and apply it to every tool. Either
  strip `_action` before argument validation and honour `_action.id` as the
  action identity (as the archived spec proposed), or stop offering it in the
  published schema. Prefer the first: one `_action` covers all protected
  writes and a repeat with the same id is the same action.
- **Acceptance:** `request_site` with `_action` succeeds; a repeat with the
  same `_action.id` is recognised as the same action; a test lists every
  `tool.json` with `"critical": true`/`"effect": "write"` and asserts its
  published schema and its validated arguments agree.
- **Release lane:** code (tool schema builder or ability adapters, Rust).
- **Pitfalls:** do not loosen the argument validation itself; unknown
  arguments must still be refused. Keep `test_owner_purchase` working, since
  it is the one tool that already accepts `_action`.

Back to the [improvements list](../README.md).
