---
title: "Background dispatch extraction, 2026-10-14 (completed)"
status: ledger
summary: "Background dispatch extraction, 2026-10-14 (completed), a part of Engine modularization plan and ledger"
index: false
---

# Background dispatch extraction, 2026-10-14 (completed)

Part of [Engine modularization plan and ledger](../engine-modularization.md).

Task `background-dispatch-dropin-20261014` converts the background-task service's 250ms all-user polling to independent broadcast hints, local worker completion and a five-second durable recovery fallback. Subscription precedes the initial scan. Committed task submission/cancellation/completion and existing origin-run completion notify dispatch. Unexpired foreign leases are retried at a bounded deadline; at most four host workers run. Idle empty scans never launch a service process.

The engine-loop `background-dispatch` component implements `background.plan` interface 1. `webagent-background-contracts` owns bounded, metadata-only DTOs and host plan validation. `webagent-background-dispatch` owns selection/order/deadline policy. `webagent-background-service` is a thin process wrapper using `webagent-engine-service` for bounded inherited pipes and confinement. The linked stable build calls the library directly; the live core excludes the implementation dependency. No runtime dependency on context assembly exists. Its build closure is explicitly declared in the descriptor; contract/host changes require coordinated release, compatible implementation changes use independent engine publication.

Host `background_tasks` retains encrypted arguments/results, tenant identities, authority rechecks, leases/CAS, cancellation, tool execution and postrun delivery. No store, key, state path, permission or credential enters the replaceable implementation. Supporting store initialization remains host-owned and unchanged in this extraction. API catalog/controls and broker recipes register the second fixed interface. A service plan cannot select an active task, exceed capacity, reclaim an unexpired lease or name an out-of-bounds task. Withdrawal holds task records and pauses model work with retained input at required component boundaries. Restoration uses host markers and fresh authority; manual, uncertain or executing-effect work does not auto-resume. Admitted safe reads drain under their existing host authorization checks.

Rejected alternatives: sharing the scheduler's Notify waiter risks consuming another worker's hint; retaining a 250ms timer preserves idle work; moving tool/persistence handling into the service would cross authority boundaries. A crate-only split would not establish independent replacement. Recovery and four-worker bounds are contract invariants rather than user bypass settings.

Initial supported Cargo check `13035ca6-146d-4baf-a200-0512c7888d5e` passed on unchanged inputs, compiler peak 2,117,595,136 bytes, enforced 4,026,531,840-byte cap, zero swap allowance and zero OOM events. Focused job `00769d5d-d085-4f2e-aa27-7cd9a805e66f` compiled with unchanged inputs (peak 3,909,824,512 bytes, zero OOM), passed the idle/wake regression and exposed a stale revision in the restoration test fixture, which is corrected by rereading the run before each transition. Full tests, both optimized modes, live replacement/withdrawal/restoration, healthy release, source promotion and exact release commit remain pending. Fresh baseline: Docker loop CPU 20.08%; a separate ten-second process sample averaged 18.1% (15–21.5%). These are whole-process observations, not attribution solely to this component.
