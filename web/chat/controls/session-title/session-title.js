// Session title: the header control that names the open session. It draws the session the way
// the session list does (web/chat/controls/session-dropdown/row.js): the agent avatar with its
// Main Chat or pinned ring, the title and flag above, the notification and time below, then the
// current list mode's icon (sections or list). A press opens the session shelf
// (chat/session/shelf.js); the chat fills it through `showSession(item, agent, views)` when a session
// attaches and as its runs change. Settle and Archive are in the header's session menu (chat.js),
// never on the bar. The button itself is the control: the header paints it and puts the touch
// target on it, so anything wrapped around it would take its taps.

import { icon } from '../../../components/icon/icon.js';
import { agentAvatarElement } from '../../../components/agent-avatar/agent-avatar.js';
import { createBlock, fillBlock, isLive, setLiveRing, tickTimes } from '../session-dropdown/row.js';
import { readMode } from '../../session/sections.js';

// The avatar ring and the two-line block come from the session list styles.
const STYLES = ['row.css', 'session-list.css'].map((name) => `/web/chat/controls/session-dropdown/${name}`)
  .concat('/web/chat/session-avatar/session-avatar.css');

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
  const modeIcon = document.createElement('span');
  modeIcon.className = 'chat-session-title-list';
  modeIcon.setAttribute('aria-hidden', 'true');
  button.append(avatar, block, modeIcon);

  let current = { item: null, agent: null, views: null };
  const sectionMode = () => readMode(current.views) === 'section';
  const syncModeIcon = () => {
    const mode = sectionMode() ? 'sections' : 'list';
    if (modeIcon.dataset.mode !== mode) {
      modeIcon.dataset.mode = mode;
      modeIcon.innerHTML = icon(mode, 18);
    }
  };
  function draw() {
    const { item, agent } = current;
    syncModeIcon();
    if (item) {
      avatar.className = 'session-row-agent-icon' + (item.main_chat === true ? ' session-row-agent-main' : item.pinned ? ' sess-title-agent-warning' : '');
      // The mounted agent's stored identity wins; a row without a match still gets its letter.
      const mark = agent?.name ? agent : item.agent_name || item.agent_id
        ? { name: item.agent_name || item.agent_id, avatar_color: item.agent_avatar || item.avatar_color }
        : null;
      if (mark) avatar.replaceChildren(agentAvatarElement(mark, 18));
      setLiveRing(avatar, isLive(item), 18);
      fillBlock(block, item, item.main_chat ? 'Main Chat' : item.title || 'New Session', { ignoreDismissed: sectionMode() });
    }
  }
  button.showSession = (item, agent = null, views = null) => {
    current = { item, agent, views };
    draw();
  };
  // Blank until a session attaches: no session, Main Chat included, is shown before it is chosen.
  fillBlock(block, {}, '');
  syncModeIcon();
  // The time below the title counts up while the control is on the page.
  const clock = setInterval(() => {
    if (button.isConnected) tickTimes(button);
    else if (button.dataset.mounted) clearInterval(clock);
    if (button.isConnected) button.dataset.mounted = '1';
  }, 1000);
  const onMode = () => {
    if (!button.isConnected) { window.removeEventListener('v3:sessions-mode-changed', onMode); return; }
    draw();
  };
  window.addEventListener('v3:sessions-mode-changed', onMode);
  button.addEventListener('click', () => {
    button.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true }));
  });
  return button;
}
