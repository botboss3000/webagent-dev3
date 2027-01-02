'use strict';
// What a member level's models follow from the levels above it (levels.js draws them; the server's
// rule is crates/modules/models/src/levels.rs).
import {getAt} from '../../../components/appearance/appearance-model.js';

/** The entries `level` may use after every level above it (`order`, highest first), or null for all. */
export function levelEntries(record, order, level) {
  let left = null;
  for (const id of order.slice(1, order.indexOf(level) + 1)) {
    const own = record.levels?.[id]?.entry_ids;
    if (own) left = left ? left.filter(entry => own.includes(entry)) : [...own];
  }
  return left;
}
/**
 * What `level` starts on when it chooses nothing itself, in a chat `mode` when one is named: what the
 * levels above name, then the agent's own model, each only when it is one of `mine`. Without a mode the
 * first of `mine` is left; with one, undefined means the level's default model.
 */
export function inherited(record, order, level, roster, mine, mode = '') {
  const may = id => (mine.includes(id) ? id : undefined);
  const named = may(above(record, order, level, ['standard']));
  if (!mode) return named ?? may(roster.roles?.standard?.entry_id) ?? mine[0];
  // A default the levels name, this one's own included, outranks the agent's mode models.
  const own = may(record.levels?.[level]?.standard ?? above(record, order, level, ['standard']));
  return may(above(record, order, level, ['mode_models', mode])) ?? (own ? undefined : may(roster.mode_models?.[mode]));
}
/** The nearest value a level above names for `path`, or undefined. */
export function above(record, order, level, path) {
  for (const id of order.slice(1, order.indexOf(level)).reverse()) {
    const value = getAt(record.levels?.[id], path);
    if (value !== undefined) return value;
  }
  return undefined;
}
