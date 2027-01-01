---
status: contract
summary: Plugin/ability package contract, publication lane
covers: crates/modules/abilities/src/ability_access.rs, crates/modules/abilities/src/drift.rs
---

# Drop-in abilities and live publication

The Rust engine discovers validated immutable catalogs at request/model-call
boundaries. New isolated abilities require no main-app compilation. Publish through
the protected broker; source directory edits alone are not installation.
The first general-loader migration requires an engine release.

## Tool folders for compiled abilities

A compiled ability declares each tool in its own folder,
`abilities/<Group>/<ability_id>/tools/<tool>/`, and leaves `tools` out of
its manifest; a packaged ability whose package contract checks the manifest list keeps
it, naming exactly its tool folders. `<tool>.tool.json` holds:

- `name` (the folder name), `description`, JSON-schema `parameters`, optional `strict`.
  Keep `description` to one sentence of at most 160 characters (what the tool does and
  when to use it): it rides every call. Field formats, limits and examples go in the
  tool's `<tool>.skill.md`.
  Every call is checked against `parameters` before the tool runs
  (`crates/modules/engine/src/tools/arguments.rs`), so a schema may use only the keywords
  that check enforces: `type`, `properties`, `required`, `additionalProperties` (a boolean
  or a schema), `items`, `enum`, `minimum`/`maximum`, `minLength`/`maxLength`,
  `minItems`/`maxItems`, `pattern`, `format: "uuid"` and `anyOf`, plus `description`,
  `title` and `default`. Asset validation refuses any other keyword. When the broker
  passes the live release (`--validate-baseline`), an asset-only release, which ships no
  Rust code, may change descriptions, limits and patterns and remove allowed values, but
  may not add, remove or rename an argument, change a type, add an allowed value, make a
  required argument optional or remove a tool definition. Tools of a plugin package whose
  code changes in the same release are exempt, as are `build_work` and `performance_work`,
  whose arguments the build broker validates itself.
- `effect`: `read` or `write`. It says whether the tool changes anything and drives
  recovery (an interrupted write is uncertain and never rerun), batches, background work
  and the repeat guard. It never decides access.
- `task` (optional): `required` or `exempt`, whether the task gate applies (the session
  task list must account for every user request, with a step in progress, before the call
  runs). Absent: a core tool is exempt, otherwise a write is required and a read exempt.
  Mark coordination and housekeeping writes `exempt`. It decides only when the agent's
  Task Progress setting `task_gate` is `changes`; the default, `all_tools`, covers every
  non-core tool. See [tool-policy.md](tool-policy.md)
  for the whole decision path.
- `default_policy` per role (`operator`, `member`, `visitor`): `allow`,
  `require_approval` or `off` (the role never has the tool; `deny` is read as the older
  name). A level with no saved permission for the tool uses its
  role's value, then the next role down. With no role named, a read allows and a write
  requires approval. Agent operators can change it on the Abilities page.
- `owner_tier` (optional): the tiers whose owners' agents may have the tool, with every tier
  ranked above them. It overrides the ability's list.
- `role_access` (optional): the built-in roles that may ever have the tool, for example
  `["operator"]`. A hard limit: no level setting widens it, and the tool is hidden from
  other roles. Without it the ability's list applies, then every role. A custom level
  counts as the built-in role it starts from.
- `agent_access` (optional): on which agents a caller may ever have the tool: `own` (agents the
  caller owns; an invited operator or an administrator does not own it, and nobody owns an agent the app
  made itself) and `app` (the app's own
  agent, for everyone the levels allow). A hard limit like `role_access`. It narrows the ability's
  list, never widens it; absent adds no limit.
- `core` (optional, default false; null counts as false): `true` offers the tool
  in every session without loading it, and skips ability and tier gating. Its own
  policy still applies. Base's harness tools (loaders, background control, chat panels,
  session search, attachments and compaction) set it.
- `repeat_guard` (optional): `risk` (`none`, `low`, `high`; a write defaults to high),
  `hint` (what the agent verifies before repeating) and `warning` (what the user is told).
- `usage_hint` (optional): one line added to argument errors to guide the next call.
- `hints` (optional): extra text for argument errors, kept out of `parameters` so it is only
  sent when a call fails. `arguments` maps an argument name to text for when that argument is
  the one that failed; `actions` maps a value of the `action` argument to text added to any
  argument error on a call with that action. Each text is 1 to 1000 characters and each key
  must name a real argument or `action` value. Added most specific first, before `usage_hint`.
- `record` (optional, default `kept`): the tool's rung on the record ladder, lowest first.
  How much of a stored call is kept once the conversation has moved past it (behind the
  compaction fold, or in a session idle for the storage policy's `trim_idle_days`), and what
  else is recorded:
  - `disposable`: re-runnable lookups; only the outcome fields stay.
  - `summary`: the outcome, short fields, `retention.keep_fields`, and long text cut to its
    last `retention.tail_lines` lines.
  - `kept`: kept whole.
  - `ledger`: kept whole and never trimmed, also by compaction; the action ledger records
    every call with the user requests it answers, and the record outlives its session. No
    guard and no approval of its own. Only writes may use it.
  - `ledger_guarded`: `ledger`, plus the critical tool guard checks the user asked for each
    call, "Remember this approval" is never offered, and outside agents' calls follow the
    Tool guard (what `critical: true` used to mean; that field is gone). See
    [tool-policy.md](tool-policy.md) sections 7 and 8.
- `retention` (optional): trimming details. `keep_fields` and `tail_lines` need `record`
  `summary`; `drop_input_fields` names arguments replaced by their size, such as a written
  file's content (not on the `ledger` rungs). A read whose `path` a later call in the same
  pass wrote is trimmed as disposable whatever its rung. A trimmed output records
  `original_sha256` and `original_bytes` of what it replaced.
- `guard` (optional, `ledger_guarded` tools only): `{"check": "...", "show": [...], "hide": [...],
  "moves_no_money": false}` adds details the critical tool guard must match (`check`, up to
  300 characters) and names parameters it always sees in full (`show`) or never sees
  (`hide`). It can only add to the guard's rule. `moves_no_money: true` says the tool moves no
  money, so the whose-money question is not asked for it (recorded as `none`, skipped); only
  definitions shipped with the app have one, and `mcp_call_tool` is always asked. See
  [critical-tool-guard.md](critical-tool-guard.md).

`<tool>.skill.md` is its optional guidance. The handler stays compiled Rust and lists the
tool in its adapter's `TOOLS`. At startup every listed handler must have a valid folder
and every folder a handler; a missing or invalid folder disables only that tool. Every
tool an ability lists has a `<tool>.tool.json`; a tool not built yet keeps a skeleton (empty
`parameters`, no handler) so its access is declared.
Abilities not yet moved keep the manifest `tools` list and flat `tools/<tool>.skill.md`.

## Texts people read

A setting's `hint` in `config.settings`, and the ability's `migration_note`, are at most two short sentences; an
option's `label` is a few words. A pending ability's `description` and that of one without a skill follow the same
rule. The `description` of an ability with a skill is different: `list_skills` searches it, so write it for the agent.

## Skill modes

Tools and skills have one of four modes: `core` (always in the prompt, locked; set only by
`"core": true` in `<tool>.tool.json` or `<id>.skill.json`), `loaded` (in the prompt without
a request), `on_request` (the agent loads it when needed) and `off`. With nothing saved a
tool or skill is `on_request`. Saved data written before these names (`visible`,
`discoverable`) is rewritten once at startup.

- An ability's own skill `skills/<id>.skill.md` may have `skills/<id>.skill.json` beside it:
  `{"core": bool, "default_mode": "loaded" | "on_request" | "off"}`, both optional and no
  other keys. `core: true` makes the skill core; `default_mode` is its mode when nothing is
  saved. A change counts as a skill edit for the ability's identity.
- A selectable skill `skills/<name>.skill.md` sets its default in front matter:
  `default_mode: loaded` or `default_mode: on_request` (the default).

## Ability access defaults and app tiers

An ability's manifest may declare `default_policy`: the availability the ability starts with for
each built-in role (`operator`, `member`, `visitor`). The only values are `loaded` and `off`.
A capability level with no saved choice for an ability (and no `*`) uses the default for the
first rung it names (the level, then the levels below it); an ability or role without a
declared default is off, so a new ability stays off for existing agents until an owner
enables it on a level. Every new agent therefore starts with: Credentials & Vault, Reply
Buttons, Utilities, User Files, Task Progress and Decision on for every level; Issue Reporting,
Agent Management, Web Search and Web Access on for the Operator level only (members are
treated like visitors); Main Notes off (`controls::DEFAULT_OFF`). A connected service that is only listed (`readiness` pending or
placeholder, no tool the app can run) can be switched off but not on: the save is refused with
"not available yet". Base is always loaded. A level's saved choice lives in its
`ability_exposure` and is capped by the saved choices of the levels above it, so an upper
level can hold an ability off without rewriting the levels below. The Abilities page shows
the resolved availability for the viewed level; turning an ability on or off saves that
level's `ability_exposure` (the Operator level included). Once on, its tools without a saved
permission use their `<tool>.tool.json` defaults and its skills their `default_mode`. The
administrator Ability configuration page edits each manifest's per-role defaults.

Every ability manifest must declare `owner_tier`, the app tiers whose owners' agents may
have it (for example `["free", "administrator"]`, or `["plus", "administrator"]` for a
Plus-only ability); a manifest without it is reported and the ability works for no one.
A tier also gets every ability a tier ranked below it gets (the access policy's
`tier_order`, highest first), so a listed tier grants every tier above it and a new tier
needs no manifest change; an unknown tier counts as the lowest one. The agent owner's tier
decides: an ability the owner's
tier lacks is hidden from the agent with its tools, as if switched off (its saved settings
are kept and return on an upgrade); dispatch still refuses a call with the tier reason. A `<tool>.tool.json` may declare its own `owner_tier`, which
overrides its ability's list; a tool several abilities provide works through any the
owner's tier allows. A manifest may also declare `role_access`, a hard limit on which
built-in roles may have the ability, and `agent_access`, the same limit by agent as a tool's
(above). Administrator-group abilities must list exactly
`["administrator"]` and are hard-coded to need an administrator owner and an
administrator caller (`crates/modules/abilities/src/ability_access.rs`,
`crates/modules/access`). A new paid tier gets no abilities until manifests list it.

The running app compares `/code/abilities` with the published release
it runs (rules in `crates/modules/abilities/src/drift.rs`; `src/ability_drift.rs` rechecks at
most every five seconds).
Edits to a tool's description or `default_policy`, and changed guidance text
(`<tool>.skill.md`, `<id>.skill.md`, `skills/*.skill.md`), apply at once with no notice.
A removed tool or ability, an invalid `<tool>.tool.json`, or a `<tool>.tool.json` whose name,
parameters, effect or `strict` changed turns that tool off at once. Added abilities and
tools stay inactive, and changed code or manifests keep the last build running. Every
change that needs a rebuild is listed in an administrator-only popup
(`/api/v3/admin/ability-drift`); dismissing it hides that change set until the next login
or, with "Remind me at next login" unchecked, for good. A new change set shows again.
The popup's Rebuild button (`POST /api/v3/admin/ability-drift/rebuild`) asks the broker to
release the live checkout as it is (`v3_build_rebuild_checkout`): a dev rebuild publishes
changed ability packages without a restart, and a stable release is a full build that links
the ability plugins (`stable-abilities`) and restarts the app briefly. Only the installation
administrator may rebuild; the broker commits what it released.

## Isolated packages

An isolated package lives at abilities/<Group>/<ability_id>. Retain the
existing <ability_id>.json declaration format, own .skill.md, tools/ guidance
and skills/ selectable guidance. Define each tool in the app's common tool folder,
tools/<tool>/<tool>.tool.json plus <tool>.skill.md (docs/tool-policy.md section 9),
and add plugin.json:

    {
      "id": "example",
      "dispatch": "isolated",
      "protocol": 1,
      "interface": 1,
      "runtime": "python3",
      "entrypoint": "runner.py",
      "effect": "write",
      "tools": ["example_echo"],
      "build": {
        "toolchain": "image-python3",
        "inputs": ["runner.py"],
        "dependencies": [],
        "flags": [],
        "assets": ["example.json", "skills/example.skill.md",
                   "tools/example_echo/example_echo.tool.json",
                   "tools/example_echo/example_echo.skill.md"]
      }
    }

Every tool in plugin.json `tools` needs its tool folder, and its tool.json must be
listed in build.assets so the build generation pins the definition; a missing folder,
an invalid definition or an undeclared tool.json rejects the package. The tool.json
carries the schema (name, description, parameters), effect, default_policy, task,
usage_hint and per-argument hints, so argument errors name the argument and show its
hint like every other tool. Parameters support closed objects, arrays, strings, integers,
numbers, booleans and null; required, enum, numeric bounds and length/item bounds.
References, dynamic schema composition and unknown keywords are rejected.
Tool names cannot collide with native/private controls or another ability.

Protocol 1 sends one bounded JSON request on stdin:
protocol=1, invocation_id, tool and arguments. Return one JSON response containing
the same protocol/invocation_id, status=success|failed|uncertain and output. The process runs
with only its published package and current session workspace, no application
state, encryption keys, credentials or control sockets. Environment variables
are supplied by the trusted bridge. Python uses isolated mode; load package-local
helpers explicitly. Timeouts, invalid frames and process failures conservatively
produce uncertain write results. Use failed only for an authoritative known failure; report uncertain when effects cannot be established. Reconcile before retrying. Generic interface 1
classifies every invocation as a potential write, including pure computations;
each tool's access default comes from its tool.json default_policy.
Background execution is limited to existing vetted native tools.

A standalone Rust crate uses runtime=executable, build.toolchain=rust-1.99,
a simple underscore identifier as entrypoint, and explicit compile inputs including
Cargo.toml, Cargo.lock and every Rust source/include. Dependencies and flags must
be empty in this first manifest interface. Cargo's locked dependency graph belongs
in the lockfile. Builds run offline without application state, credentials, sockets
or network; required crates must already exist in the build cache. Unavailable
dependencies require controlled provisioning. Content-addressed executable
artifacts live outside source releases; identical build inputs reuse artifacts.
A package edit does not compile its Rust callers. Prebuilt executable packages
can instead include the reviewed executable in their declared inputs.

Each model call pins catalog, schemas, guidance and published prompt defaults.
Current grants and revocations are rechecked before effects. Admitted calls retain
their original implementation; removing a package blocks new calls. Old snapshots
and artifacts remain available for recovery and rollback. Visible guidance and
previously selected bundled guidance update at subsequent model calls; agent-owned
skill selections retain their explicit revision fence.

Source configuration templates publish independently and never overwrite saved
runtime configuration. Published prompt defaults merge with saved overrides,
using the first migration's per-leaf default hashes as provenance. Existing
naming jobs keep their settings snapshots; new jobs use current resolved prompts.

GET /api/v3/admin/configuration lists live configuration owners/adoption boundaries.
GET/PUT /api/v3/admin/configuration/<id> reads and publishes configuration with
expected_digest and config. Invalid and stale saves preserve current bytes.
Existing domain APIs remain supported, including package-owned Diagnostics.
Scheduler/cache limits adopt at the next tick/request; lowering admission limits
does not cancel existing runs. Encryption mode is reread before admin writes;
existing mixed-format records and the key are preserved.
GET /api/v3/admin/publication/status reports bounded API/loop catalog adoption.
Broker completion requires both processes to acknowledge the published revision.

Root operators may use lifecycle.py reconfigure --config CURRENT
--candidate-config CANDIDATE --task-id TASK [--dry-run]. Both configuration files
must satisfy the existing protected ownership checks. Reserve an idle maintenance
drain first. Changing the host listener replaces only API; changing the public
origin replaces API and loop. Retained images are reused, rollback containers and
configuration are preserved, and no compilation runs. Storage/socket relocation
and identity changes are rejected before effects; they require a separate explicit
migration rather than implicit movement of runtime data. Resume the broker after
checking readiness and the reconfiguration receipt.

Existing native adapters remain supported. This release does not turn pending
legacy declarations into implemented tools or extract every native handler.
A new engine capability or incompatible protocol still needs an engine update.

## Native Automation ability boundary

Automation uses the fixed host_interface=automation_v1 registration under
abilities/Core/automation/plugin.json. Its standalone crate and complete
test suite live in service/, alongside the package descriptor, schemas and UI.
The application Cargo manifest does not build an Automation binary, and its
image does not copy an Automation distribution. Installations can omit this
ability directory while retaining the core loop and generic background tasks.

This native reducer protocol differs from generic isolated model plugins.
The app owns caller scoping, policy, approvals, namespace CAS, durable events,
background admission and terminal publication. The reducer receives bounded
host-selected state and metadata through stdin, with host-enforced filesystem,
network and subprocess confinement. A declaration cannot select another native
host interface or provide trusted caller identity.

Builds use the locked offline standalone crate and its complete test suite.
Content-addressed artifacts resolve from the active immutable publication.
Compatible implementation updates preserve activation identity and schedules;
admitted calls retain their pinned executable. Missing or disabled packages
reject new calls. An installed, enabled package keeps its tool schemas in the model's
tool list whatever its health; a call made while its health probe is failing or stale
(probes run every 60 seconds and stay valid for 90) fails with an error instead. Installation changes rotate activation identity, invalidate
health and deactivate retained work. Legacy copied files remain rollback
material and cannot become an executable fallback.

The initial extraction requires a coordinated app release for the native host
registration. Subsequent compatible package publications use plugin_deploy
without replacing the API or loop. External event adapters, clone runners and
device execution remain unavailable. This section documents the candidate
contract; release receipts and live acceptance establish installation status.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
