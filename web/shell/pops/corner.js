// The two lists of the newest notifications: the app's under the bell, the agents' under the chat
// button. The bell opens its list with any click. The chat button opens and closes the chat; held
// down, or with a right click, it opens the list. Each carries its own unread number
// (notification-count.js); "See all" goes to the Notifications page.
import { api } from '../api.js';
import { openInChat } from '../open-chat.js';
import { openPopover } from '../../components/popover/popover.js';
import { when } from '../../pages/notifications/conversation.js';
import { kindName, kindOfNotice, SETTINGS } from '../../pages/notifications/kinds.js';
import { button, el, face } from './card.js';
import { clearPops } from './pops.js';

const HOLD_MS = 500;
const ROWS = 8;
let pictures = () => [];

const changed = () => window.dispatchEvent(new CustomEvent('v3-notices-read'));

async function agentRows() {
  const [{ entries, unread }, { requests }] = await Promise.all([api('/notifications/agents'), api('/staff-requests')]);
  const known = new Map(pictures().map((one) => [one.id, one]));
  const asked = requests.map((one) => ({ type: 'help', agent: { ...known.get(one.agent.id), name: one.agent.name }, title: (one.person || 'Someone') + ' asks for a person',
    text: one.reason || 'They wait in a chat.', from: one.agent.name, at: one.requested_at, unread: true, open: () => openInChat(one.session_id) }));
  return { unread, rows: [...asked, ...entries.map((entry) => ({
    type: entry.type, agent: { ...known.get(entry.agent.id), name: entry.agent.name || 'Agent' },
    title: entry.title || 'Chat', text: entry.text, from: entry.agent.name || 'Agent', at: entry.created_at, unread: entry.read_at === null,
    open: () => { void openInChat(entry.session_id); return api('/notifications/agents/read', 'POST', { id: entry.id }); },
  }))] };
}

async function appRows() {
  // What the team wrote stands on top while it is unread; the page has the rest.
  const [{ notices, unread }, counts] = await Promise.all([api('/notices'), api('/notifications/counts')]);
  const news = [['team', 'Message for the team', '#/admin/messages/'], ['messages', 'Message from the team', '#/notifications/'], ['announcements', 'Announcement', '#/notifications/announcement-']]
    .filter(([list]) => counts[list]?.newest && counts[list].count)
    .map(([list, title, page]) => ({ type: 'message', title, text: counts[list].newest.subject, unread: true,
      open: async () => { window.location.hash = page + (counts[list].newest.conversation ?? counts[list].newest.number); } }));
  return { unread, rows: [...news, ...notices.map((notice) => {
    const type = kindOfNotice(notice.kind);
    return { type, title: type ? kindName(type) : 'Notification', text: notice.message, at: notice.created_at, unread: notice.read_at === null,
      open: () => { window.location.hash = '#/notifications'; return api('/notices/read', 'POST', { id: notice.id }); } };
  })] };
}

const KINDS = {
  app: { title: 'App Notifications', read: appRows, all: '/notices/read', side: 'left', align: 'start' },
  agents: { title: 'Agent Notifications', read: agentRows, all: '/notifications/agents/read', side: 'right', align: 'end' },
};

/** Opens the list of `which` ('app' or 'agents') under `anchor`. */
export function openCorner(which, anchor) {
  const kind = KINDS[which];
  clearPops(kind.side);
  const content = el('div', 'notice-corner');
  const head = el('div', 'notice-corner-head');
  const body = el('div', 'notice-corner-rows');
  const foot = el('div', 'notice-corner-foot');
  const go = (hash) => button(hash === SETTINGS ? 'Settings' : 'See all', 'btn btn-sm', () => { popover.close(); window.location.hash = hash; });
  head.append(el('h2', '', kind.title));
  body.append(el('p', 'notice-corner-empty', 'Loading…'));
  foot.append(go('#/notifications'), go(SETTINGS));
  content.append(head, body, foot);
  const popover = openPopover({ anchor, content, label: kind.title, placement: 'below', width: 340, align: kind.align, className: 'notice-corner-pop' });

  const draw = async () => {
    const { rows, unread } = await kind.read();
    if (unread) {
      head.append(button('Mark all read', 'btn btn-sm', async (all) => {
        all.disabled = true;
        try { await api(kind.all, 'POST', {}); all.remove(); changed(); await draw(); } catch (error) { all.disabled = false; all.textContent = error.message; }
      }));
    }
    body.replaceChildren(...rows.slice(0, ROWS).map((row) => {
      const line = button('', 'notice-corner-row', () => {
        popover.close();
        void row.open().then(changed).catch(() => {});
      });
      line.dataset.read = String(!row.unread);
      const words = el('span', 'notice-corner-words');
      words.append(el('strong', '', row.title), el('span', '', row.text),
        el('small', '', [row.from, row.at && when(row.at), row.unread && 'Unread'].filter(Boolean).join(' · ')));
      line.append(face(row, 30), words);
      return line;
    }), ...(rows.length ? [] : [el('p', 'notice-corner-empty', 'Nothing yet.')]));
    popover.place();
  };
  draw().catch((error) => { body.replaceChildren(el('p', 'notice-corner-empty', error.message)); });
  return popover;
}

/** Held down or right-clicked, `node` opens its list; the click that ends a hold does nothing. */
function onHold(node, open) {
  let timer = 0;
  let held = false;
  const stop = () => clearTimeout(timer);
  node.addEventListener('pointerdown', (event) => {
    held = false;
    stop();
    if (event.pointerType !== 'mouse' || event.button === 0) timer = setTimeout(() => { held = true; open(); }, HOLD_MS);
  });
  for (const type of ['pointerup', 'pointercancel', 'pointerleave']) node.addEventListener(type, stop);
  node.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    stop();
    // A phone reports its own long press too: the list is open already.
    if (!held) open();
    held = held || event.pointerType === 'touch';
  });
  node.addEventListener('click', (event) => {
    if (!held) return;
    held = false;
    event.preventDefault();
    event.stopImmediatePropagation();
  }, true);
}

/** Wires the header's two buttons once; `agents()` gives the side menu's agents, for their pictures. */
export function startCorners(agents) {
  pictures = agents;
  const bell = document.getElementById('bell-button');
  const chat = document.getElementById('chat-button');
  if (!bell || !bell.hidden) return;
  bell.hidden = false;
  bell.addEventListener('click', () => openCorner('app', bell));
  onHold(bell, () => openCorner('app', bell));
  if (chat) onHold(chat, () => openCorner('agents', chat));
}
