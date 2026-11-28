// A session's history can be rewritten (undo, fork). The stream and snapshots carry a
// history_revision; when it rises past the one the transcript was drawn from, the session is
// opened again so no row from the old history stays on screen.

/** `reopen()` opens the session again and resolves once it is drawn. */
export function createHistorySync({ reopen }) {
  let revision = 0;
  let busy = false;
  let gone = false;
  async function run() {
    busy = true;
    try { await reopen(); } catch (error) { console.warn('chat: history refresh failed', error); } finally { busy = false; }
  }
  return {
    /** Takes the revision a snapshot was drawn from. */
    adopt(data) { revision = data?.session?.history_revision || 0; },
    /** False when a snapshot belongs to a different history than the one on screen. */
    matches(data) { const next = data?.session?.history_revision; return next === undefined || next === revision; },
    /** Reopens when a session summary reports a newer history. */
    changed(summary) {
      if (gone || (summary?.history_revision || 0) <= revision) return;
      // A change that arrives while reopening is already in the snapshot the reopen draws.
      if (busy) return;
      void run();
    },
    destroy() { gone = true; },
  };
}
