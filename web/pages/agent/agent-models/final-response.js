'use strict';
// The Final response card on Modes and Models (moved from Identity): whether every message becomes a
// chat bubble (`message_visibility`), the run status model, and the run completion flag and statement
// a finished run leaves (`closing_message`). Edits wait in the page's save pill; the model is part
// of the shared model draft (`roster.roles.run_status`).
import {createConfigList, createLongTextRow, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {saveSlot, slotOptions} from './pickers.js';
import {besideOpenRows, createOpenRow} from '../../shared/settings-look/open-rows.js';
import {saveIdentity} from './identity-save.js';

const ROLE = 'run_status';
const read = ({message_visibility: visibility, closing_message: closing}) => ({
  promote: visibility?.mode === 'auto',
  flag: closing.enabled !== false && closing.require_flag !== false,
  note: closing.enabled !== false && closing.require_notification !== false,
  guidance: closing.notification_guidance || '',
});

/** Draws the card into `host`; null when the identity has no closing message to edit. Returns the
 *  save pill's part ({changes, save, reset}) and `refresh()` for a changed model draft. */
export function createFinalResponse(host, {request, agentId, identity, draft, canEditModels, changed = () => {}}) {
  if (!identity?.closing_message) return null;
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  const disabled = identity.can_manage !== true;
  const {flags, notification_target_words: words = 5} = identity.closing_protocol || {};
  let saved = read(identity);
  let now = {...saved};
  const model = (roster = draft.roster()) => roster?.roles?.[ROLE]?.entry_id || '';
  const publishedModel = () => { const view = draft.view(); return view ? model(view.published?.roster) : model(); };
  const list = createConfigList(host, {label: 'Final response'});
  list.classList.add('mode-list');
  const rows = {};
  const toggle = (key, title, hint) => {
    rows[key] = besideOpenRows(createToggleRow(list, {title, hint, draft: true, disabled, onSave: async (on) => { now[key] = on; refresh(); changed(); }}));
    rows[key].control.dataset.finalKey = key;
  };
  toggle('promote', 'Promote all messages', 'Every message becomes a chat bubble. Off: the agent chooses which working messages to show, with the publish_main_message tool.');
  const writer = besideOpenRows(createSelectRow(list, {title: 'Run status model', draft: true, disabled: !canEditModels,
    hint: 'Writes the flag and the statement a finished run leaves, and suggests next prompts. With both off, it suggests none.',
    onSave: (value) => saveSlot(draft, 'role', ROLE, value)}));
  writer.control.dataset.modelSlot = 'role:' + ROLE;
  toggle('flag', 'Run completion flag', 'Marks how the run ended' + (Array.isArray(flags) && flags.length ? ': ' + flags.map((flag) => flag.replaceAll('_', ' ')).join(', ') : '') + '.');
  toggle('note', 'Run completion statement', 'A short notification or next step, about ' + words + ' words.');
  let text = null;
  const guidance = createOpenRow(list, {id: 'final-response-guidance', title: 'Notification guidance', hint: 'What the statement should say. Optional.',
    build: (body) => {
      text = createLongTextRow(createConfigList(body, {plain: true}), {title: 'Guidance for the statement', value: now.guidance, maxLength: 4096, minHeight: 80,
        disabled, hover: false, placeholder: 'Optional guidance for the private short notification.', key: 'guidance',
        form: {register() {}, set: (_, next, first) => { if (!first) { now.guidance = next; paint(); changed(); } }}});
      text.editor.area.dataset.finalKey = 'guidance';
    }});

  function paint() {
    const mark = (row, edited) => _markDrafted(row, edited, {fit: false});
    for (const [key, {row}] of Object.entries(rows)) mark(row, now[key] !== saved[key]);
    mark(writer.row, model() !== publishedModel());
    mark(guidance.head, now.guidance !== saved.guidance);
  }
  function refresh() {
    for (const [key, row] of Object.entries(rows)) row.setValue(now[key]);
    if (text && text.getValue() !== now.guidance) text.setValue(now.guidance);
    writer.control.replaceChildren(...slotOptions(draft, ROLE, 'text', model()).map(([id, label]) => new Option(label, id)));
    writer.setValue(model());
    // The guidance is for the statement only.
    guidance.element.hidden = !now.note;
    paint();
  }
  refresh();
  const LABELS = {
    promote: () => 'Promote all messages → ' + (now.promote ? 'on' : 'off'),
    flag: () => 'Run completion flag → ' + (now.flag ? 'on' : 'off'),
    note: () => 'Run completion statement → ' + (now.note ? 'on' : 'off'),
    guidance: () => 'Notification guidance changed',
  };
  const edited = () => Object.keys(LABELS).filter((key) => now[key] !== saved[key]);
  return {
    refresh,
    changes: () => edited().map((key) => ({label: LABELS[key](), undo: async () => { now[key] = saved[key]; refresh(); changed(); }})),
    /** Sends only the edited settings, on top of the identity as it is now. */
    async save() {
      const keys = edited();
      if (!keys.length) return;
      let sent;
      await saveIdentity(request, path, (live) => {
        sent = read(live);
        for (const key of keys) sent[key] = now[key];
        return {
          ...(keys.includes('promote') ? {message_visibility: {mode: sent.promote ? 'auto' : 'manual'}} : {}),
          ...(keys.some((key) => key !== 'promote') ? {closing_message: {...live.closing_message, enabled: sent.flag || sent.note,
            require_flag: sent.flag, require_notification: sent.note, notification_guidance: sent.guidance}} : {}),
        };
      });
      saved = sent;
      now = {...saved};
      refresh();
    },
    async reset() { now = {...saved}; refresh(); },
  };
}
