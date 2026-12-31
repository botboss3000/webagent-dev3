'use strict';
// The few chat settings Modes and Models edits in the agent's own chat configuration
// (/agents/<id>/chat-config/chat): whether people confirm Auto, the agent's own default mode
// and the attachment limits. Edits wait for the page's save pill and go in one PATCH.
import {getAt, setAt} from '../../../components/appearance/appearance-model.js';

const PATHS = {
  confirm_auto_mode: ['chat_common', 'execution_mode', 'confirm_auto_mode'],
  default_mode: ['chat_common', 'execution_mode', 'default_mode'],
  max_file_size_mb: ['chat_limits', 'attachments', 'max_file_size_mb'],
  max_per_message: ['chat_limits', 'attachments', 'max_per_message'],
};
const LABELS = {
  confirm_auto_mode: (value) => 'Confirm before Auto → ' + (value ? 'on' : 'off'),
  max_file_size_mb: (value) => 'Largest attachment → ' + (value == null ? 'the app’s limit' : value + ' MB'),
  max_per_message: (value) => 'Files per message → ' + (value ?? 'the app’s limit'),
};

export const chatSettingsPath = (agentId) => '/agents/' + encodeURIComponent(agentId) + '/chat-config/chat';

/**
 * The settings of `doc` (the chat config GET): own(key) is this agent's own value (an edit while
 * one waits), effective(key) the value chats use. set/undo hold an edit; changes() lists them for
 * the save pill; save(also) sends them with `also` ({key: value}). An edit someone else's save
 * overtook is held, not sent.
 */
export function createChatSettings(request, agentId, doc, {changed = () => {}} = {}) {
  const path = chatSettingsPath(agentId);
  const edits = new Map();
  const own = (key) => getAt(doc.overlay, PATHS[key]) ?? null;
  const api = {
    own: (key) => { const edit = edits.get(key); return edit && !edit.taken ? edit.value : own(key); },
    effective: (key) => getAt(doc.effective, PATHS[key]) ?? null,
    drafted: (key) => edits.has(key),
    set(key, value) {
      const was = own(key);
      if (value === was) edits.delete(key); else edits.set(key, {value, was, taken: false});
      api.onChange();
    },
    undo(key) { edits.delete(key); },
    onChange: changed,
    changes: () => [...edits].map(([key, edit]) => ({key, held: edit.taken, undo: () => { edits.delete(key); },
      label: LABELS[key](edit.value) + (edit.taken ? ' (changed by someone else meanwhile)' : '')})),
    async save(also = {}) {
      for (let tries = 0; ; tries++) {
        const sent = new Map([...[...edits].filter(([, edit]) => !edit.taken).map(([key, edit]) => [key, edit.value]), ...Object.entries(also)]);
        if (!sent.size) return;
        const patch = {};
        for (const [key, value] of sent) setAt(patch, PATHS[key], value);
        try { doc = await request(path, 'PATCH', {patch, expected_revision: doc.revision}); }
        catch (error) {
          if (error.status !== 409 || tries) throw error;
          // Someone saved first: edits to settings they changed are held for the person to redo.
          doc = await request(path);
          for (const [key, edit] of edits) edit.taken ||= own(key) !== edit.was;
          continue;
        }
        for (const key of sent.keys()) edits.delete(key);
        return;
      }
    },
    reset() { edits.clear(); },
  };
  return api;
}

/** The settings, or null when the chat config can't be read. */
export const readChatSettings = (request, agentId, options) =>
  request(chatSettingsPath(agentId)).then((doc) => createChatSettings(request, agentId, doc, options), () => null);
