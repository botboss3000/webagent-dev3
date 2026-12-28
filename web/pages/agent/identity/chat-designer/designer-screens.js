'use strict';

// What the chat opens over itself, drawn open in the Chat designer's sample: the session list (one
// row held, with its menu, and one swiped aside, with its buttons) and the Chat options panel. The
// rows are made from the chat's own parts and styles with sample content, and nothing in them acts:
// the designer reads which one was pressed from data-screen-item ("menu.pin", "options.attach").

import {agentAvatarElement} from '../../../../components/agent-avatar/agent-avatar.js';
import {createButton} from '../../../../components/button/button.js';
import {icon} from '../../../../components/icon/icon.js';
import {addShelfStyles} from '../../../../chat/session/shelf.js';
import {createBlock, fillBlock} from '../../../../chat/controls/session-dropdown/row.js';
import {optionRow} from '../../../../chat/controls/chat-options/panel.js';

const STYLES = ['/web/chat/session/shelf.css', '/web/components/session-menu/session-menu.css', '/web/components/popover/popover.css'];
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

const MENU_ICONS = {pin: 'pin', rename: 'pencil', widget: 'messages-square', refresh: 'refresh-cw', flag: 'bell-off', archive: 'archive', copy_agent_id: 'copy', copy_session_id: 'copy'};
const SWIPE_ICONS = {pin: 'pin', rename: 'pencil', archive: 'archive'};
const SWIPE_SLOT = 72; // one swipe button's width, as in chat/session/shelf.js
const OPTION_ICONS = {attach: 'plus', mode: 'shield', browser: 'monitor', models: 'cpu', 'context-summary': 'gauge', 'chat-configurator': 'layers',
  'sub-agents': 'fork', tasks: 'list', issues: 'gauge', builds: 'hammer', artifacts: 'box', actions: 'zap', 'main-notes': 'book'};
const OPTION_VALUES = {mode: 'Standard', 'context-summary': '24%', 'sub-agents': '1', tasks: '2 of 5', builds: '1', artifacts: '3', actions: '4', issues: '1'};
const OPENS_LIST = new Set(['mode', 'browser', 'models', 'context-summary', 'chat-configurator']);

const ago = seconds => Math.floor(Date.now() / 1000) - seconds;
const SESSIONS = [
  {id: 's1', title: 'Order 1042 delivery', notification: 'It should arrive on Thursday.', last_active_at: ago(120)},
  {id: 's2', title: 'Opening hours', notification: 'We open at nine on weekdays.', last_active_at: ago(2700), pinned: true},
  {id: 's3', title: 'Return a jacket', notification: 'I have sent the return label.', last_active_at: ago(10800)},
  {id: 's4', title: 'Gift ideas', notification: 'Three picks under $40.', last_active_at: ago(90000)},
  {id: 's5', title: 'Change my address', notification: 'Your address is updated.', last_active_at: ago(260000)},
];

/** The open `kind` over a dimmed chat. `shown`: the actions of each list the edited level has, as
 *  {menu, swipe, options: [{id, title}]}; `sheet`: Chat options as the phone's bottom sheet. */
export function drawScreen(kind, {shown, agent, sheet = false}) {
  for (const href of STYLES) if (!document.querySelector(`link[href^="${href}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href}));
  const screen = node('div', 'cd-screen');
  screen.dataset.screen = kind;
  screen.append(kind === 'sessions' ? sessionList(shown, agent) : chatOptions(shown, sheet));
  return screen;
}

function sessionList({menu = [], swipe = []}, agent) {
  addShelfStyles();
  const shelf = node('aside', 'chat-shelf');
  shelf.dataset.screenBody = '';
  shelf.setAttribute('aria-label', 'Sample session list');
  const head = node('div', 'chat-shelf-head');
  head.append(node('h2', '', 'Sessions'));
  const list = node('div', 'chat-shelf-list');
  list.dataset.screenScroll = '';
  SESSIONS.forEach((item, index) => {
    const row = node('button', 'chat-shelf-row');
    row.type = 'button';
    const avatar = node('span', 'session-row-agent-icon' + (item.pinned ? ' sess-title-agent-warning' : ''));
    avatar.append(agentAvatarElement(agent, 18));
    row.append(avatar, fillBlock(createBlock(), item));
    const held = index === 1 && menu.length > 0;
    if (held) row.setAttribute('aria-current', 'true');
    list.append(index === 0 && swipe.length ? swiped(row, swipe) : row);
    if (held) list.append(heldMenu(menu));
  });
  shelf.append(head, list);
  return shelf;
}

// The first row, swiped aside: its buttons stand at the right edge.
function swiped(row, swipe) {
  const wrap = node('div', 'chat-shelf-swipe');
  wrap.dataset.swipeRow = 'open';
  const actions = node('div', 'chat-shelf-swipe-actions');
  for (const {id, title} of swipe) {
    const {element} = createButton({size: 'lg', label: title, iconHtml: icon(SWIPE_ICONS[id] || 'circle', 18), stacked: true,
      kind: id === 'archive' ? 'danger' : undefined, className: 'chat-shelf-swipe-btn is-' + id, onPress() {}});
    element.dataset.screenItem = 'swipe.' + id;
    actions.append(element);
  }
  const width = swipe.length * SWIPE_SLOT;
  wrap.style.setProperty('--actions-w', width + 'px');
  wrap.style.setProperty('--swipe-x', -width + 'px');
  wrap.append(actions, row);
  return wrap;
}

function heldMenu(menu) {
  const box = node('div', 'popover is-open cd-screen-menu');
  const list = node('div', 'popover-menu');
  for (const {id, title} of menu) {
    const item = node('button', 'popover-item');
    item.type = 'button';
    item.dataset.screenItem = 'menu.' + id;
    // The real menu's placeholders, which the app's Lucide script draws.
    const glyph = node('i');
    glyph.dataset.lucide = MENU_ICONS[id] || 'circle';
    glyph.style.cssText = 'width:16px;height:16px';
    item.append(glyph);
    item.append(node('span', '', title));
    list.append(item);
  }
  box.append(list);
  return box;
}

function chatOptions({options = []}, sheet) {
  const panel = node('div', 'chat-options-panel');
  const view = node('div', 'chat-options-view');
  for (const {id, title} of options) {
    const row = optionRow({glyph: icon(OPTION_ICONS[id] || 'list', 18), label: title, value: OPTION_VALUES[id] || '', chevron: OPENS_LIST.has(id), onClick() {}});
    row.dataset.screenItem = 'options.' + id;
    view.append(row);
  }
  if (!options.length) view.append(node('p', 'ac-hint cd-screen-empty', 'No rows: the button opens nothing.'));
  panel.append(view);
  const box = node('div', sheet ? 'chat-options-sheet is-contained' : 'popover is-open');
  box.dataset.screenBody = '';
  if (sheet) {
    const grip = node('div', 'chat-options-sheet-grip');
    grip.append(node('span'));
    const body = node('div', 'chat-options-sheet-body');
    body.dataset.screenScroll = '';
    body.append(panel);
    box.append(grip, body);
  } else {
    box.dataset.screenScroll = '';
    box.append(panel);
  }
  return box;
}
