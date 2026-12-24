'use strict';
// What a member level's models follow from the levels above it (levels.js draws them; the server's
// rule is crates/modules/models/src/levels.rs).
import {getAt} from '../../../components/appearance-rows/appearance-model.js';

/** The entries `level` may use after every level above it (`order`, highest first), or null for all. */
export function levelEntries(record, order, level) {
  let left = null;
  for (const id of order.slice(1, order.indexOf(level) + 1)) {
    const own = record.levels?.[id]?.entry_ids;
    if (own) left = left ? left.filter(entry => own.includes(entry)) : [...own];
  }
  return left;
}
/** The nearest value a level above names for `path`, or undefined. */
export function above(record, order, level, path) {
  for (const id of order.slice(1, order.indexOf(level)).reverse()) {
    const value = getAt(record.levels?.[id], path);
    if (value !== undefined) return value;
  }
  return undefined;
}
