// The owner's Guest archive card (docs/guest-accounts.md, "Guest archive"): this agent's expired guest
// chats, to open, download or delete. Guest text is untrusted, so every message is shown with
// textContent, never as HTML or rendered Markdown. The server reads only the caller's own archives.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {buttons, meta, recordList} from '../../shared/settings-look/records.js';
import {count, node} from './parts.js';

const day = seconds => new Date(seconds * 1000).toLocaleDateString(undefined, {year: 'numeric', month: 'short', day: 'numeric'});
const when = seconds => new Date(seconds * 1000).toLocaleString(undefined, {year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'});
const size = bytes => (bytes >= 1048576 ? (bytes / 1048576).toFixed(1) + ' MB' : (bytes > 0 ? Math.max(1, Math.round(bytes / 1024)) : 0) + ' KB');
const WHO = {user: 'Guest', assistant: 'Agent'};

export function createArchiveCard(stack, {agentId, request, current}) {
  const lost = node('p', 'record-warning');
  lost.hidden = true;
  recordList(stack, 'Guest archive', {current, draw: async card => {
    const data = await request('/guest-archives?agent_id=' + encodeURIComponent(agentId));
    const used = size(data.used_bytes) + (data.space_bytes != null ? ' of ' + size(data.space_bytes) : '') + ' used.';
    card.say(data.keep_days > 0 ? `Expired guest chats, kept ${data.keep_days} days. Only you see them. ${data.archives.length ? used : 'None yet.'}`
      : 'Switched off: expired guest chats are deleted.');
    lost.hidden = !data.skipped;
    if (data.skipped) lost.textContent = `Archive space is full: ${count(data.skipped.chats, 'expired chat was', 'expired chats were')} deleted without a copy since ${day(data.skipped.since)}.`;
    for (const item of data.archives) drawChat(card, item, data.archives.filter(other => other.guest === item.guest));
  }}).card.querySelector('.card-hint').after(lost);

  function drawChat(card, item, ofGuest) {
    card.open({id: item.id, title: item.title || 'Untitled chat',
      hint: [item.guest, count(item.messages, 'message', 'messages'), item.last_at ? day(item.last_at) : ''].filter(Boolean).join(' · '),
      build: body => {
        const status = node('p', 'record-meta');
        const list = node('div', 'archive-messages');
        status.setAttribute('role', 'status');
        let offset = 0;
        const more = card.button('Show more', '', async () => { await load(); return null; });
        async function load() {
          status.textContent = 'Loading…';
          try {
            const page = await request('/guest-archives/' + encodeURIComponent(item.id) + '?offset=' + offset);
            status.textContent = page.omitted > 0 ? page.omitted + ' older messages did not fit in the archive and were not kept.' : '';
            for (const message of page.messages) list.append(drawMessage(message));
            offset += page.messages.length;
            more.hidden = offset >= page.total;
          } catch (error) {
            status.textContent = error.message;
          }
        }
        more.hidden = true;
        const download = Object.assign(node('a', 'btn btn-sm', 'Download'), {href: '/api/v3/guest-archives/' + encodeURIComponent(item.id) + '/download'});
        download.setAttribute('download', '');
        download.addEventListener('click', requestTouchVibration);
        const remove = (label, items, title) => card.button(label, 'btn-danger', async () => (
          (await confirmDialog({title, text: 'This cannot be undone.', approveLabel: 'Delete', danger: true}))
            ? request('/guest-archives/delete', 'POST', {ids: items.map(one => one.id)}) : null));
        body.append(meta(size(item.bytes), 'deleted for good on ' + day(item.delete_after)), status, list,
          buttons(more, download,
            ofGuest.length > 1 && remove(`Delete all ${ofGuest.length} of ${item.guest}`, ofGuest, `Delete all ${ofGuest.length} chats of ${item.guest}?`),
            remove('Delete', [item], 'Delete this chat?')));
        load();
      }});
  }
}

/** One archived message, as plain text. */
export function drawMessage(message) {
  const row = node('div', 'archive-message');
  row.append(meta(WHO[message.role] || 'Notice', when(message.at)), node('p', 'archive-text', message.text));
  for (const file of message.attachments || []) {
    row.append(node('p', 'record-meta', 'Attachment not kept: ' + file.name + (file.type ? ' (' + file.type + ', ' + size(file.size) + ')' : '')));
  }
  return row;
}
