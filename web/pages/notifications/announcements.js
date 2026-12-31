// Announcements from the team on the Notifications page: their rows in the list, and one of them
// (#/notifications/announcement-<number>). An answer opens a private conversation.
import { api } from '../../shell/api.js';
import { conversationRow, el, messageForm, when } from './conversation.js';

const HOME = '#/notifications';

/** The announcement an opened part of the address names, or null. */
export const announcementOf = (opened) => /^announcement-(\d+)$/.exec(opened)?.[1] || null;

export const announcementRows = (announcements) => announcements.map((item) => conversationRow(
  item, HOME + '/announcement-' + item.number, 'From the team · ' + when(item.created_at)));

/** Draws announcement `number` into `host`, below `back`, and marks it read. */
export async function openAnnouncement(host, number, back) {
  const body = el('div', '', 'Loading…');
  host.replaceChildren(back, body);
  // The page stays loaded behind others: once its address is left, nothing is marked read.
  const shown = () => body.isConnected && window.location.hash === HOME + '/announcement-' + number;
  try {
    const item = await api('/team-announcements/' + number);
    if (!shown()) return;
    const parts = [el('h2', '', item.subject), el('span', 'msg-about', 'From the team · ' + when(item.created_at)), el('p', 'msg-text', item.text)];
    if (item.conversation) {
      const link = el('a', 'msg-back', 'Open your conversation about this');
      link.href = HOME + '/' + item.conversation;
      parts.push(link);
    } else {
      parts.push(messageForm({
        label: 'Answer the team privately',
        send: async (message) => {
          const { conversation } = await api('/team-announcements/' + number, 'POST', message);
          window.location.replace(HOME + '/' + conversation);
        },
      }));
    }
    body.className = 'msg-announcement';
    body.replaceChildren(...parts);
    if (item.unread) {
      await api('/team-announcements/' + number + '/read', 'POST', {});
      window.dispatchEvent(new CustomEvent('v3-notices-read'));
    }
  } catch (error) {
    if (shown() && !body.className) body.textContent = error.message;
  }
}
