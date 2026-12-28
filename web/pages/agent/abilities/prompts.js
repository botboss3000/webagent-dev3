// The page the Prompts row opens: "New prompt slot" first, then the agent's profile and its own
// prompts, each a row that opens to its text. A new prompt joins the page's draft (draft.js) and is sent with
// Save. The limits are the server's (crates/modules/storage/host/src/prompt_slots.rs).
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { addTile, makeRowExpandable, rowSection, readOnlyText } from './rows.js';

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

// The agent's own profile leads its prompt. The server makes it from the name, short name and
// description, so it is edited there and not saved as a prompt.
export const PROFILE = '__profile__';
export const promptsOf = data => [
  ...(data.profile ? [{ slot_name: PROFILE, content: data.profile }] : []), ...(data.slots || [])];
const LABELS = { [PROFILE]: 'Profile', identity: 'Main instructions' };
/** The name a prompt goes by on the page. */
export const promptTitle = id => LABELS[id] || String(id || 'prompt').replace(/_/g, ' ');

/**
 * Builds the page's list. `slots` are the agent's prompts (promptsOf) with the drafted ones marked `drafted`,
 * `figureFor(key)` gives a row its token figure, and `form` keeps what is typed in a new prompt while the page draws
 * itself again. `add(name, content)` puts a new prompt in the draft, and `added()`
 * draws the page with it.
 */
export function buildPromptsList({ slots, failed = false, figureFor, agentId, form, add, added }) {
  const list = node('div', 'list v3-ability-tools ab-rows ab-prompts');
  if (failed) {
    list.append(node('p', 'ac-hint ab-prompts-note', 'The agent’s prompts could not be loaded. Reload the page to try again.'));
    return list;
  }
  list.append(...newPrompt({ slots: slots.filter(slot => slot.slot_name !== PROFILE), form, add, added }));
  for (const slot of slots) list.append(slotRow(slot, figureFor, agentId));
  return list;
}

/** The Prompts row's second line, worded as the ability groups' are. */
export function promptsHint(slots, failed) {
  if (failed) return 'The agent’s prompts could not be loaded';
  const names = slots.map(slot => promptTitle(slot.slot_name || slot.id));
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
  open.addEventListener('click', event => { requestTouchVibration(event); show(band.hidden); if (!band.hidden) name.focus(); });
  name.addEventListener('input', () => { form.name = name.value; problem.textContent = ''; });
  text.addEventListener('input', () => { form.content = text.value; problem.textContent = ''; });
  const clear = () => { form.name = form.content = name.value = text.value = problem.textContent = ''; show(false); };
  cancel.addEventListener('click', () => { clear(); open.focus(); });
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
  const link = node('a', '', 'Identity, Profile');
  link.href = '/app?tab=agents&agent=' + encodeURIComponent(agentId) + '&agentView=identity&identitySection=profile';
  note.append('Made from this agent\u2019s name, short name and description. Change them under ', link, '.');
  return note;
}

// The same row as a skill or tool: icon, name and figure on the title line, the start of the text below,
// and a press anywhere opens the whole text under it.
function slotRow(slot, figureFor, agentId) {
  const id = slot.slot_name || slot.id || 'prompt', title = promptTitle(id), content = slot.content || '';
  const row = node('div', 'list-row prompt-item');
  row.dataset.promptSlot = id;
  row.dataset.draftKey = 'slot/' + id; row.dataset.draftFit = 'row';
  row.dataset.searchItem = '';
  row.dataset.searchIn = 'prompts';
  row.dataset.search = title + ' ' + content;
  const label = node('div', 'list-text');
  label.append(node('div', 'list-title', title), node('div', 'list-hint', content.trim().replace(/\s+/g, ' ').slice(0, 160) || '—'));
  row.append(label);
  // The estimate has no figure for a prompt that isn't saved yet.
  if (!slot.drafted) row.append(figureFor('slot:' + id));
  const badges = [slot.lock && 'Admin lock', slot.drafted && 'Not saved yet'].filter(Boolean);
  if (badges.length) {
    const wrap = node('div', 'prompt-badges');
    wrap.append(...badges.map(text => node('span', 'prompt-badge', text)));
    row.append(wrap);
  }
  makeRowExpandable(row, { icon: iconHtml(ICONS[id] || 'file-text'),
    load: () => [rowSection('Prompt', readOnlyText(title + ' prompt', content || '(empty prompt)', 420)),
      ...(id === PROFILE ? [profileNote(agentId)] : [])] });
  return row;
}
