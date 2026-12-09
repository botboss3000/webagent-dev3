'use strict';
// Detail stats: a compact list of "Label: value" lines, the look of a model's details. A line
// may be read-only, or editable: its value is underlined, and a click or Enter swaps it for a
// field (a number box or a list) that saves on Enter or leaving it and cancels on Escape.
// A label may carry a tooltip (the shared "?" badge).
//
// Usage:
//   const stats = createDetailStats(host, {label: 'Limits'});
//   stats.add({label: 'Model limit', value: '200,000'});
//   stats.add({label: 'Ceiling', tip: '…', value: () => text, edit: {kind: 'number',
//     current: () => 150000 | null, placeholder: () => '200,000 (default)', onSave: async (n) => {}}});
//   stats.add({label: 'When warm', value: () => text, edit: {kind: 'select', options: [[v, text]],
//     current: () => v, onSave: async (v) => {}}});
//   stats.refresh();   // re-reads every line's value
//
// A number field left blank saves `undefined` (the default). `onSave` may throw an Error whose
// message is shown under the line.
import { tipBadge } from '../tooltip/tooltip.js';

export function createDetailStats(host, {label} = {}) {
  const list = document.createElement('div');
  list.className = 'ds-list';
  if (label) list.setAttribute('aria-label', label);
  host.append(list);
  const lines = [];

  function add(spec) {
    const line = document.createElement('div');
    line.className = 'ds-line';
    const key = document.createElement('span');
    key.className = 'ds-k';
    key.textContent = spec.label + ':';
    const tip = spec.tip ? tipBadge(spec.tip) : null;
    if (tip) key.append(' ', tip);
    const value = document.createElement('span');
    value.className = 'ds-v';
    const error = document.createElement('div');
    error.className = 'ds-error';
    error.hidden = true;
    line.append(key, ' ', value, error);
    list.append(line);
    const text = () => (typeof spec.value === 'function' ? spec.value() : spec.value) ?? '—';
    const show = () => { value.textContent = text(); };
    const fail = (message) => { error.textContent = message || ''; error.hidden = !message; };
    if (spec.edit && !spec.disabled) {
      value.classList.add('ds-editable');
      value.tabIndex = 0;
      value.setAttribute('role', 'button');
      value.title = 'Click to change';
      const start = () => {
        if (line.querySelector('.ds-field')) return;
        fail('');
        const field = spec.edit.kind === 'select' ? document.createElement('select') : document.createElement('input');
        field.className = 'ac-input ds-field';
        if (spec.edit.kind === 'select') {
          for (const [v, t] of spec.edit.options) field.append(new Option(t, v));
          field.value = spec.edit.current();
        } else {
          field.type = 'text';
          field.inputMode = 'numeric';
          field.autocomplete = 'off';
          const current = spec.edit.current();
          field.value = current == null ? '' : Number(current).toLocaleString();
          field.placeholder = spec.edit.placeholder?.() || '';
        }
        let done = false;
        const finish = async (commit) => {
          if (done) return;
          done = true;
          const raw = field.value.trim().replaceAll(',', '');
          if (commit) {
            const next = spec.edit.kind === 'select' ? raw : (raw === '' ? undefined : Number(raw));
            try {
              await spec.edit.onSave(next);
            } catch (e) {
              fail(e?.message || 'Could not save.');
            }
          }
          field.replaceWith(value);
          show();
        };
        field.addEventListener('keydown', (e) => {
          if (e.key === 'Enter') { e.preventDefault(); finish(true); }
          else if (e.key === 'Escape') { e.preventDefault(); finish(false); }
        });
        field.addEventListener('blur', () => finish(true));
        if (spec.edit.kind === 'select') field.addEventListener('change', () => finish(true));
        value.replaceWith(field);
        field.focus();
        if (field.select) field.select();
      };
      value.addEventListener('click', start);
      value.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); start(); }
      });
    }
    show();
    const handle = {line, refresh: show};
    lines.push(handle);
    return handle;
  }

  return {list, add, refresh: () => lines.forEach((handle) => handle.refresh())};
}
