// Shared pieces of the Members and access page: its one draft and the limit row.
import {createTextRow} from '../../../components/config-rows/config-rows.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';

export const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
export const count = (number, one, many) => number + ' ' + (Number(number) === 1 ? one : many);
/** Tints a row while it holds a waiting edit. */
export const mark = (row, on) => _markDrafted(row, on, {fit: false});

/**
 * The page's draft: key → {value, saved, label, part, …}. An edit back to the saved value leaves it;
 * `changed()` runs after every set. The save pill sends the entries by `part` (access, level, guests).
 */
export function createDraft(changed) {
  const entries = new Map();
  const same = (a, b) => (a ?? null) === (b ?? null);
  return {
    entries,
    value: (key, saved) => (entries.has(key) ? entries.get(key).value : saved),
    has: key => entries.has(key),
    set(key, value, about) {
      if (same(value, about.saved)) entries.delete(key); else entries.set(key, {...about, value});
      changed();
    },
    drop(key) { entries.delete(key); },
  };
}

/** A whole-number limit that may be empty; `save` gets the number, or undefined when emptied. */
export function createLimitRow(list, {title, hint, value, placeholder, empty, label = title, disabled, save}) {
  const row = createTextRow(list, {title, hint, placeholder, disabled, maxLength: 9, short: true, draft: true,
    value: value == null ? '' : String(value),
    onSave: async text => {
      const entered = text.trim();
      const number = Number(entered);
      if (entered && !(Number.isInteger(number) && number >= 1)) throw Error('Use a whole number of at least 1, or leave it empty for ' + empty + '.');
      save(entered ? number : undefined);
    }});
  row.control.inputMode = 'numeric';
  row.control.setAttribute('aria-label', label);
  return row;
}
