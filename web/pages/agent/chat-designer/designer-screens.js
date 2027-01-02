'use strict';

// What the chat opens over itself, drawn open in the Chat Designer's sample: the session list (plain
// rows, the second swiped aside with its buttons and the third with its menu over the rows below) and the
// Chat options panel. It is made from the chat's own parts and styles with sample content, and opens and closes with the
// chat's own motion. The designer reads which action was pressed from data-screen-item ("menu.pin", "options.attach").
// Nothing in the rows acts; what does is marked data-screen-act: the session list's view button, its headings and Close.

import {agentAvatarElement} from '../../../components/agent-avatar/agent-avatar.js';
import {createButton} from '../../../components/button/button.js';
import {icon} from '../../../components/icon/icon.js';
import {createShelf} from '../../../components/shelf/shelf.js';
import {addShelfStyles} from '../../../chat/session/shelf.js';
import {DEFAULT_OPEN_SECTIONS, SECTION_KEYS, TOP_SECTIONS, goToSection, keepHeaderInView, layoutStickySections, paintModeButton, sectionHead, viewsOf} from '../../../chat/session/sections.js';
import {watchPlaces} from '../../../chat/session/row-motion.js';
import {createBlock, fillBlock, isLive, liveRingHTML} from '../../../chat/controls/session-dropdown/row.js';
import {optionRow} from '../../../chat/controls/chat-options/panel.js';

const STYLES = ['/web/chat/session/shelf.css', '/web/components/session-menu/session-menu.css', '/web/components/popover/popover.css'];
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

const MENU_ICONS = {settle: 'circle-check', pin: 'pin', rename: 'pencil', widget: 'messages-square', refresh: 'refresh-cw', flag: 'bell-off', archive: 'archive', copy_session_id: 'copy'};
const SWIPE_ICONS = {settle: 'check', pin: 'pin', rename: 'pencil', archive: 'archive'};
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
// Where the section view puts them; the rest are in Open. The list view leaves Settled and Archived out, as the chat does.
for (const index of [0, 1]) Object.assign(SESSIONS[index], {section: 'needs_input', flag: 'needs_input', flag_dismissed: true});
Object.assign(SESSIONS[6], {section: 'working', run_status: 'running', run_started_at: ago(95), activity_counts: {tools: 3}});
Object.assign(SESSIONS[9], {section: 'waiting', flag: 'waiting', flag_dismissed: true});
const PUT_AWAY = [
  ['settled', 'Price match', 'We matched the price.', 2900000],
  ['settled', 'Lost receipt', 'I sent a copy.', 3400000],
  ['settled', 'Colour choices', 'You picked the green one.', 4000000],
  ['archived', 'Summer sale', 'The sale has ended.', 7000000],
  ['archived', 'Old order 877', 'It arrived in June.', 9000000],
].map(([section, title, notification, age], index) => ({id: 'p' + index, section, title, notification, last_active_at: ago(age)}));

/** Loads what the screens wear, so the first one opens finished. */
export function addScreenStyles() {
  addShelfStyles();
  for (const href of STYLES) if (!document.querySelector(`link[href^="${href}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href}));
}

const FADE_MS = 300; // how long the app's popover takes to go (components/popover)
// The longest of an element's transitions, in ms; 0 where motion is reduced.
const motionOf = element => Math.max(0, ...getComputedStyle(element).transitionDuration.split(',').map(one => (parseFloat(one) || 0) * (/\dms/.test(one) ? 1 : 1000)));

/** `kind` over a dimmed chat, closed until open(). `shown`: the actions of each list the edited level has, as
 *  {menu, swipe, options: [{id, title}]}; `sheet`: Chat options as the phone's bottom sheet; `views`: the session
 *  list's views setting; `kept`: an object of the caller's that keeps the view and open sections picked in the sample
 *  from one drawing to the next, until that setting changes. Returns {element, measure(), rest(), open(still),
 *  close(after), act(target)}: rest() is where its panel stands once open, as measure() found it before; open()
 *  answers how many ms that takes (`still`: at once), close() takes it away and then runs `after`, and act() does
 *  what a pressed data-screen-act does, true for Close, which is the caller's to do. */
export function drawScreen(kind, {shown, agent, sheet = false, views = null, kept = {}}) {
  addScreenStyles();
  const screen = node('div', 'cd-screen'), dim = node('div', 'chat-shelf-backdrop');
  screen.dataset.screen = kind;
  const list = kind === 'sessions', sample = list ? sessionList(shown, agent, views, kept) : null, panel = sample?.element || chatOptions(shown, sheet);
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
    act: target => sample?.act(target) || false,
    measure() {
      still(() => {
        set(true);
        sample?.stick();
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

function sessionList({menu = [], swipe = []}, agent, views, kept) {
  const {shown, first} = viewsOf(views), set = JSON.stringify([shown, first]);
  if (kept.set !== set) Object.assign(kept, {set, mode: first, open: kept.open || DEFAULT_OPEN_SECTIONS.slice()});
  const shelf = node('aside', 'chat-shelf');
  shelf.dataset.screenBody = '';
  shelf.setAttribute('aria-label', 'Sample session list');
  const head = node('div', 'chat-shelf-head');
  const press = (act, title, glyph) => {
    const button = node('button', 'chat-shelf-btn');
    Object.assign(button, {type: 'button', title, innerHTML: glyph ? icon(glyph, 18) : ''});
    button.setAttribute('aria-label', title);
    if (act) button.dataset.screenAct = act;
    return button;
  };
  const switcher = press('view', '', '');
  switcher.classList.add('chat-shelf-mode');
  head.append(node('h2', '', 'Sessions'), ...(shown.length > 1 ? [switcher] : []), press('', 'New session', 'plus'), press('close', 'Close', 'chevron'));
  const list = node('div', 'chat-shelf-list');
  list.dataset.screenScroll = '';
  const sections = () => kept.mode === 'section';
  function rowOf(item) {
    const row = node('button', 'chat-shelf-row'), index = SESSIONS.indexOf(item);
    row.type = 'button';
    const avatar = node('span', 'session-row-agent-icon');
    avatar.append(agentAvatarElement(agent, 18));
    if (isLive(item)) avatar.insertAdjacentHTML('beforeend', liveRingHTML(18));
    row.append(avatar, fillBlock(createBlock(), item, item.title, {ignoreDismissed: sections()}));
    const buttons = index === SWIPED ? (sections() ? sectionButtons(menu, swipe) : swipe) : [], entries = index === HELD ? (sections() ? sectionMenu(menu) : menu) : [];
    const place = buttons.length ? swiped(row, buttons) : entries.length ? held(row, entries) : row;
    place.dataset.place = item.id;
    return place;
  }
  const inSection = key => [...SESSIONS, ...PUT_AWAY].filter(item => (item.section || 'open') === key);
  const stick = () => layoutStickySections([...list.querySelectorAll('.chat-shelf-section-head')]);
  function draw() {
    if (shown.length > 1) paintModeButton(switcher, kept.mode);
    const content = node('div', 'chat-shelf-sections'), at = list.scrollTop;
    if (!sections()) content.append(...SESSIONS.map(rowOf));
    else for (const key of SECTION_KEYS) {
      const items = inSection(key), open = kept.open.includes(key), heading = sectionHead(key, items.length, open);
      heading.dataset.screenAct = 'section';
      heading.classList.toggle('is-bottom-first', key === SECTION_KEYS.find(id => !TOP_SECTIONS.includes(id)));
      content.append(heading);
      if (!open) continue;
      const rows = node('div', 'chat-shelf-section-rows');
      rows.dataset.section = key;
      rows.append(...items.map(rowOf));
      content.append(rows);
    }
    list.replaceChildren(content);
    list.scrollTop = at;
    window.lucide?.createIcons?.(); // the open menu's icons
    stick();
  }
  function toggle(key) {
    const find = () => list.querySelector(`.chat-shelf-section-head[data-section="${key}"]`), open = kept.open.includes(key);
    if (open && goToSection(list, find())) return;
    const play = watchPlaces(list);
    kept.open = open ? kept.open.filter(id => id !== key) : [...kept.open, key];
    draw();
    keepHeaderInView(list, find(), {expanded: !open});
    play({opened: open ? null : 'section:' + key, into: place => {
      const item = [...SESSIONS, ...PUT_AWAY].find(one => one.id === place);
      return item ? 'section:' + (item.section || 'open') : null;
    }});
    find().focus({preventScroll: true});
  }
  shelf.append(head, list);
  draw();
  return {element: shelf, stick, act(target) {
    const pressed = target.closest('[data-screen-act]'), act = pressed.dataset.screenAct;
    if (act === 'section') toggle(pressed.dataset.section);
    else if (act === 'view') { kept.mode = sections() ? 'list' : 'section'; list.scrollTop = 0; draw(); }
    return act === 'close';
  }};
}

// The section view's own buttons and menu (chat/session/shelf.js sectionFrameFor, components/session-menu): Settle comes
// with the menu's flag action, and every other one shows where either list has it.
function sectionButtons(menu, swipe) {
  const find = id => swipe.find(item => item.id === id) || menu.find(item => item.id === id);
  return [find('flag') && {id: 'settle', title: 'Settle'}, ...['archive', 'rename'].map(find)].filter(Boolean)
    .map(({id, title}) => ({id, title: {archive: 'Archive', rename: 'Rename'}[id] || title, silent: !swipe.some(item => item.id === id)}));
}
const sectionMenu = menu => [...menu.filter(item => item.id === 'flag').map(() => ({id: 'flag', title: 'Settle session', glyph: 'settle'})), ...menu.filter(item => item.id !== 'flag')];

// A row swiped aside: its buttons stand at the right edge.
function swiped(row, swipe) {
  const wrap = node('div', 'chat-shelf-swipe');
  wrap.dataset.swipeRow = 'open';
  const actions = node('div', 'chat-shelf-swipe-actions');
  for (const {id, title, silent = false} of swipe) {
    const {element} = createButton({size: 'lg', label: title, iconHtml: icon(SWIPE_ICONS[id] || 'circle', 18), stacked: true,
      kind: id === 'archive' ? 'danger' : undefined, className: 'chat-shelf-swipe-btn is-' + id, onPress() {}});
    if (!silent) element.dataset.screenItem = 'swipe.' + id; // one that isn't in the swipe list picks the whole list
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
  for (const {id, title, glyph: drawn = id} of menu) {
    const item = node('button', 'popover-item');
    item.type = 'button';
    item.dataset.screenItem = 'menu.' + id;
    // The real menu's placeholders, which the app's Lucide script draws.
    const glyph = node('i');
    glyph.dataset.lucide = MENU_ICONS[drawn] || 'circle';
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
