---
status: not pursued
summary: Repeat guard: step 1 (schema-free canonicalization) built; step 2 (schema-aware) not pursued 2026-12-23
---

# Schema-aware normalization of repeat-guard identity

**Not pursued 2026-12-23** (roadmap triage with the user). Step 1 (schema-free canonicalization) is built and described in `docs/tool-policy.md`. Step 2 (schema-aware) is rejected. What would bring it back: repeat-guard misses measured on calls that differ only in ways the schema treats as equal.

**Review 2026-12-20 (session "Roadmapper").** The review found no recorded case of a duplicate the guard missed, and recommends closing step 2 apart from one small rule (keep `null` where the declared type includes `null`). Evidence and the rule: `work/roadmap-prs/repeat-guard-schema-aware/` in the control project.

Status: proposed (step 1, schema-free canonicalization, is implemented in task
`repeat-guard-reason-and-normalization`; step 2 below is not started)
Category: correctness risk, workflow friction

## Symptom

The repeat guard keys a call on the tool name plus its arguments after removing the
runtime's reserved fields. Two calls that a tool's own schema treats as one call can
still produce different keys, so the guard misses a functional duplicate (or, with an
over-eager rule, would hold two genuinely different calls). The first pass only fixes
the representation-independent cases (`3` vs `3.0`, an explicit `null` object member vs
an omitted one). Anything that depends on the tool's declared schema still falls through:
for example an optional argument whose schema has a `default` that the tool applies when
the argument is omitted, or a declared integer field that arrives as `3.0` inside a
nested object.

## Evidence

- Identity: `crates/modules/engine/src/tools/retry_guard.rs`, `strip()` and `key()`.
  Step 1 canonicalizes a copy for identity: object members whose value is `null` are
  treated as omitted (recursively), integer-valued numbers (`3.0`, `1e3`) match their
  integer form, and negative zero keeps its own identity. The executed and stored
  arguments are never changed.
- Executed arguments are stripped of the reserved fields in
  `crates/modules/engine/src/tools/dispatch.rs` (`remove("_execution_mode")`,
  `REPEAT_ARG`, `REPEAT_REASON_ARG`) and validated against the tool's schema in the same
  function; validation therefore always sees the original representation.
- Tool schemas are available at dispatch time via
  `webagent_abilities::tool_definitions::get(name)` (used in `dispatch.rs` and
  `src/engine/tools/mod.rs`); the guard itself currently receives only name and args.
- `docs/tool-policy.md` section 5 documents the guard's identity and high-risk behaviour.

## Root cause

The identity function is schema-blind. It cannot know whether two spellings of an
argument are the same value to the tool (declared `type`, `enum`, nested `type`),
whether an omitted argument and an explicit default are the same call, or whether a
`null` is "not given" or "clear this field". Step 1 deliberately stops at rules that
hold for every JSON schema; step 2 needs the schema.

## Unknowns

- Does any tool apply a schema `default` to an omitted argument before it runs? If none
  does, omission and an explicit default are *not* equivalent and must stay distinct.
  Confirm per tool by reading the handler, not the schema alone.
- Does any tool treat `null` as a meaningful value ("clear") rather than "not given"?
  `crates/modules/engine/src/tools/arguments.rs` treats `null` as not given for an
  optional argument, but a handler may still observe it.
- How expensive is a schema lookup per guarded call (it is a map lookup today, but the
  plan must not add a second schema read per call if the dispatch result can be reused).

## Proposed fix (step 2)

Normalize a **copy** for identity only, using the tool's declared schema:

1. Pass the tool name and schema into the guard's key computation (reuse the definition
   already resolved in dispatch; do not look it up twice).
2. Walk declared properties by `type`:
   - `integer`: a number with a zero fraction is rewritten to its integer form; a string
     is never coerced.
   - `number`: compare by numeric value (`1.5` and `1.50` already match).
   - `boolean`, `string`, `enum`: no coercion; `"3"` and `3` stay distinct.
   - `array`: normalize each item against `items`; order stays significant.
   - `object`: normalize declared properties against their subschemas; an undeclared
     property under a permissive `additionalProperties` keeps its value unchanged.
3. Treat an object member as omitted when its value is JSON `null` **only if** the
   property's schema does not give `null` meaning; leave `null` alone for a property
   whose type includes `null`.
4. Apply an omitted-vs-default rule only for a property whose handler verifiably applies
   the schema `default` (see Unknowns); otherwise keep omission and an explicit value
   distinct.
5. Keep the existing reserved-field stripping and the reserved arguments
   (`_repeat_of`, `_repeat_reason`, `_execution_mode`) out of the identity.

### Alternatives

- **Do nothing beyond step 1.** Cheapest; leaves nested and schema-typed cases open.
  Acceptable if no real duplicate is observed.
- **Canonicalize at validation time and dispatch the canonical copy.** Rejected: it
  changes what a tool receives and what history stores, and some tools may care about the
  representation.
- **Let each `tool.json` supply a normalizer or key.** Rejected: a new per-tool surface to
  validate, version and document for a rare case.

## Acceptance

- `3` vs `3.0` and explicit `null` member vs omitted member match in one run (step 1;
  tests exist in `retry_guard.rs`).
- A step-2 rule matches only inside a declared `type`; `"3"` vs `3`, `[]` vs `[null]`,
  array reordering and `null` on a nullable property stay distinct (new tests).
- The executed arguments and the stored history row are byte-for-byte the submitted call
  with reserved fields removed; identity normalization never escapes `key()`.
- No new schema read per guarded call; a guarded call that is not a repeat behaves
  exactly as today.
- `docs/tool-policy.md` section 5 describes the final rules.

## Release lane

Normal code release: engine module (`crates/modules/engine`) plus root wiring and tests.
Step 1 is already in that lane. Docs under `docs/` travel with the same release.

## Pitfalls

- Reading the schema at key time can race a live ability change; the run should keep the
  definition it dispatched with, not re-resolve it.
- Normalizing a value the tool will not accept hides a validation error; keep validation
  on the original arguments.
- Integer coercion must not collapse floating values outside the `i64` range or `-0.0`
  into `0`.
- A schema `default` is a documentation hint unless the handler applies it; do not equate
  omission with the default by assumption.
- Changing the identity algorithm changes stored `run["retry_guard"]` keys within a run;
  apply a new algorithm only at a release boundary, never mid-run.

Back to the [documentation index](../index.md).
