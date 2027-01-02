// Messages from and to app users: conversations by whose turn it is (#/admin/messages), one of them
// (#/admin/messages/<id>), and a new one to a user (#/admin/messages/to/<user id>, from the Users
// page), and the announcements (announcements.js). What a user writes is shown as text. The server checks every right again.
import { api } from '../../../shell/api.js';
import { choiceDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { button, conversationList, conversationRow, el, messageForm, messageList, when } from '../../../pages/notifications/conversation.js';
import { announcementForm, announcementList } from './announcements.js';

const HOME = '#/admin/messages';
const STATES = [['waiting_for_us', 'Waiting for us'], ['waiting_for_user', 'Waiting for user'], ['open', 'No answer needed'], ['closed', 'Closed']];
const ANNOUNCEMENTS = 'announcements';
const EVERY_MS = 60000;

const nameOf = (person) => person?.display_name || person?.username || (person?.unreadable ? 'Account that cannot be read' : 'Deleted account');

export function mountMessages(mount) {
  const list = el('div');
  const talk = el('div');
  mount.replaceChildren(list, talk);
  let state = 'waiting_for_us';
  let shown = null;
  // Only the newest list read draws: the reader may have chosen another state meanwhile.
  let turn = 0;

  const failed = (host) => (error) => { host.replaceChildren(el('p', 'messages-empty', error.message)); };

  async function drawList() {
    const mine = ++turn;
    const announced = state === ANNOUNCEMENTS;
    const [page, sent] = await Promise.all([
      api('/admin/messages' + (announced ? '' : '?state=' + state)),
      announced ? announcementList(() => { window.location.hash = HOME + '/announce'; }) : null,
    ]);
    if (mine !== turn) return;
    const tabs = el('div', 'messages-states');
    for (const [id, label] of [...STATES.map(([key, name]) => [key, `${name} (${page.counts[key]})`]), [ANNOUNCEMENTS, 'Announcements']]) {
      const tab = button(label, 'btn', () => { state = id; drawList().catch(failed(list)); });
      tab.setAttribute('aria-pressed', String(id === state));
      tabs.append(tab);
    }
    if (sent) { list.replaceChildren(tabs, ...sent); return; }
    const rows = page.conversations.map((item) => conversationRow(item, HOME + '/' + item.id, nameOf(item.user) + ' · ' + when(item.updated_at)));
    list.replaceChildren(tabs, rows.length ? conversationList(rows) : el('p', 'messages-empty', 'No conversations here.'));
  }

  function back() {
    const link = el('a', 'msg-back', '‹ Messages');
    link.href = HOME;
    return link;
  }

  /** Reads the open conversation again; what is being typed stays. */
  async function refresh() {
    const at = shown;
    if (!at?.id) return;
    const { conversation, messages } = await api('/admin/messages/' + at.id);
    if (shown !== at) return;
    const last = messages.at(-1)?.number || 0;
    const now = conversation.state + conversation.replies;
    if (last !== at.last || now !== at.state) {
      at.last = last;
      at.state = now;
      at.title.textContent = conversation.subject;
      at.about.textContent = nameOf(conversation.user) + ' · ' + STATES.find(([id]) => id === conversation.state)[1]
        + (conversation.source_type === 'announcement' ? ' · answer to an announcement' : '')
        + (conversation.replies ? '' : ' · takes no more answers');
      at.body.replaceChildren(messageList(messages, {
        mine: (message) => message.from !== 'user',
        name: (message) => (message.from === 'app' ? 'The app' : nameOf(message.author)),
      }));
      at.form.hidden = false;
      at.close.hidden = conversation.state === 'closed' && !conversation.replies;
    }
    if (conversation.unread && !document.hidden) {
      await api('/admin/messages/' + at.id + '/read', 'POST', { number: last });
    }
  }

  async function askClose(at) {
    const answer = await choiceDialog({
      title: 'Close this conversation?',
      text: 'It is kept for a while and then deleted.',
      choices: [['Close', 'close'], ['Close, no more answers', 'end']],
    });
    if (!answer) return;
    try {
      await api('/admin/messages/' + at.id + '/close', 'POST', { replies: answer === 'close' });
      window.dispatchEvent(new CustomEvent('v3-notices-read'));
      await refresh();
    } catch (error) {
      at.status.textContent = error.message;
    }
  }

  function openConversation(id) {
    const at = {
      id, last: -1, state: '', title: el('h2', '', 'Conversation'), about: el('span', 'msg-about'), body: el('div', '', 'Loading…'), status: el('p', 'msg-status'),
      form: messageForm({
        label: 'Answer', answerNeeded: true,
        send: async (message) => {
          await api('/admin/messages/' + id, 'POST', message);
          window.dispatchEvent(new CustomEvent('v3-notices-read'));
          await refresh();
        },
      }),
    };
    at.close = button('Close conversation', 'btn messages-close', () => askClose(at));
    at.status.setAttribute('role', 'status');
    at.form.hidden = true;
    at.close.hidden = true;
    shown = at;
    talk.replaceChildren(back(), at.title, at.about, at.body, at.form, at.close, at.status);
    refresh().catch((error) => { if (shown === at) at.body.textContent = error.message; });
  }

  async function openForm(user) {
    const at = { to: user };
    shown = at;
    const title = el('h2', '', 'New Message');
    talk.replaceChildren(back(), title, messageForm({
      subject: true, answerNeeded: true,
      send: async (message) => {
        const { conversation } = await api('/admin/messages', 'POST', { ...message, user_id: user });
        window.location.replace(HOME + '/' + conversation);
      },
    }));
    const { accounts, unreadable = [] } = await api('/admin/access/accounts');
    const account = accounts.find((item) => item.user_id === user);
    if (shown === at) title.textContent = account ? 'New Message To ' + (account.profile?.display_name || account.username) : unreadable.includes(user) ? 'This account cannot be read' : 'This account is gone';
  }

  function openAnnouncementForm() {
    const at = {};
    shown = at;
    const body = el('div', '', 'Loading…');
    talk.replaceChildren(back(), el('h2', '', 'New Announcement'), body);
    announcementForm(() => { state = ANNOUNCEMENTS; window.location.hash = HOME; })
      .then((form) => { if (shown === at) body.replaceChildren(form); }, (error) => { body.textContent = error.message; });
  }

  /** Shows what the address names. */
  function show() {
    const hash = window.location.hash;
    if (!hash.startsWith(HOME)) return;
    const to = /^#\/admin\/messages\/to\/([^/]+)$/.exec(hash)?.[1];
    const id = /^#\/admin\/messages\/([\w-]+)$/.exec(hash)?.[1];
    list.hidden = Boolean(to || id);
    talk.hidden = !list.hidden;
    if (to) {
      openForm(decodeURIComponent(to)).catch(() => {});
    } else if (id === 'announce') {
      openAnnouncementForm();
    } else if (id) {
      if (shown?.id === id) refresh().catch(() => {});
      else openConversation(id);
    } else {
      shown = null;
      talk.replaceChildren();
      drawList().catch(failed(list));
    }
  }

  const readAgain = () => {
    if (document.hidden || !window.location.hash.startsWith(HOME)) return;
    if (shown) refresh().catch(() => {});
    else drawList().catch(() => {});
  };
  setInterval(readAgain, EVERY_MS);
  window.addEventListener('hashchange', show);
  window.addEventListener('v3-messages-changed', readAgain);
  document.addEventListener('visibilitychange', readAgain);
  show();
}
