// Shared conversations on Connections and sharing: whether people may invite others to their chats,
// and the Request help button. The two switches edit a draft that waits for the page's save pill and
// are saved with the identity's revision-fenced PUT, sending only these fields.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createConfigList, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {saveIdentity} from '../agent-models/identity-save.js';

const FIELDS = [
  ['shareable', 'Allow sharing chats', 'People can invite others to their chats, and joining is announced there. While this is off, people who joined a chat can’t open it.'],
  ['help', 'Enable Request help', 'Adds a button to the chat that asks a person from the team to join.'],
];
const count = (n, one, many) => n + ' ' + (n === 1 ? one : many);

/** The switches in `host`, or null when the identity has no shared-chat policy:
 *  {changes, mayTurnOff, save, reset}. `changed()` runs after each edit. */
export function createSharedChat(host, {request, agentId, path, identity, changed = () => {}}) {
  if (!identity?.shared_chat) return null;
  const read = value => Object.fromEntries(FIELDS.map(([key]) => [key, value?.[key] === true]));
  let saved = read(identity.shared_chat);
  let now = {...saved};
  const list = createConfigList(host, {label: 'Shared conversations'});
  const rows = {};
  for (const [key, title, hint] of FIELDS) {
    rows[key] = createToggleRow(list, {title, hint, value: now[key], disabled: identity.can_manage !== true, draft: true,
      onSave: async on => { now[key] = on; refresh(); changed(); }});
    rows[key].control.dataset.sharedChatField = key;
  }
  function refresh() {
    for (const [key, row] of Object.entries(rows)) {
      row.setValue(now[key]);
      _markDrafted(row.row, now[key] !== saved[key], {fit: false});
    }
  }
  const edited = () => FIELDS.filter(([key]) => now[key] !== saved[key]);
  return {
    changes: () => edited().map(([key, title]) => ({label: title + ' → ' + (now[key] ? 'on' : 'off'),
      undo: () => { now[key] = saved[key]; refresh(); changed(); }})),
    /** Whoever joined a chat loses it when sharing goes off, so the owner is asked with the numbers. */
    async mayTurnOff() {
      if (!saved.shareable || now.shareable) return true;
      const {people, chats} = await request('/agents/' + encodeURIComponent(agentId) + '/shared-people');
      if (!people) return true;
      return confirmDialog({title: 'Turn off sharing?', approveLabel: 'Turn off', danger: true,
        text: count(people, 'person', 'people') + ' in ' + count(chats, 'chat', 'chats') + (people === 1 ? ' loses' : ' lose') + ' access until you turn this on again.'});
    },
    async save() {
      const keys = edited().map(([key]) => key);
      if (!keys.length) return;
      let sent;
      await saveIdentity(request, path, live => ({shared_chat: sent = {...live.shared_chat, ...Object.fromEntries(keys.map(key => [key, now[key]]))}}));
      saved = read(sent);
      now = {...saved};
      refresh();
    },
    reset() { now = {...saved}; refresh(); },
  };
}
