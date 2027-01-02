// Messages with the team on the Notifications page: the lists shown among the notifications, and one
// conversation (#/notifications/<id>) or the Contact us form (#/notifications/new), which take the
// page's place while they are open. The team is all a user learns about who wrote.
import { api } from '../../shell/api.js';
import { announcementOf, announcementRows, openAnnouncement } from './announcements.js';
import { SETTINGS } from './kinds.js';
import { button, conversationList, conversationRow, el, messageForm, messageList, when } from './conversation.js';

const HOME = '#/notifications';
const STATES = { waiting_for_us: 'Waiting for the team', waiting_for_user: 'Needs your answer', open: 'Open', closed: 'Closed' };

/** The open part of the page's address: a conversation id, 'new', 'announcement-<number>', or '' for the list. */
const opened = () => /^#\/notifications\/([\w-]+)$/.exec(window.location.hash)?.[1] || '';

/** `list` and `talk` are the page's two places; one of them shows. */
export function createMessages({ list, talk }) {
  let shown = null;
  // What the next Contact us form starts with, and whether this person may start a conversation.
  let start = null;
  let mayStart = false;

  function back() {
    const link = el('a', 'msg-back', '‹ Notifications');
    link.href = HOME;
    return link;
  }

  /** Reads the open conversation again and redraws its messages; what is being typed stays. The page
   *  stays loaded behind others, so nothing is read, or marked read, while the address is elsewhere. */
  async function refresh() {
    const at = shown;
    if (!at?.id || opened() !== at.id) return;
    const { conversation, messages } = await api('/team-messages/' + at.id);
    if (shown !== at) return;
    const last = messages.at(-1)?.number || 0;
    if (last !== at.last || conversation.state !== at.state) {
      at.last = last;
      at.state = conversation.state;
      at.title.textContent = conversation.subject;
      at.about.textContent = STATES[conversation.state] || '';
      at.body.replaceChildren(messageList(messages, {
        mine: (message) => message.from === 'you',
        name: (message) => (message.from === 'you' ? 'You' : 'The team'),
      }));
      at.form.hidden = !conversation.replies;
      at.ended.hidden = conversation.replies;
    }
    if (conversation.unread && !document.hidden && opened() === at.id) {
      await api('/team-messages/' + at.id + '/read', 'POST', { number: last });
      window.dispatchEvent(new CustomEvent('v3-notices-read'));
    }
  }

  function openConversation(id) {
    const at = {
      id, last: -1, state: '', title: el('h2', '', 'Conversation'), about: el('span', 'msg-about'), body: el('div', '', 'Loading…'),
      ended: el('p', 'alerts-empty', 'This conversation takes no more answers.'),
      form: messageForm({
        label: 'Your answer',
        send: async (message) => { await api('/team-messages/' + id, 'POST', message); await refresh(); },
      }),
    };
    at.form.hidden = true;
    at.ended.hidden = true;
    shown = at;
    talk.replaceChildren(back(), at.title, at.about, at.body, at.form, at.ended);
    refresh().catch((error) => { if (shown === at) at.body.textContent = error.message; });
  }

  function openForm() {
    shown = {};
    talk.replaceChildren(back(), el('h2', '', 'Contact Us'), messageForm({
      subject: true, start: start || {},
      send: async (message) => {
        const { conversation } = await api('/team-messages', 'POST', message);
        window.location.replace(HOME + '/' + conversation);
      },
    }));
    start = null;
  }

  /** Opens Contact us about one of the person's notifications, quoted at the top; null when they
   *  may not start a conversation. */
  const replyTo = () => (mayStart ? (subject, quote) => {
    start = { subject, text: '\u201c' + quote + '\u201d\n\n' };
    window.location.hash = HOME + '/new';
  } : null);

  /** Shows what the address names. */
  function show() {
    if (!window.location.hash.startsWith(HOME)) return;
    // Settings have a place of their own (choices.js).
    const settings = window.location.hash.startsWith(SETTINGS);
    const id = settings ? '' : opened();
    list.hidden = Boolean(id) || settings;
    talk.hidden = !id;
    if (!id) {
      talk.replaceChildren();
      if (!shown) return;
      shown = null;
      // What was read, answered or started there changes the lists.
      window.dispatchEvent(new CustomEvent('v3-messages-changed'));
      return;
    }
    const announcement = announcementOf(id);
    if (announcement) {
      // Opened once: a refresh would take away what is being typed.
      shown = {};
      void openAnnouncement(talk, announcement, back());
    } else if (id === 'new') openForm();
    else if (shown?.id === id) void refresh().catch(() => {});
    else openConversation(id);
  }

  function section(title, rows, action) {
    const node = el('section', 'alerts-messages');
    const head = el('div', 'alerts-head');
    head.append(el('h2', '', title));
    if (action) head.append(action);
    node.append(head, ...rows);
    return node;
  }

  /** The sections for the list; none for a visitor, who has no messages. */
  async function sections() {
    const page = await api('/team-messages').catch(() => null);
    mayStart = Boolean(page?.may_start);
    if (!page) return [];
    const row = (conversation) => conversationRow(conversation, HOME + '/' + conversation.id,
      STATES[conversation.state] + ' · ' + when(conversation.updated_at));
    const asked = page.conversations.filter((item) => item.state === 'waiting_for_user');
    const others = page.conversations.filter((item) => item.state !== 'waiting_for_user');
    const contact = page.may_start ? button('Contact us', 'btn btn-sm', () => { window.location.hash = HOME + '/new'; }) : null;
    return [
      ...(asked.length ? [section('Needs your answer', [conversationList(asked.map(row))])] : []),
      section('Messages', others.length ? [conversationList(others.map(row))]
        : [el('p', 'alerts-empty', asked.length ? 'No other messages.' : 'No messages. The team writes to you here.')], contact),
      ...(page.announcements.length ? [section('Announcements', [conversationList(announcementRows(page.announcements))])] : []),
    ];
  }

  window.addEventListener('hashchange', show);
  return { show, sections, refresh, replyTo };
}
