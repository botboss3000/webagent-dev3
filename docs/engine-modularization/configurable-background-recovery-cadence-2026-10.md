---
title: "Configurable background recovery cadence, 2026-10-15"
status: ledger
summary: "Configurable background recovery cadence, 2026-10-15, a part of Engine modularization plan and ledger"
index: false
---

# Configurable background recovery cadence, 2026-10-15

Part of [Engine modularization plan and ledger](../engine-modularization.md).

The host reads scheduler.background_rescan_interval_ms from the live
config/engine/loop-runtime.json. Missing fields retain the 5000 ms bootstrap default;
explicit values accept every positive u64 whole-millisecond interval without a
five-second ceiling. Source publication preserves saved runtime configuration.
Typed loop-settings and generic configuration writes emit wake hints; scheduler
file adoption emits another hint after installing the new runtime value.
Hints, worker completion, cancellation and nearer foreign lease deadlines retain
priority. The existing component-failure cooldown remains a separate earlier
retry, including expiry across an availability check.

The metadata-only background contract is version 2 and carries the host's
effective interval. The pure library implementation is 0.2.0; its reusable
service wrapper and linked direct calls share that contract. Permissions,
credentials, encrypted persistence, leases and run authority remain in the host.
Individual timer chunks are bounded internally without triggering intermediate
storage scans or imposing a configuration ceiling. A shared-contract change
requires coordinated publication; it cannot be certified as a compatible
service-only replacement. Cargo package versions and dependency lock are unchanged.

Progress: isolated checked implementation applied. Focused Rust check
515a79df-214f-47e0-8b30-d4388a7c0400 passed 29 selected tests on unchanged
inputs, including timer adoption, configuration validation, failure retry and
retained-input restoration. Eighteen broker registration/closure/retention tests
passed. Full release verification and transported contract equivalence remain
pending. Deployment, live adoption/lifecycle acceptance and fresh 250/5000/15000
ms CPU/latency measurements remain pending; historical measurements above do not
establish the performance of this revision.


Configuration release eaf59d85-6398-48bf-9d93-cbc2032ab156 completed healthy
coordinated publication and exact 14-path commit d4e5fb43059dafb79eb12ccd271a64ae0784f879.
All 894 unique Rust cases, optimized linked/live equivalence,18 focused broker
checks and required frontend verification passed. Live typed/generic saves
accepted positive u64 milliseconds, rejected invalid/stale inputs and preserved
unrelated settings. Quiet loop CPU means at250/5000/15000 ms were19.70/12.68/12.54%
of one core (three30-second samples each). Twelve strict reads per setting
all passed; mean queue-to-claim was31.7/31.3/33.6 ms, maxima37/37/58 ms.
These sequential shared-host observations do not prove exact deployed timer
cadence; delivered tasks leave the planner scan and no authenticated effective
deadline endpoint exists. Deterministic timer/adoption tests cover that boundary.
Preparation is excluded; all37 owned measurement sessions are recycled,
Diagnostics selection/executable/metadata and tool overrides restored, unrelated
runtime settings preserved and interval restored to5000. The disk-guard timer
returned to its original active state. The next required lifecycle publication
withdraws only the background descriptor; its exact sealed interface2/0.2.0
artifact f988bf2e438d716293d67f336438bdbd508e34a553ddc73eeaf4c6aa96cfb3de
is preserved for supported verified reuse. Three retained-input/manual-control
and selective restoration checks remain pending.


Withdrawal cb791363-67ca-47ce-bd98-996ca9bf1c1e completed through
plugin_deploy with verified unchanged boot/context artifacts. Exact commit
432249f0f67f4cebe1b2fb5d49d883348a64e2b1 records descriptor removal and its
required feature-map target removal. API/loop/gate IDs, images and core hashes
remained unchanged; both catalog adoptions matched and the old background
process retired. Three accepted inputs retained exact public component pauses
and zero replies; explicit manual pause/cancel removed markers and stayed fenced.
Restoration reinstates the exact interface2/0.2.0 sealed descriptor, verified
artifact pin and original feature map. Selective restoration and final fixture
cleanup remain pending; ownership renewal remains active.
