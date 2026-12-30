---
title: "Fixed execution boundary"
status: living
summary: "Fixed execution boundary, a part of V3 workflow and storage decision (Phase 0)"
index: false
---

# Fixed execution boundary

Part of [V3 workflow and storage decision (Phase 0)](../workflow-foundation.md).

The Rust runtime owns admission, attachment handling, context assembly, model
dispatch and output, pre-tool authorization, tool-result handling, and final
publication, in that order. A model may return tools and repeat the context/model
portion of the loop. The Rust tool worker (`crates/modules/worker`) executes only a dispatch authorized
by Rust. It cannot admit work, alter policy, approve itself, or publish chat.

Each checkpoint records a typed, versioned input digest and a Pass or Reject
decision in the private run document. The receipt binds the run generation,
policy revision, turn, and call index. A receipt is evidence of a decision,
not an authorization token. Tool dispatch rechecks live permission, agent
visibility, session mode, cancellation, and shutoff. An approval is bound to
the relevant revisions; a changed restriction invalidates it. Recovery may
resume a safe read, but an interrupted write remains uncertain until resolved.

The installed module set is `message_visibility_v1` (model dispatch) and
`closing_status` (publication), from `config/engine/loop-runtime.json`
`workflow.modules`. Module configuration names only fixed
checkpoints; unknown checkpoints and uninstalled modules fail validation.
A later module adapter must accept a versioned checkpoint input and return
a bounded typed contribution or decision. It cannot skip or reorder checkpoints,
mutate another plane, lower a native denial, or publish directly. Module errors
must have an explicit fail-closed or optional-skip policy before installation.

Context contributions have History, Run, Turn, or Call lifetime. A History
contribution is committed by its owning producer before projection and is not
reinserted as an instruction. Run contributions last one run; Turn and Call
contributions expire at their respective boundaries. Only trusted Rust
producers can submit contributions. Model text, tool output, and client JSON
never become trusted instructions by default. The projection leaves durable
history intact. The current module list contributes nothing.

Final output is accepted by the Rust publication service only after nonempty
and size checks. The run state, private model interaction, and one terminal
assistant chat row commit in one user-plane transaction. A failed commit keeps
the caller's recoverable run unchanged. Drafts, tool results, failures, and
cancellations remain private.

Workflow defaults are embedded in the binary. An authenticated, validated
application-plane override may tighten limits within shipped ceilings. The
effective policy revision is a digest of resolved settings, not an independent
counter. Live changes are read at loop boundaries; the current limit is checked
again before publication. Tool denials remain mandatory. Named Auto mode waives
only per-tool Ask checkpoints after live denial checks; other modes retain
approval semantics. Model selection remains pinned at admission. Base prompts, saved agent slots,
selected guidance and permitted schemas resolve from current sources at each
model-call boundary; dispatch rechecks their source and authority fingerprints.
Permanent selection identities survive compaction and restart without freezing
their text. See [live model-call context](../context-assembly.md). Live revocation
still applies before dispatch.
