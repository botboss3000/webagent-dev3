---
status: not pursued
summary: Database statements per model call (2026-11-28) - reductions measured and not pursued
---

# Database statements per model call: reductions not pursued (2026-11-28)

**Not pursued 2026-12-23** (roadmap triage with the user). Rejected: the measured reductions left are too small for their risk. What would bring it back: a new measurement showing statements per model call as a limit.

Measured on the test machine, one user, a statement trace of the loop process. One span is one
model call with its tool step.

Built on 11-28. A span went from 554 account-database, 234 agent-database and 124 `app.db`
statements and 199 decryptions to about 459, 139, 65 and 171. What was built:

- the shadow revision reads in fewer statements;
- one statement per counted-document miss;
- the run's tail delete only when needed;
- the mode revision without the agent's modes and Main Chat;
- deduplication settings without the mode;
- Main Chat state in one statement;
- `live_access` in one statement per database (since the accounts are read on their own, one more:
  both accounts after the agent's record. The reading before it is the last one of an earlier check, or one more
  statement when none is kept or an account changed: `crates/modules/access/src/account_looks.rs`);
- one access read per check;
- no access read where its answer was not used or already there (#902): the deduplication settings, the skill
  lookup's controls and the Main Notes of a call, which take the step's answer (not in the built-in Designer);
- no re-read of a run's stored input rows when its counter proves them;
- the notice delete only when a notice can exist.

The items below were weighed and not built. Savings are per span.

- **Merging the model step's back-to-back saves** (dispatch fields, workflow record and the
  pre-dispatch save).
  - Benefit: about -44 account statements (estimate from the measured save shape), about 1-2 % of
    loop processor time (estimate).
  - Risk that stopped it: a stopped, paused or rebuilt run must keep exactly what it records today
    (`dispatch_mode`, `context_controls`, `attempt`). That needs extra saves on four fence exits.
    Two differences cannot be removed:
    - when the run moved or was shut off at the fence, the dispatch fields would not be stored;
    - the run's revision counter and update time would differ, because there are fewer saves.
  - What would have to be true: fault-injection points inside the dispatch fence, so that
    crash-point tests can prove the state before and after the merged save. None exist today.
- **The dispatch fence's own repeated access reads** (the model grant, the context comparison and
  the candidate each read the caller's access again; the deduplication fingerprint no longer does).
  - Benefit: one access read if the first two shared one (measured 12-31: one of the three
    asked right before a call).
  - Risk that stopped it: one read at the last position would reorder the fence's decisions (stop
    before restart and so on), and the dispatch fences must stay unchanged.
- **Keeping an absent ability state** (and other absent counted documents) against its counter.
  - Benefit: -11 account statements (estimate; the absent ability state is read 11 times per span,
    measured).
  - Risk that stopped it: the ability state decides tool availability. Keeping even a
    counter-checked absence reuses an access input across steps. The step rules allow only
    unused results, or reads in the same snapshot. Decided "not now".
  - What would have to be true: an explicit rule allowing counter-checked reuse of availability
    inputs, as is already done for present documents.
- **Sampling or stopping the access-check shadow** (the revision vector read at every check).
  - Benefit: about -37 statements after the 11-28 merge (about -100 before it; measured groups).
  - Risk that stopped it: the shadow is the evidence for switching access checks to "decide once
    per step". With fewer samples, a writer that changes an access record without moving its
    revision could go unseen. Decided "no" on 11-28; on 12-02 sampling only under high load was
    built (see "How the shadow works" in the B5 entry below): measured -35.6 statements per model
    call while sampling.
- **A shutoff counter** (read the `control` record only when a new trigger counter moved).
  - Benefit: -7 `app.db` statements and -7 decryptions (measured reads).
  - Risk that stopped it: the shutoff stops all work. Reusing it against a counter adds a revision
    write path, and a missed trigger would let work continue after a shutoff. Decided "no".
- **Previous usage from the run instead of `run_view`** (design T8).
  - Benefit: -9 account statements and -9 decryptions (measured reads).
  - Risk that stopped it: some runs have no `run_view` (legacy-migrated runs, possibly older ones),
    and a `run_view` holds the usage view of the release that wrote it. Reading the run instead
    would count those runs' usage differently. Giving exactly today's answer needs the very read
    it saves.
- **Operator rules the built items rely on:**
  - Restart the app after any database restore or manual SQLite edit. A save trusts a run's
    stored rows when its counter equals a copy the running process kept, so a file replaced
    under a running process is not noticed until a restart.
  - Detection of row damage is delayed. Damage to stored rows that does not move the counter
    (file damage, or a write with the counter trigger missing) is no longer refused at the next
    save of the running process. It is refused at the next read by a fresh process, which
    checks every row against the manifest.
