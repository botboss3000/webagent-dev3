'use strict';
// The agent Model page's Compaction and System pickers, and the slots they and the chat modes save. Each slot is its default (the
// model marked Modes default, System default or Decision default in the list) or one roster model, saved in the shared model draft:
// a mode in `roster.mode_models[mode]`, every other slot in `roster.roles[slot]`.
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';

// System slots: role key, title, hint, the capability a model needs. A job with two models has a
// list instead of the capability: role key, label, capability and the words for choosing none.
// Choosing none saves the role with an empty entry, which is not the same as its default.
export const SYSTEM_SLOTS = [
  ['session_naming', 'Session naming', 'Names new chats.', 'text'],
  ['run_status', 'Run status', 'Writes the flag, note and next-prompt suggestions a finished run leaves.', 'text'],
  ['decision', 'Critical tool guard', 'Checks critical tool calls before they run. With no Decision default, the System default checks them.', 'decision'],
  ['scout', 'Scout', 'Picks the parts of a large file, search or log the agent asked about. Decision models only.', 'decision'],
  ['helper', 'Helper', 'Writes short Scout summaries with line references.', 'text'],
  ['message_review', 'Message review', 'Checks visitors’ messages when that is on in the agent’s Identity settings. The fast decision model is asked first; the text model decides when it is unsure or fails. Each has its own backups.', [
    ['review_decision', 'Decision model', 'decision', 'None (text model only)'],
    ['manager', 'Text model', 'text'],
  ]],
  ['voice', 'Voice', 'Live voice in chat. Voice models only.', 'voice'],
  ['dictation', 'Dictation', 'Transcribes voice dictation. Speech-to-text models only; with none the local recognizer transcribes.', 'transcription'],
  ['image', 'Image generation', 'Generates images. Image models only.', 'image'],
];

// Slots that use the System default or the Decision default when empty; every other slot uses
// the Modes default.
const SYSTEM_DEFAULT_SLOTS = ['compaction', 'session_naming', 'run_status', 'manager', 'helper'];
const DECISION_DEFAULT_SLOTS = ['decision', 'scout', 'review_decision'];
// Never a model's id, which has no brackets.
const NONE = '(none)';
const defaultLabel = (key) => DECISION_DEFAULT_SLOTS.includes(key) ? 'Decision default' : SYSTEM_DEFAULT_SLOTS.includes(key) ? 'System default' : 'Modes default';

/** One part of the page in a shared card (web/components/card), returned to fill. `label` names it
 *  for screen readers when it has no title. `flush` is for tables and rows, which bring their own
 *  inset and run to the card's edges. */
export function cardSection(host, {title = '', label = '', hint = '', className = '', flush = false} = {}) {
  const make = (tag, name, text) => Object.assign(document.createElement(tag), {className: name, textContent: text});
  const card = make('section', 'card model-section' + (flush ? ' model-section-flush' : '') + (className ? ' ' + className : ''), '');
  if (label || title) card.setAttribute('aria-label', label || title);
  if (title) { const head = make('div', 'card-head', ''); head.append(make('h2', 'card-title', title)); card.append(head); }
  if (hint) card.append(make('p', 'card-hint', hint));
  host.append(card);
  return card;
}

/** A slot's choices: its default, `none` (the words for choosing no model) where a slot has it, then
 *  the roster models with `cap`. */
export function slotOptions(draft, key, cap, value, none = '') {
  const options = [['', defaultLabel(key)], ...(none ? [[NONE, none]] : []), ...(draft.roster()?.entry_ids || []).filter((id) => draft.capabilities(id).includes(cap)).map((id) => [id, draft.modelName(id)])];
  if (value && !options.some(([id]) => id === value)) options.push([value, draft.modelName(value)]);
  return options;
}

/** Saves a slot's model in the draft; an empty `entry` returns it to its default. */
export function saveSlot(draft, kind, key, entry) {
  const next = structuredClone(draft.view().draft), r = next.roster;
  if (kind === 'mode') { r.mode_models = {...r.mode_models}; if (entry) r.mode_models[key] = entry; else delete r.mode_models[key]; }
  else { r.roles = {...r.roles}; if (entry) r.roles[key] = {entry_id: entry === NONE ? '' : entry}; else delete r.roles[key]; }
  return draft.save(next);
}

/** Lays a select row of a `.mode-list` out as the chat modes are: its text, and the choice at the right. */
export function besideRow(row) {
  const text = row.firstElementChild;
  row.className = 'list-row mode-head mode-default';
  text.className = 'mode-text';
  text.querySelector('.list-title').classList.add('mode-name');
  text.querySelector('.list-hint')?.classList.add('mode-description');
  row.querySelector('.list-control').classList.add('mode-model');
}

/** Fills `host` with pickers over `draft` (the adapter's draft actions); `slots` are
 *  [kind, key, title, hint, capability] with kind 'mode' or 'role'. Call again to repaint.
 *  `beside` lays each out as the chat modes are: the title and hint, the choice at the right. */
export function renderPickers(host, draft, slots, {canEdit, beside = false}) {
  host.replaceChildren();
  const roster = draft.roster() || {};
  const list = createConfigList(host, {label: 'Model choices'});
  list.classList.add(beside ? 'mode-list' : 'look-job-list');
  const picker = (parent, kind, key, title, hint, cap, none) => {
    const role = roster.roles?.[key];
    const value = (kind === 'mode' ? roster.mode_models?.[key] : role?.entry_id === '' ? NONE : role?.entry_id) || '';
    const row = createSelectRow(parent, {title, hint, options: slotOptions(draft, key, cap, value, none), value, disabled: !canEdit, draft: true,
      onSave: (next) => saveSlot(draft, kind, key, next)});
    if (beside) besideRow(row.row);
    else row.row.classList.add('cfr-stacked');
    row.control.dataset.modelSlot = kind + ':' + key;
    return row;
  };
  for (const [kind, key, title, hint, cap] of slots) {
    if (!Array.isArray(cap)) { picker(list, kind, key, title, hint, cap); continue; }
    const job = document.createElement('div');
    job.className = 'list-row cfr-row cfr-stacked model-job-pair';
    const label = document.createElement('div'), name = document.createElement('div'), about = document.createElement('div');
    label.className = 'list-text cfr-label'; name.className = 'list-title'; about.className = 'list-hint';
    name.textContent = title; about.textContent = hint; label.append(name, about); job.append(label); list.append(job);
    for (const [role, part, needs, none] of cap)
      picker(job, kind, role, part, '', needs, none).control.setAttribute('aria-label', title + ': ' + part.toLowerCase());
  }
}
