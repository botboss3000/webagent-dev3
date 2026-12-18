'use strict';
// The agent Model page's Modes, Compaction and System pickers. Each slot is its default (the
// model marked Modes default or System default in the list) or one roster model, saved in the shared model draft:
// a mode in `roster.mode_models[mode]`, every other slot in `roster.roles[slot]`.
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';

// System slots: role key, title, hint, the capability a model needs.
export const SYSTEM_SLOTS = [
  ['session_naming', 'Session naming', 'Names new chats.', 'text'],
  ['decision', 'Critical tool guard', 'Checks critical tool calls before they run.', 'decision'],
  ['admission', 'Message admission', 'Sorts messages sent while a chat is running.', 'text'],
  ['manager', 'Manager and scheduler', 'Runs the manager runtime and scheduled work.', 'text'],
  ['voice', 'Voice', 'Live voice in chat. Voice models only.', 'voice'],
  ['dictation', 'Dictation', 'Transcribes voice dictation. Speech-to-text models only; with none the local recognizer transcribes.', 'transcription'],
  ['image', 'Image generation', 'Generates images. Image models only.', 'image'],
];

// Slots that use the System default when empty; every other slot uses the Modes default.
const SYSTEM_DEFAULT_SLOTS = ['compaction', 'session_naming', 'decision', 'admission', 'manager'];

/** A titled page section: heading, hint, then its content (returned). */
export function modelSection(host, title, hint) {
  const el = document.createElement('section'); el.className = 'model-section';
  const h = document.createElement('h3'); h.className = 'model-section-title'; h.textContent = title;
  el.append(h);
  if (hint) { const p = document.createElement('p'); p.className = 'ac-hint model-section-hint'; p.textContent = hint; el.append(p); }
  host.append(el);
  return el;
}

/** Fills `host` with pickers over `draft` (the adapter's draft actions); `slots` are
 *  [kind, key, title, hint, capability] with kind 'mode' or 'role'. Call again to repaint. */
export function renderPickers(host, draft, slots, {canEdit}) {
  host.replaceChildren();
  const roster = draft.roster() || {};
  const ids = roster.entry_ids || [];
  const list = createConfigList(host, {label: 'Model choices'});
  for (const [kind, key, title, hint, cap] of slots) {
    const value = (kind === 'mode' ? roster.mode_models?.[key] : roster.roles?.[key]?.entry_id) || '';
    const options = [['', SYSTEM_DEFAULT_SLOTS.includes(key) ? 'System default' : 'Modes default'], ...ids.filter((id) => draft.capabilities(id).includes(cap)).map((id) => [id, draft.modelName(id)])];
    if (value && !options.some(([id]) => id === value)) options.push([value, draft.modelName(value)]);
    const row = createSelectRow(list, {title, hint, options, value, disabled: !canEdit, draft: true, onSave: (next) => {
      const draftNow = structuredClone(draft.view().draft), r = draftNow.roster;
      if (kind === 'mode') { r.mode_models = {...r.mode_models}; if (next) r.mode_models[key] = next; else delete r.mode_models[key]; }
      else { r.roles = {...r.roles}; if (next) r.roles[key] = {entry_id: next}; else delete r.roles[key]; }
      return draft.save(draftNow);
    }});
    row.row.classList.add('cfr-stacked');
    row.control.dataset.modelSlot = kind + ':' + key;
  }
}
