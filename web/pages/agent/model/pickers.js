'use strict';
// The agent Model page's Modes, Compaction and System pickers. Each slot is its default (the
// model marked Modes default, System default or Decision default in the list) or one roster model, saved in the shared model draft:
// a mode in `roster.mode_models[mode]`, every other slot in `roster.roles[slot]`.
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {lookCard} from '../settings-look/settings-look.js';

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

/** A titled page section, drawn as a settings-look card: heading, hint, then its content
 *  (returned). `className` adds the card's own class, such as look-jobs for picker tiles. */
export function modelSection(host, title, hint, className = '') {
  const card = lookCard({title, hint, className: 'model-section' + (className ? ' ' + className : '')});
  card.head.querySelector('.look-card-title')?.classList.add('model-section-title');
  card.head.querySelector('.look-card-hint')?.classList.add('ac-hint', 'model-section-hint');
  host.append(card.element);
  return card.body;
}

/** Fills `host` with pickers over `draft` (the adapter's draft actions); `slots` are
 *  [kind, key, title, hint, capability] with kind 'mode' or 'role'. Call again to repaint. */
export function renderPickers(host, draft, slots, {canEdit}) {
  host.replaceChildren();
  const roster = draft.roster() || {};
  const ids = roster.entry_ids || [];
  const list = createConfigList(host, {label: 'Model choices'});
  list.classList.add('look-job-list');
  const picker = (parent, kind, key, title, hint, cap, none) => {
    const role = roster.roles?.[key];
    const value = (kind === 'mode' ? roster.mode_models?.[key] : role?.entry_id === '' ? NONE : role?.entry_id) || '';
    const options = [['', defaultLabel(key)], ...(none ? [[NONE, none]] : []), ...ids.filter((id) => draft.capabilities(id).includes(cap)).map((id) => [id, draft.modelName(id)])];
    if (value && !options.some(([id]) => id === value)) options.push([value, draft.modelName(value)]);
    const row = createSelectRow(parent, {title, hint, options, value, disabled: !canEdit, draft: true, onSave: (next) => {
      const draftNow = structuredClone(draft.view().draft), r = draftNow.roster;
      if (kind === 'mode') { r.mode_models = {...r.mode_models}; if (next) r.mode_models[key] = next; else delete r.mode_models[key]; }
      else { r.roles = {...r.roles}; if (next) r.roles[key] = {entry_id: next === NONE ? '' : next}; else delete r.roles[key]; }
      return draft.save(draftNow);
    }});
    row.row.classList.add('cfr-stacked');
    // A job with its own model, not the Default, is marked for the look's accent ring.
    if (value) row.row.dataset.picked = ''; else delete row.row.dataset.picked;
    row.control.dataset.modelSlot = kind + ':' + key;
    return row;
  };
  for (const [kind, key, title, hint, cap] of slots) {
    if (!Array.isArray(cap)) { picker(list, kind, key, title, hint, cap); continue; }
    const job = document.createElement('div');
    job.className = 'ac-ability-row cfr-row cfr-stacked model-job-pair';
    const label = document.createElement('div'), name = document.createElement('div'), about = document.createElement('div');
    label.className = 'ac-ability-label cfr-label'; name.className = 'ac-ability-name'; about.className = 'ac-ability-desc';
    name.textContent = title; about.textContent = hint; label.append(name, about); job.append(label); list.append(job);
    for (const [role, part, needs, none] of cap)
      picker(job, kind, role, part, '', needs, none).control.setAttribute('aria-label', title + ': ' + part.toLowerCase());
  }
}
