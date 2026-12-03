// A run's open "live" row (its streamed update) is replaced by the run's next update or its final
// reply, and a kept closing message the final reply repeats (nearly) word for word goes too. The
// server deletes those rows without announcing it; this names the same ones among the messages the
// browser holds, so the text shows once and memory matches a fresh read.
// Mirrors LIVE-SLOT in crates/modules/engine/src/repository.rs and, in src/storage/mod.rs,
// drop_live_message, keep_live_message, insert_chat and near_duplicate.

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

/** True for a message the server may still delete while it is the newest that is not a run notice. */
export function replaceable(message) {
  const id = typeof message?.id === 'string' ? message.id : '';
  return id.startsWith('live:') || (id.startsWith('working:') && id.includes(':kept:'));
}

/** The index of the newest message below `from` that is not a run notice, or -1. */
export function newestSpoken(messages, from = messages.length) {
  let at = from - 1;
  while (at >= 0 && messages[at].role === 'notice') at--;
  return at;
}

/** The messages in `held` (ordered by seq) that the server deleted when it stored `message`. */
export function replacedBy(held, message, similarity = 0) {
  const run = message.run_id;
  if (typeof run !== 'string' || typeof message.id !== 'string') return [];
  const working = `working:${run}:`;
  const final = message.id === `assistant:${run}`;
  const replaces = final || message.id.startsWith(`live:${run}:`)
    || (message.id.startsWith(working) && /^\d+:/.test(message.id.slice(working.length)));
  if (!replaces) return [];
  const gone = [];
  let at = newestSpoken(held);
  if (at < 0 || !(held[at].seq < message.seq)) return gone;
  if (held[at].id.startsWith(`live:${run}:`)) {
    gone.push(held[at]);
    at = newestSpoken(held, at);
  }
  // The final reply also removes a kept closing message it repeats, once any live row is gone.
  const kept = final ? held[at] : undefined;
  if (kept && kept.id.startsWith(working) && kept.id.includes(':kept:')
    && nearDuplicate(kept.content ?? kept.text, message.content ?? message.text, similarity)) gone.push(kept);
  return gone;
}
