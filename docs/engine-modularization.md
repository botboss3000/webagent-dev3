---
status: ledger
summary: Engine interfaces, boot/background-service extraction ledger
---

# Engine modularization plan and ledger

Status: the catalog foundation and first context extraction pilot are implemented, deployed and verified in development v3. Production and v2 are excluded. Later extractions remain gradual, assessed work.

## Decisions and boundaries
Use gradual extraction when substantial work benefits from a clean boundary. The broad organizational groups are engine-loop, module-host and shared-contracts. Group membership does not imply another process or a runtime dependency. Do not automatically turn every edited function into a plugin.

Abilities and engine components share immutable broker publications but occupy separate namespaces. Engine descriptors never grant model-callable tools, tenant authority, credentials, filesystem access, or arbitrary host operations. The first registered operation is context.prepare. Additional engine interfaces require a reviewed host contract and registration.

An implementation may run behind an isolated live wrapper or link into a stable executable. Cargo crates create compilation boundaries; process boundaries provide independent replacement and isolation. Select one root build mode: default linked-context, or --no-default-features --features live-context. Reject mixed or missing modes.

## Boot supervisor extraction in progress
The boot.plan version-1 bounded metadata contract, Rust recovery-selection library
and confined reusable service wrapper separate supporting policy from host-owned
Docker authority, persistence, desired state and uncertainty fencing. Stable root
builds call the library directly via --boot-plan. Healthy idle selection has no
deadline. The real host/console integration, catalog adoption, behavior equivalence,
replacement, withdrawal retained-input pause and selective restoration remain pending.
The snapshot listener measured blocked waits and approximately 0.15% CPU; no listener
backend change is warranted by the reported busy-loop hypothesis.

## Current component ledger

Moved to its own page: [Current component ledger](engine-modularization/current-component-ledger.md).

## Lifecycle and failure rules
Compatible replacement pins admitted work to its descriptor and artifact. Later calls adopt the replacement; old generations drain. Invalid catalogs retain the last valid revision and fail adoption rather than partially switching. Deliberate removal is a valid empty component catalog, not an invalid update.

Disable/removal pauses affected queued/running work at a component boundary, rechecks before both normal and System model dispatch, and preserves accepted messages. Restoration requeues only host-marked component pauses after a fresh check of the chat and the model authorization and run-revision fencing. Manual pause, stop, uncertainty and external effects cannot be automatically resumed. Missing/unhealthy services never silently fall back to linked code; supervised retry is bounded.

Runtime controls live under the data root in config/engine-components.json, independently of package metadata. Source defaults initialize only an absent control file. Administrator edits fence both runtime revision and catalog revision; package installation/removal remains broker-owned.

## Build and publication contract
The broker discovers workspace source closures and actual Cargo dependency/dep-info inputs. Contract changes require coordinated core release. Compatible service/assembly-only edits use independent compilation and immutable artifact sealing without replacing API/loop/gate. Build cache keys bind source, lockfile, toolchain, flags, recipe and runtime assets; artifact hashes are checked before reuse and activation.

Engine descriptors are under plugins/engine, separate from abilities. They declare interface/implementation identity, organizational group, runtime requirements, build inputs, modes, limits and sealed executable identity. Validate duplicates, missing/cyclic runtime requirements and supported invocation contracts before activation. Store source and index with the final sealed immutable revision; verify API and loop adoption.

## Verification and progress
- Existing assembly/compaction characterization retained. New contracts tests cover Unicode, ordering, cache reconstruction, ephemeral budgets, stale/forged plans and owned transport equivalence.
- Real service tests cover process reuse, same-length history replacement, invalid invocation, filesystem/socket/network/exec/fork denial, and alternate syscall convention denial.
- New host tests cover dependency graphs, sealed artifact tampering/removal, selective pause/restoration/access changes and revision-fenced controls.
- Broker Python regressions passed during foundation work; exact counts and final receipts belong in the completion entry below.
- First supported root Cargo check on unchanged inputs reached all extracted crates and failed only API IO/serde error conversion. Persistence moved behind an anyhow boundary. Corrected all-workspace check `b2a0b7fa-b8ec-40aa-99ed-8cb6676f2835` completed on unchanged inputs (compiler 1m18s; measured peak 1,899,069,440 bytes). All workspace tests remain pending.
- Historical unacquired orphan FIFO requests blocked the first check. Corrected waiting-only FIFO semantics with three real SQLite regressions; actual held orphan scopes still block. No historical task source or rows were discarded.
- The waiting draft was preserved and fenced through supported handoff into engine-catalog-modularization-final-20261013, then its exact reviewed patch was reapplied.
- Installed broker foundation admits new crate inputs. Application release, linked/live tests, load measurements, live removal/replacement/restoration, source promotion and release commit remain pending.

## Measurements and completion evidence
Record cold and incremental compile/link/test duration, cache reuse, rebuild fan-out, startup/IPC latency, throughput and memory for representative concurrent calls. Compare actual main binary/image/container identities before and after one compatible service-only edit. Do not promise a predetermined speedup or certify a hot lane from metadata alone.

Completion entry: the first pilot and agreed runtime acceptance are complete. Exact release/commit evidence and remaining measurement limits are recorded below. Historical investigation notes retain their status at the time; the completion evidence supersedes earlier pending notes.

## Maintenance rule for subsequent work
Before substantial engine changes, consult this ledger and assess whether extraction helps the concrete change. Record the component hierarchy, crate/process boundary, build/runtime requirements, rationale, rejected alternatives, progress, measurements, release evidence and next step. Keep the ledger and affected repository/publication guidance current. After implementation publication and user review, complete documentation work in a separate maintenance task/activity tied to exact release identities. Keep the implementation task closed; indexing and reviews do not gate its completion. A future extraction is an assessed opportunity, not mandatory adjacent cleanup.

### Verification notes, 2026-10-13

- Broker-owned immutable engine membership pins descriptor/artifact hashes and explicit withdrawal tombstones. Known withdrawn dependencies are unavailable; unknown dependency names remain invalid. Reinstallation clears only the matching tombstone.
- Linked status reports its compiled library version and executable generation separately from installed live package metadata. Independent implementation publication requires current live adoption receipts; linked consumers require coordinated release.
- A same-identity service keeps its running process and refreshes its validated respawn path when a new publication replaces the old immutable root.
- Workspace test job `77217b86-a0ef-4646-8ece-86709a78a639` compiled successfully (measured peak 3,592,650,752 bytes), then was cancelled during runtime-test resource admission. No tests ran, and this is not a passing test receipt. Compilation and runtime accidentally shared a resource profile; the broker correction separates recipes using recorded phase evidence without reducing protected reserves.
- Host confinement denies application state contents and filesystem effects; loader-required metadata calls may still observe filesystem metadata. It is not a private mount namespace. Real standalone service and host confinement probes passed in job 17151f20-7497-4b03-83ad-07545041eebe; combined host/service integration and deployed live startup remain pending.

### Continued verification and bounded repairs

Moved to its own page: [Continued verification and bounded repairs](engine-modularization/continued-verification-and-bounded-repairs.md).

### Foundation release and independent implementation proof, 2026-10-14

- Foundation release bd4180fd-ed7a-442c-a576-fc00bc2a5d77 completed unchanged inputs, healthy API and loop in live mode, exact source promotion and receipt-bound commit d361a442684fba66cbf277038fa757b688713b28. Foundation ownership completed separately. The fresh full suite passed 866 tests, zero failed, with five existing ignored checks. Optimized prepared cases matched across modes (linked 309 microseconds, live 1,892 microseconds); linked did not launch a service and live reused and drained its child.
- The complete-tests-v4 certificate includes ten actual Cargo test executables, service integration service-f3f2a72813c6e6d8 and the exact official debug service support binary. Every manifest/output hash matches the sealed certificate. Actual retained-test replay is not yet claimed. API packaging ran under the exact 4,026,531,840-byte dedicated BuildKit ancestor cap, reached that ceiling with zero OOM events/kills and completed; loop packaging peaked at 478,597,120 bytes.
- Normal authenticated runtime acceptance passed access denial 401, CSRF denial 403, stale revision 409, accepted-input retention while disabled, selective component restoration with one exact bounded assistant reply, and preservation of manual pause/cancel. Fixtures were recycled; enabled state restored and content-free aggregate of 66 tenant databases showed no active/unresolved run or unacknowledged command. Historical terminal publication records are inert and do not dispatch work.
- Functional Functions controls and API/loop adoption were verified. Dark-theme button contrast failed visual acceptance; this scoped asset correction gives engine controls their own theme-aware readable button styling. Visual dark/light verification remains pending publication.
- The compatible 0.1.1 assembly pilot reserves the exact selected UTF-8 instruction capacity once, preserving order, payload, selection and accounting. It changes no host/shared contract or Cargo manifest. Independent build, unchanged core identities, live adoption, deliberate withdrawal/reinstallation, retained-work behavior and measured process overhead remain pending actual publication evidence.

### Completed release and acceptance ledger

| Release | Outcome and verified commit | Evidence |
| --- | --- | --- |
| Foundation bd4180fd-ed7a-442c-a576-fc00bc2a5d77 | Healthy live API/loop, optimized linked artifact retained; d361a442684fba66cbf277038fa757b688713b28 | Fresh workspace 866 passed, zero failed, five existing ignored; optimized prepared results equal; complete test manifest and debug support sealed |
| Broker routing 9ce4a271-9e00-4b99-9408-a87d2c79c85d | Protected source publication, no application replacement; 7a72b6d6330690318f7dabb2488098b3503d57ba | 148 focused guard regressions; ordinary ledger notes need known compiler exclusion, embedded docs/contracts/core and missing attestation stay on the core lane |
| Independent implementation/UI 66905164-09f7-4ba8-bd2b-952d2850cab5 | Live 0.1.1 and readable controls published; bdead89416a7b4ea38864ec3d6712a790eb1bf21 | Actual plugin_deploy, 10 scoped context tests passed, new service SHA 0a78af0ff27721b26d350fff10fd11903f57c6f3169ac28d0c058f16adf1bbc1, both consumers adopted, actual running child executable matched |
| Registered withdrawal 49be9837-b197-4116-a122-1dafb48b6cb3 | Descriptor removed and tombstone published; cb98f2d639e6244ce4574c4a8b7db06bb8052f01 | Actual catalog components empty/withdrawn context-assembly, both consumers adopted, old idle service retired without another prepare, accepted input paused with one user and zero assistant replies |
| Restoration 271423e1-26dd-4935-bed2-cb5e0e1b7c64 | Same verified component reinstalled; a3ab07dbcfb7c970501d3b73518ca3a07f649e78 | Supported immutable artifact reuse, matching tombstone cleared, retained input automatically completed with exactly one bounded reply, stable repeat and fixture cleanup |

Each successful release above promoted only its exact reviewed paths, received a verified receipt-bound commit, and completed its ownership transaction. No push occurred. Unrelated viewport and v2 reference edits were preserved. API, loop and gate container IDs/images, and API/loop main binary hashes, remained exactly unchanged across the broker-only, implementation/UI, withdrawal and restoration publications.

The runtime controls passed normal authenticated 401/403/409 checks, retained-work pause and selective restoration. Manual pause and cancellation did not resume. Functions buttons passed actual dark/light visual checks and keyboard focus; the original theme was restored. After restoration the component is enabled, installed, available in live mode, implementation 0.1.1, with zero affected work and current API/loop adoption. Test conversations were recoverably recycled. A bounded read-only aggregate of 66 tenant databases found no queued/running/recovery/waiting-external work, unacknowledged commands or unknown statuses. Historical terminal publication ledgers are inert; no private payloads or keys were read or changed for this audit.

### Measurements and limits

- Independent 0.1.1 service plus UI publication took 60.22 seconds, including the actual contracts/assembly/service tests and service-only compilation. Its new immutable build key was 8a188dee5acb73a12d7a0bc6595e4532ddc81f0b2051ddb978e5b91dc7a2fe36. Reinstallation reused that already verified artifact rather than recompiling unchanged code. This demonstrates the boundary and cache reuse; it does not establish an overall application build-speed multiplier.
- The saved standalone published-service measurement used twelve synthetic public history items and a 2,106-byte request. One process was reused: process startup plus first call 1.024 ms; twelve warm calls median 60 microseconds, maximum 92.16 microseconds and total 0.792 ms; twelve pipelined frames total 0.689 ms. Every prepared reply matched, accounting was released and the process drained; observed peak RSS was 2,428,928 bytes. A preceding repeat had first-call 2.89 ms and warm median 80 microseconds, illustrating variation. These measure pure standalone pipe protocol/computation, excluding host admission, scheduler behavior, model/network latency, real user workload and cold OS cache. This twelve-call measurement does not establish full application overhead or overall build speed. Twelve calls do not require twelve processes.
- The actual hosted loop service process executable matched the new published artifact after a normal accepted fixture; observed RSS was 2,813,952 bytes and peak 3,088,384 bytes. Public APIs do not expose per-call implementation provenance, so the proof combines current adoption, accepted behavior and safe running-executable hash.
- Complete-tests-v4 retains and validates the exact Cargo test closure including the official debug service and integration executable. No existing supported foreground lane replays that certified closure without a coordinated application release, so a complete retained-test replay is not claimed. Missing historical unsealed outputs were never retro-certified.
- Live non-administrator and live permission-revocation fixtures were unavailable and are not claimed. Existing fresh unit coverage passed access revocation, both credential-await removal fences, manual/uncertain pause preservation, invalid/forged candidate rejection, generation pinning, safe cancellation and confinement. The live runtime fixtures used authorized administrator access.

Evidence lives under build-jobs/coordination/checks/engine-catalog: settled inventories and index-review records; parent-workspace-test-proof-bd4180.json; live-proof-identities-before.json and live-proof-identities-after.json; live-service-process-proof.json; service-overhead-results.json; withdrawal-runtime-proof.json and restoration-runtime-proof.json; api-acceptance results. Durable release receipts are build-jobs/<release-id>.json. No runtime data, credentials or inspection snapshots entered a commit or image.

### Background dispatch extraction, 2026-10-14 (completed)

Moved to its own page: [Background dispatch extraction, 2026-10-14 (completed)](engine-modularization/background-dispatch-extraction-2026-10-14.md).

### Background dispatch polling foundation and paired measurement

Moved to its own page: [Background dispatch polling foundation and paired measurement](engine-modularization/background-dispatch-polling-foundation-and-paired.md).

### Event wait continuation after deployed polling acceptance
Foundation release `12c75d79-fbfb-4c11-9598-2fd492e36d28` completed supported verified reuse from `04d55ae7`, reran all 15 Rust test executables (876 passed, zero failed, five ignored), passed optimized linked/live equivalence and completed both packaging cap proofs with zero OOM. API/loop readiness and both component adoptions passed. All 33 promoted paths matched the frozen task, final application candidate and exact commit `758bc58726cbaafe2e47af70ae51a9fb05c39b46`; separate read-only inspection backups do not enter the application input identity.
Twelve disposable API journeys verified one exact background workspace read, matching controls, successful delivered result, the eight-field owner projection and one persisted final reply. Exact scheduling overrides and temporary Diagnostics package/configuration were restored before CPU capture. A partial preparation set and one terminal provider HTTP 503 are retained separately and excluded from the final timing set; no uncertain write was replayed. The successful set's queue-to-claim mean/median/max were 155/125/290 ms. Three quiet 30-second loop CPU samples were 18.97%, 19.07%, 18.55% of one core; API samples were 6.36%, 6.22%, 6.41%. Runtime/catalog identities stayed stable and active run/task counts were zero before/after; sampled build phases were absent.
The continuation changes only the host wait: subscribe before the first durable scan, listen independently for broadcast hints and worker completion, and retain the existing planner-selected recovery bound of at most five seconds. Authority, persistence, leases, concurrency, library contract and service artifact remain unchanged. A private receiver seam makes the idle/storage-and-wake regression independent of unrelated global test hints. Fresh focused/full release verification, matched deployed event CPU capture before adding event task history, event latency comparison and actual replacement/withdrawal/selective-restoration acceptance remain pending.

### Deployed event wait and live lifecycle evidence

Moved to its own page: [Deployed event wait and live lifecycle evidence](engine-modularization/deployed-event-wait-and-live-lifecycle.md).

### Background dispatch completion evidence, 2026-10-14

Moved to its own page: [Background dispatch completion evidence, 2026-10-14](engine-modularization/background-dispatch-completion-evidence-2026-10.md).

### Boot idle completion evidence, 2026-10-14

Moved to its own page: [Boot idle completion evidence, 2026-10-14](engine-modularization/boot-idle-completion-evidence-2026-10.md).

### Configurable background recovery cadence, 2026-10-15

Moved to its own page: [Configurable background recovery cadence, 2026-10-15](engine-modularization/configurable-background-recovery-cadence-2026-10.md).

### Rescan configuration completion and reliability boundaries

Moved to its own page: [Rescan configuration completion and reliability boundaries](engine-modularization/rescan-configuration-completion-and-reliability-boundaries.md).

## Optional Automation extraction boundary

The Automation reducer is a standalone ability crate at
abilities/Core/automation rather than an application Cargo binary.
src/ability_plugins.rs validates its fixed automation_v1 registration and
immutable artifact identity; crates/modules/extensions/host/modules.rs owns lifecycle, scoped reducer
transport, namespace CAS and health. The loop retains durable event scanning
and background admissions. Generic background tasks do not depend on Automation.

The ability owns schedule/event matching, reducer transitions, schemas and UI.
The host retains policy, identity, approvals, encrypted storage and effects.
Compatible implementation replacement preserves activation identity; disable,
uninstall and reinstall withdraw prior activation. A removed package cannot
use the historical copied executable. Arbitrary executable plugins receive no
background authority from this fixed native registration.

The package boundary permits independent implementation updates; a crate split
alone would not. Shared interface changes require coordinated publication.
The candidate retains the previous runtime as rollback material; installation,
measured timings and API/loop adoption remain subject to release acceptance.

## Live context completion — 2026-10-16

The context-assets, capability-context and provider-projection components are
implemented, independently replaceable and deployed. Their version-1 contracts
separate pure policy from host-owned authorization, credentials, encrypted state
and run/publication authority. Each has a linked library and reusable confined
service wrapper, its own declared build closure and limits, and no runtime
component dependencies. Context assembly uses interface 2 for exact synthetic
provider-growth accounting. See [live model-call context](context-assembly.md)
for the complete execution route, configuration and operator guidance.

Rejected alternatives: storing loaded skill text permanently would hide live
updates and lose freshness after compaction; persisting synthetic instructions
as chat would duplicate them during replay; one provider-neutral message format
would discard native placement/reasoning rules. Linking implementation constants
into the live host would cross the independent replacement boundary. Read validated
frozen descriptors for offline proof identity instead. Stability of unchanged
bytes/order is verified; provider cache-hit rates and workload speedups are not.

Main release 8a7c2d23-c936-4471-bbeb-d4aa8624aa83 / commit
4a8a1c558927a457b3ee3cad9548dda3db7e3719 shipped the implementation.
Independent compatible replacement 94bbf01f-d3b1-443e-82b0-d4477b6c57aa /
014c9481787a7455c6a641471bd54456b1226afb retained API/loop/gate identities.
Actual descriptor withdrawal/restoration passed separately for all three new
components, preserving input and selectively restoring eligible work.

Final correction be5e2765-66c3-4c12-b88c-6108b6475d3d /
69389a4942ee9ed40ac84b508d02bf4c9df0c09c passed 941 tests with five ignored,
default/live early checks, both optimized proofs, and unchanged input checks.
It reused all six verified service artifacts. Live prompt/skill refresh,
compaction, unload, conversation retention, public pause markers, exactly one
final reply after restoration, and manual/cancel negative controls passed.
API, loop and gate were healthy; source promotion and the exact commit were
verified; all source reservations were released. No push was performed.

The full separately published Code Verification skill remains unchanged.
Evidence: build-jobs/coordination/checks/0aff5b55dbbd9e373305015ef269e15defce4a2cdeed1d9997d330640c824c1e/context-lifecycle/.
Documentation/index/review follow-up was separately authorized on 2026-10-17.
Historical pending notes above retain their meaning at the time and are
superseded by this completion evidence; index/review status needs its own receipts.

## Exact results, RPC metadata and session recovery — 2026-10-19

Moved to its own page: [Exact results, RPC metadata and session recovery — 2026-10-19](engine-modularization/exact-results-rpc-metadata-and-session.md).
