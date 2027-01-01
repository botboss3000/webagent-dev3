'use strict';

// What the chat opens over itself, drawn open in the Chat Designer's sample: the session list (plain
// rows, the second swiped aside with its buttons and the third with its menu over the rows below) and the
// Chat options panel. The rows are made from the chat's own parts and styles with sample content, and nothing in them acts:
// It opens and closes with the chat's own motion. The designer reads which one was pressed from data-screen-item ("menu.pin", "options.attach").

import {agentAvatarElement} from '../../../components/agent-avatar/agent-avatar.js';
import {createButton} from '../../../components/button/button.js';
import {icon} from '../../../components/icon/icon.js';
import {createShelf} from '../../../components/shelf/shelf.js';
import {addShelfStyles} from '../../../chat/session/shelf.js';
import {createBlock, fillBlock} from '../../../chat/controls/session-dropdown/row.js';
import {optionRow} from '../../../chat/controls/chat-options/panel.js';

const STYLES = ['/web/chat/session/shelf.css', '/web/components/session-menu/session-menu.css', '/web/components/popover/popover.css'];
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

const MENU_ICONS = {pin: 'pin', rename: 'pencil', widget: 'messages-square', refresh: 'refresh-cw', flag: 'bell-off', archive: 'archive', copy_session_id: 'copy'};
const SWIPE_ICONS = {pin: 'pin', rename: 'pencil', archive: 'archive'};
const SWIPE_SLOT = 72; // one swipe button's width, as in chat/session/shelf.js
const OPTION_ICONS = {attach: 'plus', mode: 'shield', browser: 'monitor', models: 'cpu', 'context-summary': 'gauge', 'chat-configurator': 'layers',
  'sub-agents': 'fork', tasks: 'list', issues: 'gauge', builds: 'hammer', artifacts: 'box', actions: 'zap', 'main-notes': 'book'};
const OPTION_VALUES = {mode: 'Standard', 'context-summary': '24%', 'sub-agents': '1', tasks: '2 of 5', builds: '1', artifacts: '3', actions: '4', issues: '1'};
const OPENS_LIST = new Set(['mode', 'browser', 'models', 'context-summary', 'chat-configurator']);

const ago = seconds => Math.floor(Date.now() / 1000) - seconds;
// More than the tallest sample holds, so rows fill the list and stand behind the menu, as in the chat.
const SESSIONS = [
  ['Order 1042 delivery', 'It should arrive on Thursday.', 120],
  ['Opening hours', 'We open at nine on weekdays.', 2700],
  ['Return a jacket', 'I have sent the return label.', 10800],
  ['Gift ideas', 'Three picks under $40.', 21600],
  ['Change my address', 'Your address is updated.', 43200],
  ['Size guide', 'A medium should fit you.', 90000],
  ['Missing parcel', 'The courier found it.', 180000],
  ['Discount code', 'The code works until Sunday.', 260000],
  ['Cancel order 1038', 'The order is cancelled.', 350000],
  ['Store in town', 'The nearest one is on Mill Road.', 430000],
  ['Refund status', 'It was paid back on Monday.', 520000],
  ['Warranty question', 'You have two years.', 610000],
  ['Wool care', 'Wash it cold, by hand.', 870000],
  ['Gift wrapping', 'We can wrap it for you.', 1300000],
  ['Invoice copy', 'I sent it to your inbox.', 1900000],
  ['Back in stock', 'The blue one is here again.', 2400000],
].map(([title, notification, age], index) => ({id: 's' + (index + 1), title, notification, last_active_at: ago(age)}));
const SWIPED = 1, HELD = 2; // the second row stands swiped aside, the third has its menu open

/** Loads what the screens wear, so the first one opens finished. */
export function addScreenStyles() {
  addShelfStyles();
  for (const href of STYLES) if (!document.querySelector(`link[href^="${href}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href}));
}

const FADE_MS = 300; // how long the app's popover takes to go (components/popover)
// The longest of an element's transitions, in ms; 0 where motion is reduced.
const motionOf = element => Math.max(0, ...getComputedStyle(element).transitionDuration.split(',').map(one => (parseFloat(one) || 0) * (/\dms/.test(one) ? 1 : 1000)));

/** `kind` over a dimmed chat, closed until open(). `shown`: the actions of each list the edited level has, as
 *  {menu, swipe, options: [{id, title}]}; `sheet`: Chat options as the phone's bottom sheet. Returns
 *  {element, measure(), rest(), open(still), close(after)}: rest() is where its panel stands once open, as
 *  measure() found it before; open() answers how many ms that takes (`still`: at once), and close() takes it
 *  away and then runs `after`. */
export function drawScreen(kind, {shown, agent, sheet = false}) {
  addScreenStyles();
  const screen = node('div', 'cd-screen'), dim = node('div', 'chat-shelf-backdrop');
  screen.dataset.screen = kind;
  const list = kind === 'sessions', panel = list ? sessionList(shown, agent) : chatOptions(shown, sheet);
  // The session list and the phone's sheet slide as the app's shelf does; on a desktop Chat options is a popover.
  const shelf = list || sheet ? createShelf({side: list ? 'right' : 'bottom', panel, backdrop: dim}) : null;
  if (!shelf) dim.classList.add('shelf-backdrop', 'is-contained');
  screen.append(dim, panel);
  if (shelf) for (const part of [dim, panel]) part.classList.add('is-contained');
  const set = on => { for (const part of [dim, panel]) part.classList.toggle('is-open', on); };
  const still = work => { screen.classList.add('is-still'); const answer = work(); void panel.offsetWidth; screen.classList.remove('is-still'); return answer; };
  let at = null; // the open panel's box, from the screen's own corner
  return {
    element: screen,
    measure() {
      still(() => {
        set(true);
        const box = panel.getBoundingClientRect(), from = screen.getBoundingClientRect();
        at = {left: box.left - from.left, top: box.top - from.top, width: box.width, height: box.height};
        set(false);
      });
    },
    rest() {
      const from = screen.getBoundingClientRect(), left = from.left + at.left, top = from.top + at.top;
      return {left, top, right: left + at.width, bottom: top + at.height, width: at.width, height: at.height};
    },
    open(atOnce = false) {
      const show = () => { if (shelf) shelf.open(screen); else { void panel.offsetWidth; set(true); } };
      if (atOnce) { still(show); return 0; }
      show();
      return motionOf(panel);
    },
    close(after) {
      const gone = () => { screen.remove(); after?.(); };
      if (shelf) { shelf.close({after: gone}); return; }
      const ms = motionOf(panel) && FADE_MS;
      set(false);
      if (ms) setTimeout(gone, ms); else gone();
    },
  };
}

function sessionList({menu = [], swipe = []}, agent) {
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
    const avatar = node('span', 'session-row-agent-icon');
    avatar.append(agentAvatarElement(agent, 18));
    row.append(avatar, fillBlock(createBlock(), item));
    if (index === SWIPED && swipe.length) list.append(swiped(row, swipe));
    else if (index === HELD && menu.length) list.append(held(row, menu));
    else list.append(row);
  });
  shelf.append(head, list);
  return shelf;
}

// A row swiped aside: its buttons stand at the right edge.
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

// A held row with its menu, which stands over the rows below and scrolls with them.
function held(row, menu) {
  const wrap = node('div', 'cd-screen-held');
  row.setAttribute('aria-current', 'true');
  wrap.append(row, heldMenu(menu));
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
  const box = node('div', sheet ? 'chat-options-sheet' : 'popover');
  box.dataset.screenBody = '';
  if (sheet) {
    const grip = node('div', 'shelf-grip');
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
