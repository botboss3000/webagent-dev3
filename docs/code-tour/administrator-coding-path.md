---
title: "Administrator coding path"
status: living
summary: "Administrator coding path, a part of A plain-language tour of v3"
index: false
---

# Administrator coding path

Part of [A plain-language tour of v3](../code-tour.md).

`src/engine/tools/administrator.rs` composes the Administration module
(`crates/modules/administration/host`): run authority for Administrator calls and
routing of Source Control adapters. `api/repository.rs`
owns tenant repository URLs and minted encrypted credentials; `api/ability_admin.rs`
owns CAS settings. `administrator_services.rs` renews host authorization leases and
polls opt-in content-free repository notices without publishing assistant replies.
`api/administrator.rs` checks authenticated session ownership for private PNG artifacts
and notices.

Static worker dispatch loads only installed Administrator adapters. Git uses no-follow directory
descriptors and exact HEAD/review fences; PTYs retain observation sequences and
bounded output. Confined child processes run under the host-enforced boundary in
`crates/modules/engine/src/sandbox.rs`, entered through the `--sandbox-exec` launcher mode
in [main.rs](../../src/main.rs); approved shell, Python and terminal commands can reach the
development checkout mounted at `/code`;
trusted supervisors cancel descendants. Diagnostics profiles and preview authentication
remain outside the shell-readable workspace. The preview proxy rechecks that the
listener belongs to the same workspace terminal before forwarding.

`build-service/host.py` is installed as a protected host
service, with a root-created Unix listener and narrow frozen-input snapshot channel.
Generated Python bytecode caches are excluded from both protected and direct image
build inputs.
The app and worker do not receive host Docker privileges. Fixed development jobs
are caller-owned, idempotent and revision fenced. Revocation cancels a pending job;
after uncertain effects it retains receipts and rollback material for reconciliation.
V3 Build's work tool records per-session source claims in the protected broker's
durable coordination registry. A final close with the current full-context digest
assigns one durable job ID for that isolated task; other open tasks may
continue independently. Changes only to `web/` release as `ui_deploy`, a hot
operation (`HOT_OPERATIONS` in `build-service/host.py`) that activates a frozen asset
revision without a Rust compile and can run beside a full build; later releases
rebase onto live source. With `scheduler.merge_queued_releases` on, queued
`build_deploy` releases with disjoint paths (at most two per owning session) share one
compile, test and deploy and keep their own receipts (`build-service/README.md`
"Merged releases"). The broker checks exact digests before changing a live
container or asset pointer. Rust
checks live installation and tool authority and renews the job's short lease.
The initiating V3 run keeps its original tool call in a durable
`waiting_external` state. Core loop recovery reads the broker's existing
task and job receipts after a restart, then saves one result under the
original call ID and queues the run. It never repeats `finish`, even when the
loop was replaced between submission and saving the job ID. This does not
depend on an optional workflow module.
The administrator Builds page reads a bounded projection of these durable job
receipts through Rust's admin-authenticated API and the protected broker. Each
new receipt records phase times and whether the pinned image build confirmed
Rust tests. UI-only receipts report Rust tests as not required. A failed image
build before test confirmation reports tests as unconfirmed.
The broker also accepts its service account (checked with `SO_PEERCRED`) for a fixed
list of operator operations; the operator identity must be a configured local operator
(`t480`), and the app can never supply local authority. The broker requires an open
task and exact source digest before checking and applying a bounded text patch. It
saves an apply receipt before the write so restart or timeout cannot silently repeat
an uncertain edit. An unregistered external editor is outside the registry, so the
digest remains the final source-race fence.
