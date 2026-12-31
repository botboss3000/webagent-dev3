'use strict';
// The agent Model page's Compaction and System pickers, and the slots they and the chat modes save. Each slot is its default (the
// model marked Modes default, System default or Decision default in the list) or one roster model, saved in the shared model draft:
// a mode in `roster.mode_models[mode]`, every other slot in `roster.roles[slot]`.
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';

// The App jobs card's slots: role key, title, hint, the capability a model needs. The run status
// model is on the Final response card, the review models on Review incoming messages and the voice
// and dictation models on Voice, beside the settings they serve.
export const SYSTEM_SLOTS = [
  ['session_naming', 'Session naming', 'Names new chats.', 'text'],
  ['decision', 'Critical tool guard', 'Checks critical tool calls before they run. With no Decision default, the System default checks them.', 'decision'],
  ['scout', 'Scout', 'Picks the parts of a large file, search or log the agent asked about. Decision models only.', 'decision'],
  ['helper', 'Helper', 'Writes short Scout summaries with line references.', 'text'],
  ['image', 'Image generation', 'Generates images. Image models only.', 'image'],
];

// Slots that use the System default or the Decision default when empty; every other slot uses
// the Modes default.
const SYSTEM_DEFAULT_SLOTS = ['compaction', 'session_naming', 'run_status', 'manager', 'helper'];
const DECISION_DEFAULT_SLOTS = ['decision', 'scout', 'review_decision'];
// Choosing no model saves the role with an empty entry, which is not the same as its default.
// Never a model's id, which has no brackets.
export const NONE = '(none)';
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

/** Fills `host` with pickers over `draft` (the adapter's draft actions); `slots` are
 *  [kind, key, title, hint, capability] with kind 'mode' or 'role'. Call again to repaint.
 *  `beside` keeps each choice beside its title and hint instead of under them. */
export function renderPickers(host, draft, slots, {canEdit, beside = false}) {
  host.replaceChildren();
  const roster = draft.roster() || {};
  const list = createConfigList(host, {label: 'Model choices'});
  if (!beside) list.classList.add('look-job-list');
  for (const [kind, key, title, hint, cap] of slots) {
    const value = (kind === 'mode' ? roster.mode_models?.[key] : roster.roles?.[key]?.entry_id) || '';
    const row = createSelectRow(list, {title, hint, options: slotOptions(draft, key, cap, value), value, disabled: !canEdit, draft: true,
      onSave: (next) => saveSlot(draft, kind, key, next)});
    if (!beside) row.row.classList.add('cfr-stacked');
    row.control.dataset.modelSlot = kind + ':' + key;
  }
}
