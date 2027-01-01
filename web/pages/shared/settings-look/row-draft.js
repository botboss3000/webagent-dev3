'use strict';
// A draft over a set of shared config rows (components/config-rows) for pages with one save pill: each
// row edits `now[key]` instead of saving, its tint shows while it differs from the saved value, and
// changes() lists the waiting edits for the pill, each with its undo. Used by the Chat Designer's
// welcome and the Embedding page.
import { _markDrafted } from '../../../components/models/dom-utils.js';

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** A draft of `saved` ({key: value}); `changed()` runs after each edit, undo and reset. */
export function createRowDraft(saved, changed = () => {}) {
  let was = structuredClone(saved);
  let now = structuredClone(saved);
  const rows = new Map(); // key -> {row, clean, title}
  const waiting = () => [...rows].filter(([key]) => !same(now[key], was[key]));
  const refused = (row) => row.control.getAttribute('aria-invalid') === 'true';
  // Rows show the draft: a row the person is still correcting keeps its text, unless `all`.
  function show(all = false) {
    for (const [key, { row, clean }] of rows) {
      // A refused text is not in getValue(), so a full reset always puts that row back.
      if (refused(row) ? all : !same(clean(row.getValue()), now[key])) {
        row.setValue(now[key]);
        row.control.removeAttribute('aria-invalid');
      }
      _markDrafted(row.row, !same(now[key], was[key]), { fit: false });
    }
  }
  const set = (key, value) => { now[key] = value; show(); changed(); };
  return {
    /** Adds `create(list, options)` (a config-rows maker) for `key`; `clean` tidies what is typed. */
    add(create, list, key, { clean = (value) => value, ...options }) {
      const row = create(list, { ...options, value: now[key], draft: true, onSave: async (value) => set(key, clean(value)) });
      rows.set(key, { row, clean, title: options.title });
      return row;
    },
    get now() { return now; },
    get saved() { return was; },
    /** The keys whose rows hold a value they refuse. */
    refused: () => [...rows].filter(([, { row }]) => refused(row)).map(([key]) => key),
    /** Takes what the rows hold now (a field still focused has not sent it yet). */
    collect() {
      for (const [key, { row, clean }] of rows) now[key] = clean(row.getValue());
      show();
    },
    changes: () => waiting().map(([key, { title }]) => ({ key, label: title, undo: () => set(key, structuredClone(was[key])) })),
    /** After a save: `next` is saved, and the draft holds it too. */
    take(next) {
      was = { ...was, ...structuredClone(next) };
      now = { ...now, ...structuredClone(next) };
      show();
    },
    reset() { now = structuredClone(was); show(true); changed(); },
  };
}
