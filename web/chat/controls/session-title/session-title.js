// Session title: the header control that names the open session. It draws the session the way
// the session list does (ui/chat/controls/session-dropdown/row.js): the agent avatar with its
// Main Chat or pinned ring, the title and flag above, the notification and time below, then a
// list icon. A press opens the session shelf (chat/session/shelf.js); the chat fills it through
// `showSession(item)` when a session attaches and as its runs change.

import { icon } from '../../../components/icon/icon.js';
import { createBlock, fillBlock, isLive, tickTimes } from '../../../../ui/chat/controls/session-dropdown/row.js';

// The avatar ring and the two-line block come from the session list styles.
const STYLES = ['row.css', 'session-list.css'].map((name) => `/ui/chat/controls/session-dropdown/${name}`)
  .concat('/ui/chat/main-chat-avatar/main-chat-avatar.css');

export function create() {
  for (const href of STYLES) {
    if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-session-title';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.title = 'Sessions';
  const avatar = document.createElement('span');
  avatar.setAttribute('aria-hidden', 'true');
  avatar.innerHTML = icon('bot', 18);
  const block = createBlock();
  // The embed widget names its agent through this label.
  block.querySelector('.session-row-title-label').classList.add('chat-session-title-label');
  const list = document.createElement('span');
  list.className = 'chat-session-title-list';
  list.setAttribute('aria-hidden', 'true');
  list.innerHTML = icon('list', 18);
  button.append(avatar, block, list);
  button.showSession = (item) => {
    avatar.className = 'session-row-agent-icon' + (item.main_chat === true ? ' session-row-agent-main' : item.pinned ? ' sess-title-agent-warning' : '') + (isLive(item) ? ' session-row-agent-running' : '');
    fillBlock(block, item, item.main_chat ? 'Main Chat' : item.title || 'New Session');
  };
  button.showSession({ main_chat: true });
  // The time below the title counts up while the control is on the page.
  const clock = setInterval(() => {
    if (button.isConnected) tickTimes(button);
    else if (button.dataset.mounted) clearInterval(clock);
    if (button.isConnected) button.dataset.mounted = '1';
  }, 1000);
  button.addEventListener('click', () => {
    button.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true }));
  });
  return button;
}
