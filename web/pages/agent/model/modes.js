'use strict';
// The page's chat modes: the default mode first, then one row per mode with its text model in view,
// opening in place to its name, description, instructions and per-turn guidance, plus "Add a mode". A mode's model is part of the shared model draft (`roster.mode_models`); the rest is
// the agent identity (`execution_modes`, `default_execution_mode`) and waits, on this page only,
// in the same save bar. Limits match crates/modules/agents/src/modes.rs.
import {tipBadge} from '../../../components/tooltip/tooltip.js';
import {createSelect} from '../../../components/config-controls/config-controls.js';
import {createActionRow, createConfigList, createLongTextRow, createTextRow} from '../../../components/config-rows/config-rows.js';
import {_flashSaveCheck, _markDrafted, _markSaving} from '../../../components/models/dom-utils.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {saveSlot, slotOptions} from './pickers.js';

const MAX_MODES = 20;
// The built-in mode every agent has: a new mode starts with its per-turn label.
const BUILT_IN_MODE = 'ask';
// No choice of this agent's own: new chats follow the app-wide default.
const APP_DEFAULT = '';
const START_TIP = 'A mode does not change what tools may do: permissions and approvals still apply, and Auto runs tools set to ask without asking. To keep everyone else in one mode, choose it here and switch the Mode control off for the levels below Operator: in the Chat designer, pick the level at the bottom right, then press the message box and choose Content.';
const FIELDS = [
  {key: 'label', title: 'Name', word: 'name', maxLength: 40},
  {key: 'description', title: 'Description', word: 'description', maxLength: 240, hint: 'Shown with the mode in the chat’s mode menu.'},
  {key: 'prompt', title: 'Instructions', word: 'instructions', maxLength: 30000, long: true, hint: 'What the agent is told about working in this mode.'},
  {key: 'turn_label', title: 'Per-turn label', word: 'per-turn label', maxLength: 60, hint: 'The heading above the per-turn guidance.'},
  {key: 'turn_guidance', title: 'Per-turn guidance', word: 'per-turn guidance', maxLength: 4000, long: true,
    hint: 'Sent with every turn in this mode, after the per-turn label. Leave both empty to send nothing.',
    tip: 'The per-turn label and this text are sent to the model with every turn while the session is in this mode, after the conversation history, and never saved in it. Use it for guidance the agent must follow on every turn, on top of the mode. Through a bridge (Claude Code, OpenCode), they are added with each user message, and again at the next step when they change.'},
];
const CHEVRON = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>';
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
// What the page edits: the mode's own fields, without what the server adds to them.
const editable = (identity) => ({
  start: identity?.default_execution_mode_saved ? identity.default_execution_mode : APP_DEFAULT,
  modes: (identity?.execution_modes || []).map(({permission_policy, ...mode}) => structuredClone(mode)),
});

/**
 * Draws the modes of `identity` into `host`. `canManage` allows editing the modes themselves and
 * `canEditModels` their models, in the page's model `draft`. `changed()` runs after an edit, and
 * `onNames([[id, label]])` once the saved modes are known. Returns the save bar's part
 * ({changes, problems, save, reset}), `refresh()` for a changed draft and `name(id)`.
 */
export function createModes(host, {request, agentId, identity, draft, canManage, canEditModels, changed = () => {}, onNames = () => {}}) {
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  let revision = identity?.revision;
  let saved = editable(identity);
  let now = structuredClone(saved);
  // Models picked for modes that are not saved yet, and for removed ones (''): they join the
  // model draft once the modes are saved, so the draft never names a mode that doesn't exist.
  let models = {};
  const open = new Set();
  const rows = new Map();
  const find = (state, id) => state.modes.find((mode) => mode.id === id);
  const title = (mode) => mode.label.trim() || 'Unnamed mode';
  const name = (id) => { const mode = find(now, id) || find(saved, id); return mode ? title(mode) : id; };
  const startName = (id) => id === APP_DEFAULT ? 'App-wide default' + (identity?.app_default_mode ? ' (' + name(identity.app_default_mode) + ')' : '') : name(id);
  const names = () => onNames(saved.modes.map((mode) => [mode.id, title(mode)]));
  const isNew = (id) => !find(saved, id);
  const edited = (id) => !same(find(saved, id), find(now, id));

  if (!saved.modes.length) {
    host.replaceChildren(node('p', 'ac-hint', 'Chat modes are unavailable.'));
    return {changes: () => [], problems: () => [], save: async () => {}, reset: async () => {}, refresh() {}, name};
  }
  const list = createConfigList(host, {label: 'Chat modes'});
  list.classList.add('mode-list');
  // First, which mode new chats start in.
  const first = {head: node('div', 'list-row mode-head mode-default'), pick: createSelect({label: 'Default mode', options: [], disabled: !canManage, onChange: (id) => { now.start = id; touched(); }})};
  {
    const text = node('span', 'mode-text'), slot = node('div', 'list-control mode-model');
    first.hint = node('span', 'list-hint mode-description');
    const title = node('span', 'list-title mode-name', 'Default mode');
    title.append(tipBadge(START_TIP));
    text.append(title, first.hint);
    first.pick.input.dataset.field = 'default_execution_mode';
    slot.append(first.pick.element);
    first.head.append(text, slot);
  }
  const foot = node('div', 'mode-foot');
  const add = node('button', 'mt-add-toggle', 'Add a mode');
  add.type = 'button';
  const full = node('span', 'ac-hint', 'An agent can have ' + MAX_MODES + ' modes.');
  foot.append(add, full);
  foot.hidden = !canManage;

  function modelValue(id) { return id in models ? models[id] : draft.roster()?.mode_models?.[id] || ''; }
  // Everything about a row that an edit elsewhere can change; its text fields stay as they are.
  function paint(id) {
    const row = rows.get(id), mode = find(now, id);
    if (!row || !mode) return;
    row.name.textContent = title(mode);
    row.description.textContent = mode.description;
    row.description.hidden = !mode.description;
    const value = modelValue(id);
    row.model.input.setAttribute('aria-label', title(mode) + ' model');
    row.model.input.replaceChildren(...slotOptions(draft, id, 'text', value).map(([key, label]) => new Option(label, key)));
    row.model.setValue(value);
    _markDrafted(row.head, edited(id), {fit: false});
  }
  function refresh() {
    for (const id of rows.keys()) paint(id);
    first.pick.input.replaceChildren(new Option(startName(APP_DEFAULT), APP_DEFAULT), ...now.modes.map((mode) => new Option(title(mode), mode.id)));
    first.pick.setValue(now.start);
    _markDrafted(first.head, saved.start !== now.start, {fit: false});
    const most = now.modes.length >= MAX_MODES;
    add.disabled = most;
    full.hidden = !most;
  }
  const touched = () => { refresh(); changed(); };

  function buildBody(row, id) {
    const mode = find(now, id);
    const stage = createConfigList(row.body, {plain: true});
    // The rows report every edit at once; the page's save bar keeps them until Save.
    const form = {register() {}, set: (key, value, first) => {
      if (first) return;
      const was = find(saved, id)?.[key] ?? '';
      // The text editor may end its text with a line break of its own.
      mode[key] = value === was + '\n' ? was : value;
      touched();
    }};
    for (const {key, word, long, ...options} of FIELDS) {
      const settings = {...options, key, form, value: mode[key] || '', disabled: !canManage, hover: false};
      const made = long ? createLongTextRow(stage, settings) : createTextRow(stage, {...settings, stacked: true});
      (long ? made.editor.area : made.control).dataset.modeField = key;
      if (key === 'label') row.nameField = made.control;
    }
    if (canManage && !mode.builtin) {
      createActionRow(stage, {title: 'Remove this mode', hover: false, actions: [{label: 'Remove', kind: 'danger', onClick: () => remove(id)}]});
    }
  }
  function toggle(id, next = !open.has(id)) {
    const row = rows.get(id);
    if (next) open.add(id); else open.delete(id);
    if (next && !row.body.childElementCount) { buildBody(row, id); paint(id); }
    row.element.classList.toggle('expanded', next);
    row.button.setAttribute('aria-expanded', String(next));
  }
  async function pickModel(id, value, select) {
    if (isNew(id)) { if (value) models[id] = value; else delete models[id]; touched(); return; }
    _markSaving(select.element);
    try { await saveSlot(draft, 'mode', id, value); _flashSaveCheck(select.element, 'draft'); }
    catch (error) { _flashSaveCheck(select.element, false, error.message || 'Not saved'); paint(id); }
  }
  function buildRow(mode) {
    const id = mode.id;
    const row = {element: node('div', 'list-item mode-row'), head: node('div', 'list-row mode-head'), body: node('div', 'list-body mode-body'),
      button: node('button', 'mode-open'), name: node('span', 'list-title mode-name'), description: node('span', 'list-hint mode-description')};
    row.element.dataset.modeId = id;
    row.button.type = 'button';
    row.button.setAttribute('aria-expanded', 'false');
    row.body.id = 'mode-body-' + id;
    row.button.setAttribute('aria-controls', row.body.id);
    const chevron = node('span', 'mode-chevron');
    chevron.innerHTML = CHEVRON;
    const text = node('span', 'mode-text');
    text.append(row.name, row.description);
    row.button.append(chevron, text);
    row.button.addEventListener('click', (event) => { requestTouchVibration(event); toggle(id); });
    row.model = createSelect({options: [], disabled: !canEditModels, onChange: (value) => pickModel(id, value, row.model)});
    row.model.input.dataset.modelSlot = 'mode:' + id;
    const slot = node('div', 'list-control mode-model');
    slot.append(row.model.element);
    row.head.append(row.button, slot);
    row.element.append(row.head, row.body);
    rows.set(id, row);
    return row.element;
  }
  // Rebuilds every row from what the page holds, keeping the open ones open.
  function draw() {
    rows.clear();
    for (const id of [...open]) if (!find(now, id)) open.delete(id);
    list.replaceChildren(first.head, ...now.modes.map(buildRow), foot);
    for (const id of open) toggle(id, true);
    refresh();
  }

  function remove(id) {
    now.modes = now.modes.filter((mode) => mode.id !== id);
    if (now.start === id) now.start = APP_DEFAULT;
    if (isNew(id)) delete models[id]; else if (canEditModels && draft.roster()?.mode_models?.[id]) models[id] = '';
    draw(); changed();
  }
  function restore(id) {
    now.modes.splice(Math.min(saved.modes.findIndex((mode) => mode.id === id), now.modes.length), 0, structuredClone(find(saved, id)));
    if (saved.start === id) now.start = id;
    delete models[id];
  }
  add.addEventListener('click', (event) => {
    requestTouchVibration(event);
    let n = 1;
    while (find(now, 'custom-' + n) || find(saved, 'custom-' + n)) n += 1;
    const id = 'custom-' + n;
    const like = find(saved, BUILT_IN_MODE);
    now.modes.push({id, label: 'New mode', description: '', prompt: '', turn_label: like?.turn_label || '', turn_guidance: '', builtin: false});
    open.add(id);
    draw(); changed();
    const row = rows.get(id);
    row.nameField.focus({preventScroll: true});
    row.nameField.select();
    row.element.scrollIntoView?.({block: 'nearest'});
  });

  // The agent's own chat setting comes before this choice; say so, or a save here would seem lost.
  const own = identity?.own_chat_default_mode;
  first.hint.textContent = own ? 'This agent’s chat settings start new chats in ' + name(own) + ', which comes before this choice.' : 'New chats start in this mode.';
  const undo = (work) => async () => { work(); draw(); changed(); };
  const dirty = () => !same(saved, now);
  names();
  draw();
  return {
    name, refresh,
    changes() {
      const changes = [];
      for (const mode of now.modes) {
        const was = find(saved, mode.id);
        if (!was) { changes.push({label: 'New mode: ' + title(mode), undo: async () => remove(mode.id)}); continue; }
        for (const {key, word} of FIELDS) if ((was[key] || '') !== (mode[key] || '')) {
          changes.push({label: key === 'label' ? 'Mode name: ' + title(was) + ' → ' + title(mode) : title(mode) + ' mode: ' + word + ' changed',
            undo: undo(() => { find(now, mode.id)[key] = was[key]; })});
        }
      }
      for (const was of saved.modes) if (!find(now, was.id)) changes.push({label: 'Removed mode: ' + title(was), undo: undo(() => restore(was.id))});
      if (saved.start !== now.start) changes.push({label: 'Default mode: ' + startName(saved.start) + ' → ' + startName(now.start),
        undo: undo(() => { if (saved.start === APP_DEFAULT || find(now, saved.start)) now.start = saved.start; else restore(saved.start); })});
      // Left over when the modes were saved but their models were not.
      if (!dirty()) for (const id of Object.keys(models)) changes.push({label: name(id) + ' mode model not saved yet', undo: undo(() => { delete models[id]; })});
      return changes;
    },
    problems: () => (now.modes.some((mode) => !mode.label.trim()) ? ['Give every chat mode a name.'] : []),
    /** Saves the modes, then puts their models into the model draft, which the page publishes next. */
    async save() {
      if (dirty()) {
        const body = {execution_modes: now.modes.map((mode) => ({...mode, label: mode.label.trim()})), default_execution_mode: now.start};
        let fresh;
        try { fresh = await request(path, 'PUT', {revision, ...body}); } catch (error) {
          if (error.status !== 409) throw error;
          // Any other identity setting moves the revision too; only other mode edits stop the save.
          const live = await request(path);
          if (!same(editable(live), saved)) throw Error('The chat modes changed elsewhere. Reload the page, then make your changes again.');
          fresh = await request(path, 'PUT', {revision: live.revision, ...body});
        }
        if (!fresh?.execution_modes) fresh = await request(path);
        revision = fresh.revision;
        saved = editable(fresh);
        now = structuredClone(saved);
        names();
      }
      if (Object.keys(models).length) {
        const next = structuredClone(draft.view().draft), kept = {...next.roster.mode_models};
        for (const [id, entry] of Object.entries(models)) if (entry && next.roster.entry_ids.includes(entry)) kept[id] = entry; else delete kept[id];
        next.roster.mode_models = kept;
        await draft.save(next);
        models = {};
      }
      draw();
    },
    async reset() { now = structuredClone(saved); models = {}; draw(); },
  };
}
