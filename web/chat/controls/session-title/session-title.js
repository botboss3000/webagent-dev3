// Session title: the header control that names the open session. It draws the session the way
// the session list does (web/chat/controls/session-dropdown/row.js): the agent avatar with its
// Main Chat or pinned ring, the title and flag above, the notification and time below, then the
// current list mode's icon (sections or list). A press opens the session shelf
// (chat/session/shelf.js); the chat fills it through `showSession(item, agent, request)` when a
// session attaches and as its runs change. In section mode, hovering the bar shows the settle and
// archive squares over its right end, for the open session when it can be marked; their requests
// use the chat's request helper, so a widget visitor's marks go through its bearer transport.

import { api } from '../../../shell/api.js';
import { icon } from '../../../components/icon/icon.js';
import { agentAvatarElement } from '../../../components/agent-avatar/agent-avatar.js';
import { mutateSession, MENU_ACTIONS } from '../../../components/session-menu/session-menu.js';
import { createBlock, fillBlock, isLive, setLiveRing, tickTimes } from '../session-dropdown/row.js';
import { canMark, isArchived, markButton, readMode } from '../../session/sections.js';

// The avatar ring and the two-line block come from the session list styles.
const STYLES = ['row.css', 'session-list.css'].map((name) => `/web/chat/controls/session-dropdown/${name}`)
  .concat('/web/chat/session-avatar/session-avatar.css');

export function create() {
  for (const href of STYLES) {
    if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
  const wrap = document.createElement('span');
  wrap.className = 'chat-session-title-wrap';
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
  const marks = document.createElement('span');
  marks.className = 'chat-session-marks sess-marks';
  marks.hidden = true;
  wrap.append(button, marks);

  let current = { item: null, agent: null, request: api, order: null };
  const sectionMode = () => readMode() === 'section';
  const syncModeIcon = () => {
    const mode = sectionMode() ? 'sections' : 'list';
    if (modeIcon.dataset.mode !== mode) {
      modeIcon.dataset.mode = mode;
      modeIcon.innerHTML = icon(mode, 18);
    }
  };
  const pressMark = (kind, active) => {
    const item = current.item;
    if (!item) return Promise.resolve();
    const action = kind === 'settle' ? 'patch' : active ? 'unarchive' : 'archive';
    const fields = kind === 'settle' ? { settled: !active } : {};
    return mutateSession(current.request || api, item, action, fields).then((data) => {
      if (data?.session) Object.assign(item, data.session);
      draw();
      window.dispatchEvent(new Event('v3:sessions-changed'));
    }).catch((error) => {
      console.warn('Session mark failed', error);
      button.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error?.message || 'Session mark failed' } }));
      draw();
      throw error;
    });
  };
  // The hover marks exist only in section mode and for a session that can be settled or archived.
  // The session menu order decides which squares this person has: settle needs `flag`, archive needs `archive`.
  function drawMarks() {
    const item = current.item;
    const order = current.order || MENU_ACTIONS;
    const showSettle = order.includes('flag');
    const showArchive = order.includes('archive');
    const show = sectionMode() && !!item?.id && canMark(item) && (showSettle || showArchive);
    marks.hidden = !show;
    if (!show) {
      delete marks.dataset.state;
      marks.replaceChildren();
      return;
    }
    const settled = item.settled === true;
    const archived = isArchived(item);
    const state = `${item.id}:${settled}:${archived}:${showSettle ? 1 : 0}:${showArchive ? 1 : 0}`;
    if (marks.dataset.state === state) return;
    marks.dataset.state = state;
    const buttons = [];
    if (showSettle) buttons.push(markButton('settle', item, pressMark));
    if (showArchive) buttons.push(markButton('archive', item, pressMark));
    marks.replaceChildren(...buttons);
  }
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
    drawMarks();
  }
  button.showSession = (item, agent = null, request = api, order = null) => {
    current = { item, agent, request: request || api, order: order || null };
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
  return wrap;
}
