---
title: "Current component ledger"
status: ledger
summary: "Current component ledger, a part of Engine modularization plan and ledger"
index: false
---

# Current component ledger

Part of [Engine modularization plan and ledger](../engine-modularization.md).

| Component | Group | Boundary | Reason | State |
| --- | --- | --- | --- | --- |
| Context input/accounting/compaction safety and DTOs | shared-contracts | webagent-context-contracts library | Stable shared policy and host validation; changes rebuild actual consumers | Extracted; full workspace suite and optimized foundation linked/live release verified |
| Context assembly algorithm | engine-loop | webagent-context-assembly library | Replaceable implementation; live core excludes this dependency | Deployed; interface 2 / implementation 0.2.0 accounts synthetic context growth; earlier compatible 0.1.1 pilot retained as history |
| Context service | engine-loop | webagent-context-service executable, one supervised process per execution descriptor generation | Independent live updates over inherited private pipes | Real confinement, host integration, replacement, withdrawal and restored retained work verified |
| Background planning contracts | shared-contracts | webagent-background-contracts version-2 library | Bounded metadata and independent host validation | Deployed; full workspace and optimized equivalence verified |
| Background selection policy | engine-loop | webagent-background-dispatch 0.2.0 library | Independent implementation replacement, linked stable calls | Deployed; configurable timing, paired idle/claim measurements, live withdrawal/restoration and process reuse verified |
| Background service transport | engine-loop | webagent-background-service over reusable webagent-engine-service | Confined private pipes without host authority | Strict withdrawal, retained-input pause, selective restoration and process reuse verified |
| Boot recovery DTOs | shared-contracts | webagent-boot-contracts version-1 library | Bounded metadata with independent host validation | Deployed; shared contract paths require coordinated publication |
| Boot recovery selection | engine-loop | webagent-boot-supervisor library | Healthy idle has no deadline; stable build calls directly | Deployed; stable/live equality and independent 0.1.1 replacement verified |
| Boot service wrapper | engine-loop | webagent-boot-service over webagent-engine-service | Confined reusable private pipes | Replacement, withdrawal retention, selective restoration and exact artifact reuse verified |
| Boot event, persistence and Docker authority | engine-loop | Protected boot_host.py plus fixed webagent-boot-host launch authority | Host owns permissions, credentials, desired/uncertain state and effects | Deployed; existing pre-exec sandbox reused and verified |
| Conversation asset contract | shared-contracts | webagent-assets-contracts version-1 library | Validate transitions, safe anchors, receipts and exact host reconstruction | Deployed; compaction/Undo retention and stale unload fences verified |
| Conversation asset planning | engine-loop | webagent-context-assets plus webagent-assets-service | Pure selection/layout planning with encrypted persistence retained in host | Independent 0.1.1 replacement, withdrawal and selective restoration verified |
| Capability contract | shared-contracts | webagent-capability-contracts version-1 library | Validate exact current bodies, inclusion causes and schema order | Deployed; complete guidance and current-source checks verified |
| Capability composition | engine-loop | webagent-capability-context plus webagent-capability-service | Current host-authorized prompt/guidance composition | Independent 0.1.1 replacement and lifecycle verified |
| Provider projection contract | shared-contracts | webagent-provider-contracts version-1 library | Validate native profiles and reference-only source coverage | Deployed; endpoint/credential authority remains host-owned |
| Provider projection planning | engine-loop | webagent-provider-projection plus webagent-provider-service | Replace formatting policy behind a bounded pure interface | Independent 0.1.1 replacement and lifecycle verified |
| API, loop scheduling, authority, storage and recovery | engine-loop | Existing main application | Keep run ownership, credentials, persistence and permission checks authoritative | Remain embedded |
| Existing abilities and module hosts | module-host | Existing supported native/isolated paths | Preserve tool identities, grants and publication behavior | Unchanged by extraction |

Context selection preserves input order and temporary contribution lifetimes. Linked mode borrows original history and schemas and retains incremental accounting. Live requests serialize selected host inputs; Ready replies do not return a replacement history. The core verifies instructions, every report field, request budgets, identities and safe compaction plans before using them.

The service receives no environment credentials or state paths. Private inherited pipes identify the peer. A Linux x86_64 minimal syscall allowlist permits pure computation and pipe IO; alternate syscall conventions and ambient filesystem/network/process creation are denied. Requests, replies, admission, cache count, address space and deadlines are bounded. Cache prefix digests detect same-length history replacement. Run-yield cleanup releases accounting, and adoption retires idle unselected processes.
