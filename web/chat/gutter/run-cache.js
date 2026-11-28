// The newest run snapshots, keyed by run id, so a message's More menu can show the cost, model
// and context of the run that wrote it. Snapshots keep arriving from the session; only the
// newest 100 by update time are kept.
export function createRunCache() {
  const runs = new Map();
  return {
    remember(items) {
      for (const run of items || []) runs.set(run.id, run);
      const newest = [...runs.values()].sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0));
      for (const run of newest.slice(100)) runs.delete(run.id);
    },
    get: (id) => runs.get(id) || null,
    clear: () => runs.clear(),
  };
}
