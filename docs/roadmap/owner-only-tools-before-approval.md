---
status: planned
summary: Tools that refuse a joined person of a shared chat only after the owner approved the call - decide for each whether it belongs on the list of tools that are not for joined people
---

# Refuse owner-only tools before the approval, not after

Nothing here is built. Found on 2026-12-26 while building shared conversations.

## Symptom

Somebody who joined a chat asks for something that needs the owner's saved keys or private records. The owner gets
an approval card, approves, and only then does the tool refuse because the person who asked is not the owner. Nothing
leaks, but the owner is asked for nothing.

## Where

Each of these compares the person who asked with the owner after `authorize`, or while it works:

- `abilities/Core/webhooks/tools/shared/webhooks.rs`
- `abilities/Core/credentials/tools/shared/vault.rs`
- `abilities/Core/self_editing/tools/shared/self_edit.rs`
- `crates/modules/abilities/host/base/skills_adapter.rs`
- `crates/modules/cloudflare/host/cloudflare.rs` (its credential and secrets)
- `crates/modules/git_hosts/host/git_hosts.rs` (GitHub and GitLab access)

## Fix

`OWNER_ONLY_TOOLS` in `crates/modules/access/src/authority.rs` leaves a tool out for joined people before any question
is asked ([shared-conversations.md](../shared-conversations.md)). Look at each tool above on its own: one that always refuses
joined people goes on the list; one that refuses only some calls (for example only those that use a saved key) needs its
check moved ahead of the approval instead. The checks inside the tools stay.
