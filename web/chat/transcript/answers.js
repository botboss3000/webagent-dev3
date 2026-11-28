// An answered panel names the run of the user message that carried its answer. That message is
// the panel's own completed state, so the transcript leaves it out.

/** The runs whose user message is a panel's answer, from the session's component rows. */
export function answeredRuns(components) {
  const runs = new Set();
  for (const row of Array.isArray(components) ? components : []) {
    const run = row?.component?.lifecycle?.message_run_id;
    if (typeof run === 'string' && run) runs.add(run);
  }
  return runs;
}

/** Tracks the answered runs; `hides(message)` is true for the user message of one. */
export function createAnswerFilter() {
  let runs = new Set();
  return {
    set(next) {
      const changed = next.size !== runs.size || [...next].some((run) => !runs.has(run));
      runs = next;
      return changed;
    },
    hides: (message) => message?.role === 'user' && runs.has(message.run_id || message.turn_id),
    has: (run) => runs.has(run),
  };
}
