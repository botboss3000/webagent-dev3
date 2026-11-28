// A run's open "live" row (its streamed update) is replaced by the run's next update or its final
// reply. The server already deleted the old row; this removes the browser's copy, and also a kept
// closing message the final reply repeats (nearly) word for word, so the text shows once.
// Mirrors LIVE-SLOT in crates/modules/engine/src/repository.rs and near_duplicate in src/storage/mod.rs.

/** True when two texts share at least `threshold` of their distinct words (0 = off). */
export function nearDuplicate(kept, reply, threshold) {
  if (!(threshold > 0)) return false;
  const words = (text) => new Set(String(text || '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean));
  const a = words(kept);
  const b = words(reply);
  const union = new Set([...a, ...b]).size;
  let shared = 0;
  for (const word of a) if (b.has(word)) shared++;
  return union > 0 && shared >= threshold * union;
}

/** Removes the run's open live row that `message` replaces; true when a row was removed. */
export function dropReplacedLive(list, message, similarity = 0) {
  const run = message.run_id;
  if (typeof run !== 'string' || typeof message.id !== 'string') return false;
  const working = `working:${run}:`;
  const replaces = message.id === `assistant:${run}` || message.id.startsWith(`live:${run}:`)
    || (message.id.startsWith(working) && /^\d+:/.test(message.id.slice(working.length)));
  if (!replaces) return false;
  // The newest row that is not a run notice.
  const rows = [...list.children].filter((row) => row.dataset.publicId && !row.dataset.noticeRunId);
  const newest = rows.at(-1);
  if (!newest || !(Number(newest.dataset.seq) < message.seq)) return false;
  const repeated = message.id === `assistant:${run}` && newest.dataset.publicId.startsWith(working)
    && newest.dataset.keptText !== undefined && nearDuplicate(newest.dataset.keptText, message.content, similarity);
  if (!repeated && !newest.dataset.publicId.startsWith(`live:${run}:`)) return false;
  newest.remove();
  return true;
}
