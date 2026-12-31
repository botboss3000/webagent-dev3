'use strict';
// The Voice card on Modes and Models (moved from Identity → Voice output): the model or the app's local
// voice that speaks replies (`voice_output.enabled` for the local one), its voice with a sample to
// hear in the list, the dictation model and whether dictations are cleaned up. The settings wait in
// the page's save pill; the models are part of the shared model draft (`roster.roles.voice`,
// `roster.roles.dictation`). The web chat has no spoken-reply control yet.
import {brand} from '../../../shared-assets/brand/brand.js';
import {createConfigList, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {icon} from '../../../components/icon/icon.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {saveSlot, slotOptions} from './pickers.js';
import {saveIdentity} from './identity-save.js';

// The app's own voice, chosen when no voice model is: never a model's id, which has no brackets.
const LOCAL = '(local)';
const LOCAL_NAME = brand.name + ' local voice';
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** The speaker button on each voice of the open list (createSelect's `action`): plays that voice's
 *  sample, a second press stops it. `say(text)` reports a sample that can't play. */
function createSamples(say = () => {}) {
  const player = new Audio();
  let button = null;
  const show = (glyph, {pressed = false, busy = false} = {}) => {
    button.innerHTML = icon(glyph, 15);
    button.setAttribute('aria-pressed', String(pressed));
    if (busy) button.setAttribute('aria-busy', 'true'); else button.removeAttribute('aria-busy');
  };
  const stop = () => { player.pause(); if (button) show('volume'); button = null; };
  const failed = () => {
    if (!button) return;
    button.removeAttribute('aria-busy');
    button.setAttribute('aria-pressed', 'false');
    button.textContent = 'Unavailable';
    button = null;
    say('Sample unavailable');
  };
  player.onended = stop;
  player.onerror = failed;
  player.onplaying = () => { if (button) show('stop', {pressed: true}); };
  return {
    icon: icon('volume', 15),
    label: (name) => 'Play ' + name + ' sample',
    closed: stop,
    run(voice, pressed) {
      const again = button === pressed;
      stop();
      if (again) return;
      button = pressed;
      show('volume', {pressed: true, busy: true});
      say('');
      player.src = '/api/v3/voice/samples/' + encodeURIComponent(voice);
      player.play().catch(() => { if (button === pressed) failed(); });
    },
  };
}

/** Draws the card into `host`; null when the identity has no voice settings. Returns the save
 *  pill's part ({changes, save, reset}) and `refresh()` for a changed model draft. */
export function createVoice(host, {request, agentId, identity, draft, canEditModels, changed = () => {}}) {
  if (!identity?.voice_output || !Array.isArray(identity.voice_catalog)) return null;
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  const canManage = identity.can_manage === true;
  const voices = identity.voice_catalog;
  let saved = structuredClone(identity.voice_output);
  let now = structuredClone(saved);
  // Until it is changed the agent follows the app's setting (dictation.editor in voice.json).
  const cleans = (value) => value.dictation_cleanup ?? identity.dictation_cleanup_default === true;
  const nameOf = (id) => voices.find((voice) => voice.id === id)?.name || id;
  const model = (key, roster = draft.roster()) => roster?.roles?.[key]?.entry_id || '';
  const publishedModel = (key) => { const view = draft.view(); return view ? model(key, view.published?.roster) : model(key); };
  // What speaks: a voice model, the local voice, or nothing ('').
  const choice = (key, own) => key || (own.enabled ? LOCAL : '');
  const title = (value) => (value === LOCAL ? LOCAL_NAME : value ? draft.modelName(value) : 'Off');
  const list = createConfigList(host, {label: 'Voice'});
  const status = Object.assign(document.createElement('p'), {className: 'sr-only'});
  status.setAttribute('role', 'status');
  const edit = (change) => { now = {...now, ...change}; refresh(); changed(); };
  async function choose(value) {
    const entry = value === LOCAL ? '' : value;
    if (canEditModels && entry !== model('voice')) await saveSlot(draft, 'role', 'voice', entry);
    edit({enabled: value === LOCAL});
  }
  const speaker = createSelectRow(list, {title: 'Voice model', draft: true, onSave: choose,
    hint: 'Speaks the agent’s replies. Lists the models in the table that have voice. The web chat can’t read replies aloud yet.'});
  speaker.control.dataset.modelSlot = 'role:voice';
  const groups = [...new Set(voices.map((voice) => voice.group))];
  const voice = createSelectRow(list, {title: 'Voice', draft: true, value: now.voice, disabled: !canManage, hint: 'Press the speaker beside a name to hear it.',
    action: createSamples((text) => { status.textContent = text; }),
    options: groups.map((group) => ({group, options: voices.filter((one) => one.group === group).map((one) => [one.id, one.name])})),
    onSave: async (value) => edit({voice: value})});
  voice.control.dataset.field = 'voice';
  const listener = createSelectRow(list, {title: 'Dictation model', draft: true, disabled: !canEditModels,
    hint: 'Turns speech into text. Lists the models in the table that have transcription.',
    onSave: (value) => saveSlot(draft, 'role', 'dictation', value)});
  listener.control.dataset.modelSlot = 'role:dictation';
  const cleanup = createToggleRow(list, {title: 'Clean up dictation', draft: true, disabled: !canManage,
    hint: 'After you stop dictating, the Modes default model removes filler and repeated words and fixes punctuation, unless you changed the text meanwhile.',
    onSave: async (on) => {
      // Back to the saved choice: the agent's own value if it had one, else the app's again.
      if (on === cleans(saved)) {
        const {dictation_cleanup: _, ...rest} = now;
        now = 'dictation_cleanup' in saved ? {...rest, dictation_cleanup: saved.dictation_cleanup} : rest;
        edit({});
      } else edit({dictation_cleanup: on});
    }});
  cleanup.control.dataset.field = 'dictation_cleanup';
  host.append(status);
  const fill = (row, options, value) => { row.control.replaceChildren(...options.map(([key, label]) => new Option(label, key))); row.setValue(value); };

  function refresh() {
    const picked = choice(model('voice'), now);
    const [, ...models] = slotOptions(draft, 'voice', 'voice', model('voice'));
    // Someone who can't edit the models keeps the owner's voice model; they may switch the local one.
    fill(speaker, [['', 'Off'], [LOCAL, LOCAL_NAME], ...(canEditModels || model('voice') ? models : [])], picked);
    speaker.setDisabled(!canManage || (!canEditModels && !!model('voice')));
    _markDrafted(speaker.row, picked !== choice(publishedModel('voice'), saved), {fit: false});
    voice.setValue(now.voice);
    voice.row.hidden = picked !== LOCAL;
    _markDrafted(voice.row, now.voice !== saved.voice, {fit: false});
    const [, ...heard] = slotOptions(draft, 'dictation', 'transcription', model('dictation'));
    fill(listener, [['', brand.name + ' local dictation'], ...heard], model('dictation'));
    _markDrafted(listener.row, model('dictation') !== publishedModel('dictation'), {fit: false});
    cleanup.setValue(cleans(now));
    _markDrafted(cleanup.row, cleans(now) !== cleans(saved), {fit: false});
  }
  refresh();
  const undo = (work) => async () => { await work(); refresh(); changed(); };
  return {
    refresh,
    // The voice model change is listed here (the save pill leaves it out of the model changes).
    changes() {
      const changes = [];
      const was = choice(publishedModel('voice'), saved), next = choice(model('voice'), now);
      if (was !== next) changes.push({label: 'Voice model: ' + title(was) + ' → ' + title(next), undo: undo(async () => {
        if (model('voice') !== publishedModel('voice')) await saveSlot(draft, 'role', 'voice', publishedModel('voice'));
        now = {...now, enabled: saved.enabled};
      })});
      if (now.voice !== saved.voice) changes.push({label: 'Voice: ' + nameOf(saved.voice) + ' → ' + nameOf(now.voice), undo: undo(() => { now = {...now, voice: saved.voice}; })});
      if (cleans(now) !== cleans(saved)) changes.push({label: 'Clean up dictation → ' + (cleans(now) ? 'on' : 'off'),
        undo: undo(() => { now = {...saved, enabled: now.enabled, voice: now.voice}; })});
      return changes;
    },
    /** Sends only the edited settings, on top of the identity's voice settings as they are now. */
    async save() {
      if (same(now, saved)) return;
      const mine = Object.fromEntries(Object.entries(now).filter(([key, value]) => value !== saved[key]));
      let sent;
      await saveIdentity(request, path, (live) => ({voice_output: (sent = {...live.voice_output, ...mine})}));
      saved = sent;
      now = structuredClone(saved);
      refresh();
    },
    async reset() { now = structuredClone(saved); refresh(); },
  };
}
