// Announcements on the administrators' Messages page: what was sent, how many people opened it, and
// the form for a new one (#/admin/messages/announce). One text to everybody or to one plan; who gets
// it is fixed when it is sent, and it cannot be taken back, so sending asks first.
import { api } from '../../../shell/api.js';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { button, el, messageForm, when } from '../../../pages/notifications/conversation.js';

const people = (count) => (count === 1 ? '1 person' : count + ' people');

/** Plan names by id; a plan that is gone shows its id. */
async function planNames() {
  const { tiers } = await api('/admin/access/tiers');
  return new Map(tiers.map((tier) => [tier.id, tier.name || tier.id]));
}

/** The nodes of the list, newest first. `write` opens the form. */
export async function announcementList(write) {
  const [{ announcements }, names] = await Promise.all([api('/admin/announcements'), planNames().catch(() => new Map())]);
  const rows = announcements.map((item) => {
    const row = el('article', 'announcement card card-flat');
    const answers = item.answers ? ' · ' + (item.answers === 1 ? '1 answer' : item.answers + ' answers') : '';
    row.append(
      el('h3', '', item.subject),
      el('p', 'msg-text', item.text),
      el('span', 'msg-about', `Read by ${item.read} of ${item.people}${answers}`),
      el('span', 'msg-about', `${item.tier ? names.get(item.tier) || item.tier : 'Everyone'} · ${item.author?.display_name || item.author?.username || (item.author?.unreadable ? 'Account that cannot be read' : 'Deleted account')} · ${when(item.created_at)}`),
    );
    return row;
  });
  return [button('New announcement', 'btn messages-close', write), ...(rows.length ? rows : [el('p', 'messages-empty', 'No announcements yet.')])];
}

/** The form; `sent()` runs once the announcement is stored. */
export async function announcementForm(sent) {
  const [audience, names] = await Promise.all([api('/admin/announcements/audience'), planNames()]);
  const choice = el('select', 'ac-input ac-input-lg');
  const add = (value, label, count) => {
    const option = el('option', '', `${label} (${people(count)})`);
    option.value = value;
    option.disabled = !count;
    choice.append(option);
  };
  add('', 'Everyone', audience.everyone);
  for (const [id, count] of Object.entries(audience.tiers)) add(id, names.get(id) || id, count);
  const form = messageForm({
    subject: true, label: 'Text',
    send: async (message) => {
      const approved = await confirmDialog({
        title: 'Send to ' + choice.selectedOptions[0].textContent + '?',
        text: 'It cannot be changed or taken back.\n\nAn answer opens a private conversation with that person.',
        approveLabel: 'Send', from: form,
      });
      if (!approved) throw Error('Not sent.');
      await api('/admin/announcements', 'POST', { ...message, tier: choice.value || null });
      sent();
    },
  });
  const row = el('label', 'msg-field', 'To');
  row.append(choice);
  form.prepend(row);
  return form;
}
