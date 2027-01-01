// The page the Prompts row opens: "New prompt slot" first, then the agent's profile and its own
// prompts (Main instructions first), each a row that opens to its text, editable in place with its saved
// versions under it; then each chat mode's instructions and per-turn guidance. New prompts and edits join
// the page's draft (draft.js) and are sent with Save. The limits are the server's
// (crates/modules/storage/host/src/prompt_slots.rs).
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { unfold } from '../../../components/motion/motion.js';
import { createConfigList } from '../../../components/config-rows/config-rows.js';
import { addModeField, MODE_FIELDS, modeTitle } from '../agent-models/mode-fields.js';
import { agentPagePath } from '../../../shell/agent-address.js';
import { addTile, makeRowExpandable, rowSection, readOnlyText } from './rows.js';
import { buildPromptVersions } from './prompt-versions.js';
import { MAIN, PROFILE, promptTitle } from './prompt-names.js';

const MAX_SLOTS = 32, MAX_NAME = 128, MAX_TEXT = 16 * 1024, MAX_ALL = 64 * 1024;
const ICONS = {
  system: 'terminal', agent: 'bot', user: 'user', skills: 'book', tasks: 'list-todo',
  misc: 'file-text', automation: 'clock', bootstrap_tools: 'wrench',
};
const iconHtml = name => `<i data-lucide="${name}" style="width:16px;height:16px"></i>`;
const PLUS_ICON = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>';
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const bytes = text => new TextEncoder().encode(text).length;

/** Why this prompt can't be added, or '' when it can. `slots` are the agent's present ones. */
export function promptProblem(name, content, slots) {
  if (!name) return 'Give the prompt a name.';
  if (bytes(name) > MAX_NAME) return 'The name is too long.';
  if (/[\u0000-\u001f\u007f-\u009f]/.test(name) || name === '__skills__' || name === PROFILE) return 'That name can’t be used.';
  if (slots.some(slot => slot.slot_name === name)) return 'This agent already has a prompt named ' + name + '.';
  if (!content.trim()) return 'Write the prompt’s text.';
  if (bytes(content) > MAX_TEXT) return 'The text is too long. A prompt holds up to 16 KB.';
  if (slots.length >= MAX_SLOTS) return 'An agent can have ' + MAX_SLOTS + ' prompts.';
  if (slots.reduce((sum, slot) => sum + bytes(slot.content || ''), 0) + bytes(content) > MAX_ALL) return 'The agent’s prompts together can hold up to 64 KB.';
  return '';
}

export { PROFILE, MAIN, promptTitle, promptsOf } from './prompt-names.js';

/**
 * Builds the page's list. `slots` are the agent's prompts (promptsOf) with the drafted ones marked `drafted`,
 * `figureFor(key)` gives a row its token figure, and `form` keeps what is typed in a new prompt, and which row is
 * open (`form.shown`), while the page draws itself again. `write(name, content, revision)` puts a prompt's text in
 * the draft (revision 0: a new one), and `added()` draws the page with it. `path` is the agent's …/slots, for the
 * versions. `modes` are the chat modes with their drafted texts; `savedMode(id, key)` and `writeMode(id, key, text)`
 * read and draft them, and `editModes` says whether this person may.
 */
export function buildPromptsList({ slots, failed = false, figureFor, agentId, form, path, request, write, added,
  modes = [], editModes = false, savedMode, writeMode }) {
  const list = node('div', 'list v3-ability-tools ab-rows ab-prompts');
  if (failed) {
    list.append(node('p', 'ac-hint ab-prompts-note', 'The agent’s prompts could not be loaded. Reload the page to try again.'));
    return list;
  }
  const own = slots.filter(slot => slot.slot_name !== PROFILE), profile = slots.filter(slot => slot.slot_name === PROFILE);
  if (!own.some(slot => slot.slot_name === MAIN)) own.unshift({ slot_name: MAIN, content: '', missing: true });
  list.append(...newPrompt({ slots: own, form, add: (name, content) => write(name, content, 0), added }));
  // The open row stays open when the page draws itself again after a change.
  const add = (key, row) => {
    list.append(row);
    if (form.shown === key) row.click();
    new MutationObserver(() => {
      if (row.classList.contains('list-row-open')) form.shown = key;
      else if (form.shown === key) form.shown = '';
    }).observe(row, { attributes: true, attributeFilter: ['class'] });
  };
  for (const slot of [...profile, ...own])
    add(slot.slot_name, slotRow(slot, { figureFor, agentId, path, request, write, others: own.filter(other => other !== slot) }));
  if (modes.length) list.append(node('h3', 'ab-prompts-title', 'Modes & Per Turn Guidance'), modesNote(agentId));
  for (const mode of modes) add('mode/' + mode.id, modeRow(mode, { edit: editModes, savedMode, writeMode }));
  return list;
}

/** The Prompts row's second line, worded as the ability groups' are. */
export function promptsHint(slots, failed, modes = []) {
  if (failed) return 'The agent’s prompts could not be loaded';
  const names = [...slots.map(slot => promptTitle(slot.slot_name || slot.id)), ...modes.map(mode => modeTitle(mode) + ' mode')];
  if (!names.length) return 'No prompts yet';
  return names.length + (names.length === 1 ? ' prompt · ' : ' prompts · ') + names.slice(0, 3).join(', ')
    + (names.length > 3 ? ' +' + (names.length - 3) + ' more' : '');
}

function newPrompt({ slots, form, add, added }) {
  const open = node('button', 'list-row ab-new-prompt');
  open.type = 'button';
  const label = node('span', 'list-text');
  label.append(node('span', 'list-title', 'New prompt slot'), node('span', 'list-hint', 'A name and a text sent with every request'));
  open.append(label);
  addTile(open, PLUS_ICON);
  const band = node('form', 'ab-row-band ab-prompt-form');
  const name = node('input', 'ac-input');
  name.maxLength = MAX_NAME;
  name.autocomplete = 'off';
  name.value = form.name || '';
  const text = node('textarea', 'ac-input');
  text.rows = 6;
  text.maxLength = MAX_TEXT;
  text.value = form.content || '';
  const field = (label, control, hint) => {
    const wrap = node('label', 'ab-prompt-field');
    wrap.append(node('span', '', label), control, node('small', '', hint));
    return wrap;
  };
  const problem = node('p', 'v3-toggle-error ab-prompt-problem');
  problem.setAttribute('role', 'alert');
  const submit = node('button', 'btn btn-sm btn-primary', 'Add prompt');
  submit.type = 'submit';
  const cancel = node('button', 'btn btn-sm', 'Cancel');
  cancel.type = 'button';
  const actions = node('div', 'ab-prompt-actions');
  actions.append(submit, cancel);
  band.append(field('Name', name, 'What you’ll find it by, such as seasons.'),
    field('Prompt', text, 'Sent with every request, once you save.'), problem, actions);
  band.noValidate = true;

  const show = on => {
    form.open = on;
    band.hidden = !on;
    open.classList.toggle('list-row-open', on);
    open.setAttribute('aria-expanded', String(on));
  };
  open.addEventListener('click', event => { requestTouchVibration(event); show(band.hidden); void unfold(band, !band.hidden); if (!band.hidden) name.focus(); });
  name.addEventListener('input', () => { form.name = name.value; problem.textContent = ''; });
  text.addEventListener('input', () => { form.content = text.value; problem.textContent = ''; });
  const clear = () => { form.name = form.content = name.value = text.value = problem.textContent = ''; show(false); };
  cancel.addEventListener('click', () => { clear(); void unfold(band, false); open.focus(); });
  band.addEventListener('submit', event => {
    event.preventDefault();
    const title = name.value.trim(), content = text.value;
    problem.textContent = promptProblem(title, content, slots);
    if (problem.textContent) { (/name|named/i.test(problem.textContent) ? name : text).focus(); return; }
    submit.disabled = true;
    // What was typed stays until the draft has it.
    add(title, content).then(() => { clear(); added(); }, error => { problem.textContent = error.message; }).finally(() => { submit.disabled = false; });
  });
  show(form.open === true);
  return [open, band];
}

function profileNote(agentId) {
  const note = node('p', 'ac-hint');
  const link = node('a', '', 'Dashboard, Profile');
  link.href = agentPagePath(agentId, 'dashboard');
  note.append('Made from this agent\u2019s name, short name and description. Change them under ', link, '.');
  return note;
}

function modesNote(agentId) {
  const note = node('p', 'ac-hint ab-prompts-note');
  const link = node('a', '', 'Modes & Models');
  link.href = agentPagePath(agentId, 'agent-models');
  note.append('The chat modes’ prompts are the same here and on ', link, '. Go there to change a mode’s model, its name or the mode new chats start in.');
  return note;
}

// A chat mode's texts the model is told (instructions, per-turn label and guidance); they save with the page.
function modeRow(mode, { edit, savedMode, writeMode }) {
  const title = modeTitle(mode) + ' mode', texts = { ...mode }, fields = MODE_FIELDS.filter(field => field.told);
  const row = node('div', 'list-row prompt-item');
  Object.assign(row.dataset, { promptMode: mode.id, draftKey: 'mode/' + mode.id, draftFit: 'row', searchItem: '', searchIn: 'prompts' });
  const label = node('div', 'list-text'), hint = node('div', 'list-hint');
  label.append(node('div', 'list-title', title), hint);
  row.append(label);
  const paint = () => {
    const written = fields.map(field => texts[field.key] || '');
    hint.textContent = hintOf(written.find(text => text.trim()) || '', true);
    row.dataset.search = [title, ...written].join(' ');
  };
  paint();
  makeRowExpandable(row, { icon: iconHtml('messages-square'), load: () => {
    const part = node('div'), list = createConfigList(part, { label: title, plain: true });
    for (const field of fields)
      addModeField(list, field, { value: texts[field.key] || '', saved: () => savedMode(mode.id, field.key), disabled: !edit,
        change: next => { texts[field.key] = next; paint(); writeMode(mode.id, field.key, next); } }).dataset.modeField = field.key;
    return [part];
  } });
  return row;
}

const hintOf = (content, missing) => content.trim().replace(/\s+/g, ' ').slice(0, 160) || (missing ? 'Not written yet' : '—');

// The same row as a skill or tool: icon, name and figure on the title line, the start of the text below,
// and a press anywhere opens the whole text under it: a field to edit (the profile and a locked prompt only to
// read), with its saved versions under it.
function slotRow(slot, { figureFor, agentId, path, request, write, others }) {
  const id = slot.slot_name || slot.id || 'prompt', title = promptTitle(id), content = slot.content || '';
  const row = node('div', 'list-row prompt-item');
  row.dataset.promptSlot = id;
  row.dataset.draftKey = 'slot/' + id; row.dataset.draftFit = 'row';
  row.dataset.searchItem = '';
  row.dataset.searchIn = 'prompts';
  row.dataset.search = title + ' ' + content;
  const label = node('div', 'list-text'), hint = node('div', 'list-hint', hintOf(content, slot.missing));
  label.append(node('div', 'list-title', title), hint);
  row.append(label);
  // The estimate has no figure for a prompt that isn't saved yet.
  if (!slot.drafted && !slot.missing) row.append(figureFor('slot:' + id));
  const badges = [slot.lock && 'Admin lock', slot.drafted && 'Not saved yet'].filter(Boolean);
  if (badges.length) {
    const wrap = node('div', 'prompt-badges');
    wrap.append(...badges.map(text => node('span', 'prompt-badge', text)));
    row.append(wrap);
  }
  let text = content;
  const load = () => {
    if (id === PROFILE) return [rowSection('Prompt', readOnlyText(title + ' prompt', content, 420)), profileNote(agentId)];
    const field = slot.lock ? null : promptField({ title, rows: id === MAIN ? 10 : 6, value: text, others, change: async next => {
      text = next;
      hint.textContent = hintOf(next, slot.missing);
      row.dataset.search = title + ' ' + next;
      await write(id, next, slot.drafted || slot.missing ? 0 : slot.revision);
    } });
    const shown = field ? field.element : rowSection('Prompt', readOnlyText(title + ' prompt', content || '(empty prompt)', 420));
    if (slot.drafted || slot.missing) return [shown];
    return [shown, historyPart({ path: path + '/' + encodeURIComponent(id), request, title, text: () => text,
      restore: next => field?.set(next), locked: slot.lock === true })];
  };
  makeRowExpandable(row, { icon: iconHtml(ICONS[id] || 'file-text'), load });
  return row;
}

/** The text field of a prompt: each edit goes to the draft; a text over the limits says so under it. */
function promptField({ title, rows, value, others, change }) {
  const element = node('div', 'ab-prompt-field'), area = node('textarea', 'ac-input');
  const problem = node('p', 'v3-toggle-error ab-prompt-problem');
  area.rows = rows;
  area.maxLength = MAX_TEXT;
  area.value = value;
  area.setAttribute('aria-label', title);
  problem.setAttribute('role', 'alert');
  const changed = () => {
    const size = bytes(area.value);
    problem.textContent = size > MAX_TEXT ? 'The text is too long. A prompt holds up to 16 KB.'
      : others.reduce((sum, slot) => sum + bytes(slot.content || ''), size) > MAX_ALL ? 'The agent’s prompts together can hold up to 64 KB.' : '';
    change(area.value).catch(error => { problem.textContent = error.message; });
  };
  area.addEventListener('input', changed);
  element.append(area, problem);
  return { element, set(next) { area.value = next; changed(); area.focus(); } };
}

/** The History button under a saved prompt, which opens and closes its versions. */
function historyPart(options) {
  const part = node('div', 'ab-prompt-history'), open = node('button', 'btn btn-sm', 'History');
  open.type = 'button';
  open.setAttribute('aria-expanded', 'false');
  let versions = null;
  open.addEventListener('click', event => {
    requestTouchVibration(event);
    if (versions) { const closing = versions; versions = null; void unfold(closing, false).then(() => closing.remove()); }
    else { part.append(versions = buildPromptVersions(options)); void unfold(versions, true); }
    open.setAttribute('aria-expanded', String(!!versions));
  });
  part.append(open);
  return part;
}
