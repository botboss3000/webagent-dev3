'use strict';
// The Models page at a member level below Operator: which of the agent's models that level may use,
// what its chats start on (also per chat mode) and its highest effort. Operators have the agent's own
// setup, which the rest of the page edits. The choices are the `model_levels` document
// (docs/model-assignment.md, Models per member level); they wait in the page's save pill.
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {diffPaths, draftPatch, getAt, setAt} from '../../../components/appearance/appearance-model.js';
import {above, levelEntries} from './level-rules.js';
import {besideRow, cardSection} from './pickers.js';

const EFFORTS = [['none', 'None'], ['minimal', 'Minimal'], ['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['xhigh', 'Extra high'], ['max', 'Max']];

/**
 * Loads the document and returns {ready, changes, save, reset, draw(level)}. `draft` is the page's
 * model draft, `modes` its [id, label] chat modes, `changed()` runs after an edit.
 */
export function createModelLevels(host, {request, agentId, draft, order, names, modes, changed}) {
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/model_levels';
  let saved = null;
  let record = {};
  let shown = '';
  const name = id => names[id]?.name || id;
  const load = async () => { saved = await request(path); saved.overlay ||= {}; record = structuredClone(saved.overlay); };
  const ready = load();
  const put = (level, key, value) => { setAt(record, ['levels', level, ...key], value); changed(); draw(shown); };

  function draw(level) {
    shown = level;
    host.replaceChildren();
    if (!saved || level === order[0]) return;
    const roster = draft.roster() || {};
    const text = (roster.entry_ids || []).filter(id => draft.capabilities(id).includes('text'));
    const upper = levelEntries(record, order, order[order.indexOf(level) - 1]);
    const open = text.filter(id => !upper || upper.includes(id));
    const mine = (levelEntries(record, order, level) || open).filter(id => open.includes(id));
    const section = cardSection(host, {title: 'Models for ' + name(level), hint: 'A level never has more than the one above it. The agent’s own jobs, such as naming chats, keep the setup of the Operator level.'});
    const list = document.createElement('div');
    list.className = 'model-level-list';
    for (const id of text) {
      const label = document.createElement('label');
      label.className = 'model-level-choice';
      const box = Object.assign(document.createElement('input'), {type: 'checkbox', checked: mine.includes(id), disabled: !open.includes(id)});
      box.dataset.entry = id;
      box.addEventListener('change', () => {
        const next = open.filter(entry => (entry === id ? box.checked : mine.includes(entry)));
        // At least one stays; every open one is the same as no choice.
        if (!next.length) { box.checked = true; note.textContent = name(level) + ' needs at least one model.'; return; }
        put(level, ['entry_ids'], next.length === open.length ? undefined : next);
      });
      label.append(box, Object.assign(document.createElement('span'), {textContent: draft.modelName(id)}));
      if (!open.includes(id)) label.append(Object.assign(document.createElement('small'), {textContent: 'Not available to the level above'}));
      list.append(label);
    }
    const note = Object.assign(document.createElement('p'), {className: 'ac-hint'});
    note.setAttribute('role', 'status');
    section.append(list, note);
    const rows = cardSection(host, {label: 'What ' + name(level) + ' starts on', flush: true});
    const config = createConfigList(rows, {label: 'What ' + name(level) + ' starts on'});
    config.classList.add('mode-list');
    const row = (title, hint, key, options, inherited) => {
      const value = getAt(record.levels?.[level], key) || '';
      const choices = [['', inherited], ...options];
      if (value && !choices.some(([id]) => id === value)) choices.push([value, draft.modelName(value) + ' (not available)']);
      const made = createSelectRow(config, {title, hint, options: choices, value, disabled: false, draft: true, onSave: next => { put(level, key, next || undefined); }});
      besideRow(made.row);
      made.control.dataset.levelSlot = key.join(':');
    };
    const models = mine.map(id => [id, draft.modelName(id)]);
    const as = value => 'As the level above' + (value ? ' (' + value + ')' : '');
    const standard = above(record, order, level, ['standard']) || roster.roles?.standard?.entry_id;
    row('Default model', 'What new chats start on.', ['standard'], models, as(standard && draft.modelName(standard)));
    for (const [id, label] of modes) {
      const own = above(record, order, level, ['mode_models', id]) || roster.mode_models?.[id];
      row(label, 'The model in this chat mode.', ['mode_models', id], models, as(own && draft.modelName(own)));
    }
    const cap = above(record, order, level, ['max_effort']);
    const top = cap ? EFFORTS.findIndex(([id]) => id === cap) : EFFORTS.length - 1;
    row('Highest effort', 'How hard a model may think for this level.', ['max_effort'], EFFORTS.slice(0, top + 1), as(cap && EFFORTS[top][1]) + (cap ? '' : ' (no limit)'));
  }
  const LABELS = {entry_ids: 'models', standard: 'default model', max_effort: 'highest effort'};
  return {
    ready, draw,
    changes: () => (saved ? diffPaths(saved.overlay, record).map(at => ({
      label: name(at[1]) + ': ' + (LABELS[at[2]] || (modes.find(([id]) => id === at[3])?.[1] || at[3]) + ' mode model'),
      undo: async () => { setAt(record, at, getAt(saved.overlay, at)); changed(); draw(shown); },
    })) : []),
    async save() {
      if (!saved || !diffPaths(saved.overlay, record).length) return;
      try { saved = await request(path, 'PATCH', {patch: draftPatch(saved.overlay, record), expected_revision: saved.revision}); } catch (error) {
        if (error.status === 409) throw Error('The models per level changed elsewhere. Reload the page, then set them again.');
        throw error;
      }
      saved.overlay ||= {};
      record = structuredClone(saved.overlay);
      draw(shown);
    },
    async reset() { record = structuredClone(saved?.overlay || {}); draw(shown); },
  };
}
