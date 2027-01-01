// The profile card at the top of an agent's Dashboard: its picture, name and description, and below
// them its short name, admin email and colour. Managers edit them in place, except the short name, which
// the app makes; the edits wait for the page's save pill and go in one identity save (after a confirm when
// the name changes, because that ends the agent's links). Others read them. The lifecycle buttons (archive, leave, delete) sit at the card's end (lifecycle.js).
import {agentAvatarElement, agentBackground, agentColor, agentLetter} from '../../../components/agent-avatar/agent-avatar.js';
import {keepsName} from '../../../shell/built-in-agents.js';
import {openColourPicker} from '../../../components/colour-picker/colour-picker.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {icon} from '../../../components/icon/icon.js';
import {imageLibrary, imagePicker} from '../../../components/image-picker/image-picker.js';
import {copyText} from '../../../components/models/clipboard.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {openPopover} from '../../../components/popover/popover.js';
import {mountSavePill} from '../../../components/save-pill/save-pill.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {saveIdentity} from '../agent-models/identity-save.js';
import {findAgent, renderLifecycle} from './lifecycle.js';
import {renameEndsLinks, renameQuestion} from './short-name.js';

const PILL_CSS = '/web/components/save-pill/save-pill.css';
const AVATAR = 96;
let cards = 0;
// The fields the card edits, in the order the save pill lists them.
const FIELDS = [['name', 'Name'], ['description', 'Description'], ['admin_contact_email', 'Admin email'],
  ['avatar_image', 'Picture'], ['avatar_color', 'Colour']];
const COLOURS = [['#BE123C', 'Red'], ['#C2410C', 'Orange'], ['#B45309', 'Amber'], ['#15803D', 'Green'], ['#0F766E', 'Teal'],
  ['#1D4ED8', 'Blue'], ['#6D28D9', 'Violet'], ['#BE185D', 'Pink']];
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
// The sidebar, the header and the chat show the agent's name and avatar: tell them it changed.
const announce = (agent) => window.dispatchEvent(new CustomEvent('v3:agent-identity-changed', {detail: {agent}}));

/** Puts the profile card in `page` before `before`; `host` holds the page's save pill. */
export async function mountProfile(host, page, before, request, {agentId}) {
  const card = node('section', 'card profile-card');
  const status = node('p', 'card-hint', 'Loading…');
  status.setAttribute('role', 'status');
  card.setAttribute('aria-label', 'Profile');
  card.append(status);
  page.insertBefore(card, before);
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  // The agent lists (active, then archived) admit everyone who may use the agent; the identity route (with the settings) only its managers.
  let agent;
  try {
    agent = await findAgent(request, agentId);
    if (!agent) throw Error('this agent is not in your list');
    if (agent.can_manage) agent = await request(path);
  } catch (error) { status.textContent = 'Profile unavailable: ' + error.message; return; }
  if (!card.isConnected) return;
  status.remove();
  if (agent.can_manage) drawEditor(host, card, request, {agentId, path, agent});
  else drawReader(card, agent);
}

function drawReader(card, agent) {
  const main = node('div', 'profile-main');
  const text = node('div', 'profile-text');
  text.append(node('h3', 'profile-name', agent.name || 'Unnamed agent'));
  if (agent.description) text.append(node('p', 'profile-description', agent.description));
  if (agent.admin_contact_email) {
    const line = node('p', 'profile-contact', 'Admin: ');
    line.append(Object.assign(node('a', '', agent.admin_contact_email), {href: 'mailto:' + encodeURIComponent(agent.admin_contact_email).replace('%40', '@')}));
    text.append(line);
  }
  main.append(agentAvatarElement(agent, AVATAR), text);
  card.append(main);
}

function drawEditor(host, card, request, {agentId, path, agent}) {
  if (!document.querySelector('link[href="' + PILL_CSS + '"]')) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href: PILL_CSS}));
  const saved = {
    name: agent.name || '',
    description: agent.description || '',
    admin_contact_email: agent.admin_contact_email || '',
    avatar_image: agent.avatar_image || '',
    avatar_color: agentColor(agent.avatar_color).toUpperCase(),
  };
  const now = {...saved};
  const group = 'profile-colour-' + ++cards;
  const boxes = {}; // field -> the element its draft tint marks
  const draw = {}; // field -> shows now[field]
  const set = (key, value) => { now[key] = value; refresh(); };
  function field(key, control, {label, shown = true, hint = '', clean = value => value.trim()}) {
    const wrap = node('label', 'profile-part profile-part-' + key.replaceAll('_', '-'));
    const box = node('span', 'profile-box');
    control.classList.add('ac-input');
    control.dataset.field = key;
    if (shown) wrap.append(node('span', 'profile-label', label));
    else control.setAttribute('aria-label', label);
    box.append(control);
    wrap.append(box);
    const note = node('span', 'profile-hint', hint);
    if (hint) wrap.append(note);
    boxes[key] = box;
    draw[key] = () => { if (clean(control.value) !== now[key]) control.value = now[key]; };
    control.value = now[key];
    control.addEventListener('input', () => set(key, clean(control.value)));
    return {wrap, note};
  }
  const line = attributes => Object.assign(document.createElement('input'), {type: 'text', autocomplete: 'off', ...attributes});

  // The picture: a press opens the image library under it.
  const picture = node('button', 'profile-picture');
  const avatar = agentAvatarElement(now, AVATAR);
  const pencil = node('span', 'profile-pencil');
  picture.type = 'button';
  picture.setAttribute('aria-label', 'Change the picture');
  picture.setAttribute('aria-haspopup', 'dialog');
  pencil.innerHTML = icon('pencil', 14);
  picture.append(avatar, pencil);
  boxes.avatar_image = picture;
  draw.avatar_image = () => { avatar.style.background = agentBackground(now); avatar.textContent = agentLetter(now); };
  const library = imageLibrary(request, agentId);
  let popover = null;
  picture.addEventListener('click', async event => {
    requestTouchVibration(event);
    if (popover) { popover.close(); return; }
    const content = node('div', 'profile-pictures');
    content.append(imagePicker({library, value: now.avatar_image, name: 'Picture', choose: 'Choose picture…',
      used: src => src === now.avatar_image || src === saved.avatar_image,
      onPick: link => { set('avatar_image', link || ''); opened.close(); }}));
    const opened = popover = openPopover({anchor: picture, content, label: 'Picture', placement: 'auto', width: 340, onClose: () => { popover = null; }});
    // The picker opens on its library straight away.
    await library.load().catch(() => {});
    if (popover === opened) { content.querySelector('.cd-image-tile').click(); requestAnimationFrame(() => opened.place()); }
  });

  const about = document.createElement('textarea');
  Object.assign(about, {rows: 2, maxLength: 2000, placeholder: 'What this agent is for'});
  const fixedName = keepsName(agentId);
  const name = field('name', line({maxLength: 200, placeholder: 'Name', disabled: fixedName}), {label: 'Name', shown: false,
    hint: fixedName ? 'This agent keeps its name: builds refer to it.' : ''});
  const description = field('description', about, {label: 'Description', shown: false, clean: value => value.trimEnd()});
  // Without field-sizing the description grows to its text here.
  if (!globalThis.CSS?.supports?.('field-sizing', 'content')) {
    const grow = () => { about.style.height = 'auto'; if (about.scrollHeight) about.style.height = about.scrollHeight + 'px'; };
    about.addEventListener('input', grow);
    requestAnimationFrame(grow);
  }
  let shortName = agent.short_name || '';
  const short = node('div', 'profile-part profile-part-short-name');
  const shown = node('code', 'profile-short-name', shortName);
  const copy = Object.assign(node('button', 'btn btn-sm', 'Copy'), {type: 'button'});
  const shortRow = node('div', 'profile-short-row');
  const copied = node('span', 'profile-hint');
  copied.setAttribute('role', 'status');
  copy.setAttribute('aria-label', 'Copy the short name');
  copy.addEventListener('click', async event => {
    requestTouchVibration(event);
    try { await copyText(shortName); copied.textContent = 'Copied.'; }
    catch { copied.textContent = 'Could not copy. Select the short name instead.'; }
  });
  shortRow.append(shown, copy);
  short.append(node('span', 'profile-label', 'Short name, used in its links'), shortRow, copied);
  const email = field('admin_contact_email', line({type: 'email', maxLength: 254, placeholder: 'admin@example.com'}), {label: 'Admin email'});

  // The colour: eight swatches and one for any other colour, which opens the colour picker.
  const colour = node('fieldset', 'profile-part profile-part-avatar-color');
  const swatches = node('div', 'profile-swatches profile-box');
  const own = Object.assign(node('button', 'profile-swatch profile-swatch-own'), {type: 'button'});
  own.setAttribute('aria-label', 'Another colour');
  own.dataset.field = 'avatar_color';
  own.setAttribute('aria-haspopup', 'dialog');
  let colours = null;
  own.addEventListener('click', event => {
    requestTouchVibration(event);
    if (colours) { colours.close(); return; }
    colours = openColourPicker({anchor: own, value: now.avatar_color, label: 'Another colour',
      onInput: value => set('avatar_color', value), onClose: () => { colours = null; }});
  });
  const radios = COLOURS.map(([value, label]) => {
    const radio = Object.assign(document.createElement('input'), {type: 'radio', name: group, value, className: 'profile-swatch'});
    radio.style.setProperty('--swatch', value);
    radio.setAttribute('aria-label', label);
    radio.addEventListener('change', event => { requestTouchVibration(event); set('avatar_color', value); });
    return radio;
  });
  swatches.append(...radios, own);
  colour.append(node('legend', 'profile-label', 'Colour'), swatches);
  boxes.avatar_color = swatches;
  draw.avatar_color = () => {
    for (const radio of radios) radio.checked = radio.value === now.avatar_color;
    const other = now.avatar_color && !radios.some(radio => radio.checked);
    own.classList.toggle('is-checked', !!other);
    own.style.setProperty('--swatch', other ? now.avatar_color : '');
    draw.avatar_image();
  };

  const main = node('div', 'profile-main');
  const text = node('div', 'profile-text');
  const details = node('div', 'profile-details');
  const actions = node('div', 'profile-actions');
  const below = node('div', 'profile-below');
  text.append(name.wrap, description.wrap);
  main.append(picture, text, actions);
  details.append(...(shortName ? [short] : []), email.wrap, colour);
  card.append(main, below, details);
  void renderLifecycle(actions, below, request, {agentId});

  const edited = () => FIELDS.filter(([key]) => now[key] !== saved[key]);
  const problems = () => [
    !now.name && 'Give the agent a name.',
    now.admin_contact_email && !/^[^\s@]+@[^\s@.]+(\.[^\s@.]+)+$/.test(now.admin_contact_email) && 'Enter an admin email like admin@example.com.',
  ].filter(Boolean);
  const pill = mountSavePill(host, {
    leavePrompt: 'The profile has unsaved changes. Leave it?',
    onReset: async () => { Object.assign(now, saved); refresh(); },
    onSave: async () => {
      const rest = Object.fromEntries(edited().map(([key]) => [key, now[key]]));
      if (rest.name !== undefined && renameEndsLinks(agentId, shortName) && !await confirmDialog(renameQuestion(shortName, rest.name))) return;
      try {
        const answer = await saveIdentity(request, path, () => rest);
        Object.assign(saved, rest);
        shown.textContent = shortName = answer?.short_name || shortName;
        announce({id: agentId, name: saved.name, short_name: shortName, avatar_color: saved.avatar_color, avatar_image: saved.avatar_image});
      } finally {
        refresh();
      }
    },
  });
  function refresh() {
    const waiting = edited();
    const keys = waiting.map(([key]) => key);
    for (const [key] of FIELDS) { draw[key](); _markDrafted(boxes[key], keys.includes(key), {fit: false}); }
    pill.set({problems: problems(), changes: waiting.map(([key, label]) => ({label, undo: async () => set(key, saved[key])}))});
  }
  refresh();
}
