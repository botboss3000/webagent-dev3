// Session shelf: slides in from the right when the header's session title is pressed and lists
// the sessions with the same two-line rows as the old session dropdown
// (web/chat/controls/session-dropdown/row.js). The heading is a filter: it starts at All agent
// sessions, and its popover offers All agents and this account's agents (the same `agents`
// loader the sidebar uses) to narrow the list. Choosing a row, or New session, hands the session
// to `select` and closes the shelf. New session first lists the agents this account can start a
// session with; the chosen agent starts the session through `startAgent`.
// The heading's mode button switches between section mode (session/sections.js: Main Chats above
// six status sections, every section header kept on screen, settle/archive marks on hover and in
// the swipe strip with an overswipe that acts on the first button) and list mode (the first 40
// active sessions, the next 40 loaded as it scrolls; session/shelf-pages.js). Both share the
// saved mode and open sections.
// On a touch screen a row swiped left slides aside to show the buttons its agent's design names
// (Pin, Rename and Archive unless changed; at most three fit), which follow the finger in from
// the right edge. Rename opens an expanding composer over the row with the session's name;
// Archive asks for a second tap, as the right-click menu does.

import { api } from '../../shell/api.js';
import { cachedFirstPage, refreshFirstPage, sectionPages, sessionPage } from './shelf-pages.js';
import { createButton } from '../../components/button/button.js';
import { createExpandingComposer } from '../../components/expanding-composer/expanding-composer.js';
import { openPopover } from '../../components/popover/popover.js';
import { bindSessionMenu, mutateSession, renameInline, rowActions, MENU_ACTIONS } from '../../components/session-menu/session-menu.js';
import { icon } from '../../components/icon/icon.js';
import { createShelf } from '../../components/shelf/shelf.js';
import { backAnswered, pushBackHandler } from '../../shell/history-back.js';
import { agentAvatarElement } from '../../components/agent-avatar/agent-avatar.js';
import { leaveChat } from '../sharing/leave-chat.js';
import { createBlock, fillBlock, isLive, liveRingHTML, setFlagCatalog, tickTimes } from '../controls/session-dropdown/row.js';
import { SECTION_KEYS, SECTION_LABELS, canMark, groupSessions, isArchived, isMainChat, layoutStickySections, markButton, readMode, readOpenSections, toggleOpenSection, writeMode } from './sections.js';

// The agent avatar and its Main Chat and live-run treatments come from the session list styles.
const STYLES = ['row.css', 'session-list.css', 'menu.css'].map((name) => `/web/chat/controls/session-dropdown/${name}`)
  .concat('/web/chat/session-avatar/session-avatar.css');

// Width of one swipe action button's slot, in CSS px.
const ACTION_W = 72;
// How far a touch moves before it counts as a swipe or a scroll.
const SWIPE_LOCK_PX = 10;
// How far past fully open a section-mode swipe arms its first button, in CSS px.
const OVER_W = 24;

let open = null;
// Each swipe frame's Archive button disarm, so closing the row also cancels an armed Archive.
const disarmers = new WeakMap();
// The agent roster the shelf last loaded, so rows drawn from a kept page get their avatars at once.
let lastRoster = null;

/** Adds the session list stylesheets the shelf's rows use, once per page. */
export function addShelfStyles() {
  for (const href of STYLES) {
    if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
}

function rowFor(item, current, agent, sectionMode = false) {
  const row = document.createElement('button');
  row.type = 'button';
  row.className = 'chat-shelf-row';
  row.dataset.id = item.id;
  if (item.id === current) row.setAttribute('aria-current', 'true');
  // The agent avatar at the left, as the session dropdown and the Sessions page draw it.
  const avatar = document.createElement('span');
  avatar.className = 'session-row-agent-icon' + (item.main_chat === true ? ' session-row-agent-main' : item.pinned ? ' sess-title-agent-warning' : '');
  avatar.setAttribute('aria-hidden', 'true');
  avatar.append(agentAvatarElement(agent, 18));
  if (isLive(item)) avatar.insertAdjacentHTML('beforeend', liveRingHTML(18));
  row.append(avatar, fillBlock(createBlock(), item, item.main_chat ? 'Main Chat' : item.title || 'New Session', { ignoreDismissed: sectionMode }));
  return row;
}

const DEFAULT_SWIPE = ['pin', 'rename', 'archive'];
const MOST_SWIPE = 3;

// A row in its swipe frame: its buttons wait off the right edge until the row is swiped left.
// Main Chat and protected sessions have no Archive, a chat someone else shared none at all; a row
// with no buttons is not swipeable.
function swipeFrameFor(item, row, order, { pin, rename, archive }) {
  const wrap = document.createElement('div');
  wrap.className = 'chat-shelf-swipe';
  wrap.dataset.id = item.id;
  wrap.dataset.swipeRow = 'closed';
  const actions = document.createElement('div');
  actions.className = 'chat-shelf-swipe-actions';
  const make = {
    pin: () => createButton({ size: 'lg', label: item.pinned ? 'Unpin' : 'Pin', iconHtml: icon('pin', 18), stacked: true, className: 'chat-shelf-swipe-btn is-pin', onPress: () => pin(wrap) }),
    rename: () => createButton({ size: 'lg', label: 'Rename', iconHtml: icon('pencil', 18), stacked: true, className: 'chat-shelf-swipe-btn is-rename', onPress: () => rename(wrap) }),
    archive: () => createButton({ size: 'lg', label: 'Archive', iconHtml: icon('archive', 18), stacked: true, kind: 'danger', confirm: 'Archive?', className: 'chat-shelf-swipe-btn is-archive', onPress: () => archive(wrap) }),
  };
  for (const id of rowActions(item, order).filter((id) => make[id]).slice(0, MOST_SWIPE)) {
    const button = make[id]();
    actions.append(button.element);
    if (id === 'archive') disarmers.set(wrap, button.disarm);
  }
  for (const button of actions.children) button.tabIndex = -1;
  wrap.style.setProperty('--actions-w', actions.children.length * ACTION_W + 'px');
  wrap.append(actions, row);
  return wrap;
}

/** Closes the open shelf, if any. */
export function closeShelf() {
  open?.();
}

/**
 * Opens the shelf for `agentId`, marking `current`. `select(item)` receives the chosen session
 * row; `trigger` is the header control, which gets focus back on close. With `agents`, the shelf
 * starts on All agent sessions, its heading filters by agent, and New session lists the account's
 * agents; `startAgent(agentId, item)` opens the chosen one's session on that agent's surface.
 * Without it (the embed widget), the shelf lists `agentId`'s sessions and a session starts for
 * that agent directly. `container` (the corner chat's window panel) holds the shelf inside that
 * window instead of over the whole page.
 */
export function openShelf({ agentId, current, select, trigger, request = api, agents = null, startAgent = null, agentMeta = null, container = null }) {
  if (open) return;
  addShelfStyles();
  const supportsFilter = typeof agents === 'function';
  // null lists every agent's sessions; an agent id narrows the list. A single-agent host has no
  // filter and keeps showing only its own sessions.
  let agentFilter = supportsFilter ? null : agentId;
  let agentChoices = null;
  let choicesPromise = null;
  let choicesVersion = 0;
  const agentList = (body) => (Array.isArray(body) ? body : body.agents || [])
    .filter((agent) => agent && typeof agent.id === 'string');
  // The roster supplies every row's stored colour, so it is loaded once for the shelf rather
  // than only when the picker or filter opens.
  function loadChoices() {
    if (agentChoices) return Promise.resolve(agentChoices);
    if (!choicesPromise) {
      const version = choicesVersion;
      choicesPromise = Promise.resolve().then(agents)
        .then((body) => {
          const list = agentList(body);
          if (version === choicesVersion) lastRoster = agentChoices = list;
          return list;
        })
        .catch((error) => {
          if (version === choicesVersion) choicesPromise = null;
          throw error;
        });
    }
    return choicesPromise;
  }
  if (supportsFilter) void loadChoices().catch(() => {});
  const backdrop = document.createElement('div');
  backdrop.className = 'chat-shelf-backdrop';
  const shelf = document.createElement('aside');
  shelf.className = 'chat-shelf';
  shelf.setAttribute('role', 'dialog');
  shelf.setAttribute('aria-label', supportsFilter ? 'All agent sessions' : 'Sessions');

  const head = document.createElement('div');
  head.className = 'chat-shelf-head';
  const title = document.createElement('h2');
  title.className = 'chat-shelf-title';
  let filterButton = null;
  if (supportsFilter) {
    filterButton = document.createElement('button');
    filterButton.type = 'button';
    filterButton.className = 'chat-shelf-filter';
    filterButton.title = 'Filter sessions by agent';
    filterButton.setAttribute('aria-haspopup', 'menu');
    filterButton.setAttribute('aria-expanded', 'false');
    filterButton.innerHTML = '<span class="chat-shelf-filter-label">All agent sessions</span><span class="chat-shelf-filter-icon">' + icon('filter', 16) + '</span>';
    filterButton.addEventListener('click', () => { void openFilter(); });
    title.append(filterButton);
  } else {
    title.textContent = 'Sessions';
  }
  // Section mode by default; the button shows the current mode's icon and switches to the other.
  let mode = readMode();
  const modeButton = document.createElement('button');
  modeButton.type = 'button';
  modeButton.className = 'chat-shelf-btn chat-shelf-mode';
  function syncModeButton() {
    const section = mode === 'section';
    modeButton.innerHTML = icon(section ? 'sections' : 'list', 18);
    modeButton.title = section ? 'Section view — switch to list view' : 'List view — switch to section view';
    modeButton.setAttribute('aria-label', modeButton.title);
    modeButton.setAttribute('aria-pressed', String(section));
  }
  syncModeButton();
  const fresh = document.createElement('button');
  fresh.type = 'button';
  fresh.className = 'chat-shelf-btn';
  fresh.title = 'New session';
  fresh.setAttribute('aria-label', 'New session');
  fresh.innerHTML = icon('plus', 18);
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'chat-shelf-btn';
  close.title = 'Close';
  close.setAttribute('aria-label', 'Close');
  close.innerHTML = icon('chevron', 18);
  head.append(title, modeButton, fresh, close);

  const list = document.createElement('div');
  list.className = 'chat-shelf-list';
  const status = document.createElement('p');
  status.className = 'chat-shelf-status';
  status.textContent = 'Loading sessions…';
  list.append(status);
  shelf.append(head);
  shelf.append(list);
  const shelfSlide = createShelf({
    side: 'right',
    panel: shelf,
    backdrop,
    container,
    swipe: { close: done },
  });
  shelfSlide.open(container);
  trigger?.setAttribute('aria-expanded', 'true');

  const timer = setInterval(() => tickTimes(list), 1000);
  const onKey = (event) => { if (event.key === 'Escape') done(); };
  // The agent picker opened by New session and the heading's agent filter, while they are open.
  let agentMenu = null;
  let agentMenuBox = null;
  let filterMenu = null;
  let filterMenuBox = null;
  // Listens for a changed agent roster while the shelf is open; ended by done().
  const rosterEvents = new AbortController();
  // The phone's back press closes the shelf before it leaves the chat.
  let releaseBack = null;
  function done() {
    if (!open) return;
    open = null;
    const back = releaseBack;
    releaseBack = null;
    back?.();
    rosterEvents.abort();
    agentMenu?.close();
    agentMenu = null;
    agentMenuBox = null;
    filterMenu?.close();
    filterMenu = null;
    filterMenuBox = null;
    clearInterval(timer);
    moreObserver.disconnect();
    document.removeEventListener('keydown', onKey);
    trigger?.setAttribute('aria-expanded', 'false');
    shelfSlide.close();
    trigger?.focus();
  }
  open = done;
  if (backAnswered()) releaseBack = pushBackHandler(() => { releaseBack = null; done(); return true; });
  document.addEventListener('keydown', onKey);
  backdrop.addEventListener('click', done);
  close.addEventListener('click', done);

  const showError = (error) => { status.textContent = error.message; list.prepend(status); };

  // Swipe actions: each row swiped left stays open with its buttons, so several rows can be
  // swiped and their buttons pressed in turn; `swipe` is the drag in progress.
  let swipe = null;
  const openWraps = new Set();
  const openSwipeIds = new Set();
  let swipeEndedAt = 0;
  const widthOf = (wrap) => wrap.querySelectorAll('.chat-shelf-swipe-btn').length * ACTION_W;
  const setSwipeX = (wrap, x) => wrap.style.setProperty('--swipe-x', x + 'px');
  const itemOf = (wrap) => sessions.find((entry) => entry.id === wrap.dataset.id);
  const openRow = (wrap) => {
    setSwipeX(wrap, -widthOf(wrap));
    wrap.dataset.swipeRow = 'open';
    for (const button of wrap.querySelectorAll('.chat-shelf-swipe-btn')) button.tabIndex = 0;
  };
  function closeSwipe(wrap) {
    if (!wrap) return;
    wrap.classList.remove('is-dragging', 'is-overswiping', 'is-overswipe-armed');
    wrap.style.removeProperty('--overswipe');
    setSwipeX(wrap, 0);
    wrap.dataset.swipeRow = 'closed';
    for (const button of wrap.querySelectorAll('.chat-shelf-swipe-btn')) button.tabIndex = -1;
    disarmers.get(wrap)?.();
    openWraps.delete(wrap);
    openSwipeIds.delete(wrap.dataset.id);
  }
  function closeAllSwipes() {
    for (const wrap of [...openWraps]) closeSwipe(wrap);
    openWraps.clear();
    openSwipeIds.clear();
  }
  function openSwipe(wrap) {
    openRow(wrap);
    openWraps.add(wrap);
    openSwipeIds.add(wrap.dataset.id);
  }
  // A frame drawn for a row whose swipe was open comes back open.
  function applyOpenSwipe(wrap) {
    if (openSwipeIds.has(wrap.dataset.id)) openRow(wrap);
    return wrap;
  }
  // After a redraw, follows the wraps now in the list and forgets rows no longer drawn.
  function syncOpenWraps() {
    openWraps.clear();
    const present = new Set();
    for (const wrap of list.querySelectorAll('.chat-shelf-swipe')) {
      present.add(wrap.dataset.id);
      if (wrap.dataset.swipeRow === 'open') openWraps.add(wrap);
    }
    for (const id of [...openSwipeIds]) if (!present.has(id)) openSwipeIds.delete(id);
  }
  // Rename: an expanding composer grows over the row from its right edge holding the session's
  // name; its check or Enter saves, Escape or a press outside cancels.
  function startRename(wrap) {
    const item = itemOf(wrap);
    if (!item) return;
    closeSwipe(wrap);
    wrap.classList.add('is-renaming');
    const overlay = document.createElement('div');
    overlay.className = 'chat-shelf-rename';
    let finished = false;
    const finish = (name = '') => {
      if (finished) return;
      finished = true;
      composer.fold();
      overlay.remove();
      wrap.classList.remove('is-renaming');
      if (name && name !== item.title) void mutate(item, 'patch', { title: name }).catch(showError);
    };
    const composer = createExpandingComposer({
      iconHtml: icon('pencil', 18),
      label: 'Rename',
      sendIconHtml: icon('check', 18),
      sendLabel: 'Save name',
      placeholder: 'Session name',
      value: item.title || '',
      multiline: false,
      dismiss: 'any',
      onSubmit: (name) => finish(name),
      onFold: () => finish(),
    });
    overlay.append(composer.element);
    wrap.append(overlay);
    // A forced layout gives the closed square a frame to grow from.
    overlay.getBoundingClientRect();
    composer.open();
  }
  function pinSwipe(wrap) {
    const item = itemOf(wrap);
    if (!item) return;
    closeSwipe(wrap);
    void mutate(item, 'patch', { pinned: !item.pinned }).catch(showError);
  }
  // Section mode: the green check toggles the settled mark; the archive button archives on its
  // confirming second tap, and an archived row's button un-archives at once.
  function settleSwipe(wrap) {
    const item = itemOf(wrap);
    if (!item) return;
    closeSwipe(wrap);
    void mutate(item, 'patch', { settled: !item.settled }).catch(showError);
  }
  // Archive (or un-archive) runs on the swipe button's press, after its confirm when it has one.
  function archiveSwipe(wrap, action = 'archive') {
    const item = itemOf(wrap);
    if (!item) return;
    openSwipeIds.delete(item.id);
    wrap.classList.add('is-archiving');
    void mutate(item, action).catch((error) => {
      wrap.classList.remove('is-archiving');
      closeSwipe(wrap);
      showError(error);
    });
  }
  // The hover stack's mark button: settle, archive (second press confirms) or un-archive.
  function pressMark(item, kind, active) {
    const done = kind === 'settle' ? mutate(item, 'patch', { settled: !active })
      : active ? mutate(item, 'unarchive') : mutate(item, 'archive');
    return done.catch((error) => { showError(error); throw error; });
  }
  list.addEventListener('pointerdown', (event) => {
    if (event.pointerType !== 'touch') return;
    const wrap = event.target.closest('.chat-shelf-swipe');
    if (!wrap || !widthOf(wrap) || wrap.classList.contains('is-renaming') || event.target.closest('.chat-shelf-swipe-actions, .chat-shelf-marks')) return;
    const base = wrap.dataset.swipeRow === 'open' ? -widthOf(wrap) : 0;
    swipe = { wrap, id: event.pointerId, startX: event.clientX, startY: event.clientY, lastX: event.clientX, base, x: base, dir: 0, locked: false, section: wrap.dataset.sectionSwipe === '1', over: 0 };
  }, { passive: true });
  list.addEventListener('pointermove', (event) => {
    if (!swipe || event.pointerId !== swipe.id) return;
    const dx = event.clientX - swipe.startX;
    const dy = event.clientY - swipe.startY;
    if (!swipe.locked) {
      if (Math.max(Math.abs(dx), Math.abs(dy)) < SWIPE_LOCK_PX) return;
      // Up-down is a scroll; a rightward swipe on a closed row is left to close the shelf.
      if (Math.abs(dx) < Math.abs(dy) * 1.2 || (dx > 0 && swipe.base === 0)) { swipe = null; return; }
      swipe.locked = true;
      swipe.wrap.classList.add('is-dragging');
      try { swipe.wrap.setPointerCapture(event.pointerId); } catch { /* the drag still follows */ }
    }
    const width = widthOf(swipe.wrap);
    let x = Math.min(0, swipe.base + dx);
    if (swipe.section) {
      // Section mode: dragging past fully open grows the first button and shrinks the others;
      // releasing past the arm point acts, dragging back restores them.
      const over = Math.max(0, -x - width);
      swipe.over = over;
      const progress = Math.min(1, over / OVER_W);
      swipe.wrap.style.setProperty('--overswipe', progress.toFixed(3));
      swipe.wrap.classList.toggle('is-overswiping', progress > 0);
      swipe.wrap.classList.toggle('is-overswipe-armed', progress >= 1);
      if (x < -width) x = -width - Math.min(over, OVER_W) - Math.max(0, over - OVER_W) * 0.25;
    } else if (x < -width) {
      // Past fully open the buttons stretch a little and resist.
      x = -width + (x + width) * 0.3;
    }
    const step = event.clientX - swipe.lastX;
    if (Math.abs(step) >= 4) { swipe.dir = Math.sign(step); swipe.lastX = event.clientX; }
    swipe.x = x;
    setSwipeX(swipe.wrap, x);
  }, { passive: true });
  const endSwipe = () => {
    if (!swipe) return;
    const { wrap, locked, dir, x, section, over } = swipe;
    swipe = null;
    if (!locked) return;
    wrap.classList.remove('is-dragging');
    swipeEndedAt = Date.now();
    if (section) {
      wrap.classList.remove('is-overswiping', 'is-overswipe-armed');
      wrap.style.removeProperty('--overswipe');
      if (over >= OVER_W) {
        // Releasing past the arm point acts on the first button (settle / un-settle, or rename).
        const first = wrap.querySelector('.chat-shelf-swipe-btn');
        closeSwipe(wrap);
        first?.click();
        return;
      }
    }
    // Settles the way the finger was last moving; holding still keeps the nearer end.
    const opening = dir ? dir < 0 : x < -widthOf(wrap) / 2;
    if (opening) openSwipe(wrap); else closeSwipe(wrap);
  };
  list.addEventListener('pointerup', endSwipe, { passive: true });
  list.addEventListener('pointercancel', endSwipe, { passive: true });

  const choose = (item) => { done(); select(item); };
  list.addEventListener('click', (event) => {
    // The release that ends a swipe is not a tap on the row; the action buttons, the hover mark
    // stack and the rename composer handle their own presses.
    if (Date.now() - swipeEndedAt < 400) return;
    if (event.target.closest('.chat-shelf-swipe-actions, .chat-shelf-marks, .chat-shelf-rename')) return;
    const row = event.target.closest('.chat-shelf-row');
    const wrap = row?.closest('.chat-shelf-swipe');
    // A tap on an open row closes just that row; any other tap while rows show their buttons
    // only puts them away.
    if (wrap && openWraps.has(wrap)) { closeSwipe(wrap); return; }
    if (openWraps.size) { closeAllSwipes(); return; }
    const item = row && sessions.find((entry) => entry.id === row.dataset.id);
    if (!item) return;
    if (isArchived(item)) {
      status.textContent = 'Un-archive this session to open it';
      list.prepend(status);
      return;
    }
    choose(item);
  });
  /** Starts a session for `agent` and closes the shelf; a chosen agent mounts its own surface. */
  const create = async (agent = agentId) => {
    fresh.disabled = true;
    try {
      const item = await request('/sessions', 'POST', { agent_id: agent, client_request_id: crypto.randomUUID(), reuse_draft: true });
      // The shelf closes before the session opens, as choosing a row does, so the opening
      // session finds focus settled and its composer takes it.
      done();
      if (startAgent) await startAgent(agent, item);
      else select(item);
    } catch (error) {
      fresh.disabled = false;
      status.textContent = 'Could not start a session: ' + error.message;
      list.prepend(status);
    }
  };
  // New session lists the agents this account can start a session with.
  const agentRow = (agent) => {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'chat-shelf-agent';
    row.setAttribute('role', 'menuitem');
    row.dataset.agent = agent.id;
    if (agent.id === agentId) row.setAttribute('aria-current', 'true');
    const glyph = document.createElement('span');
    glyph.className = 'chat-shelf-agent-icon';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.append(agentAvatarElement(agent, 16));
    const text = document.createElement('span');
    text.className = 'chat-shelf-agent-text';
    const name = document.createElement('span');
    name.className = 'chat-shelf-agent-name';
    name.textContent = agent.name || agent.id;
    text.append(name);
    if (agent.description) {
      const hint = document.createElement('span');
      hint.className = 'chat-shelf-agent-hint';
      hint.textContent = agent.description;
      text.append(hint);
    }
    row.append(glyph, text);
    row.addEventListener('click', () => { agentMenu?.close(); void create(agent.id); });
    return row;
  };
  const agentNote = (text) => Object.assign(document.createElement('p'), {
    className: 'chat-shelf-agents-note', textContent: text,
  });
  // Draws the picker's rows from the latest roster; a refresh for an open picker keeps its place.
  async function fillAgents(menu, popover, version, focus) {
    let choices;
    try {
      choices = await loadChoices();
    } catch (error) {
      if (agentMenu === popover && version === choicesVersion) menu.replaceChildren(agentNote('Agents unavailable: ' + error.message));
      return;
    }
    if (agentMenu !== popover || version !== choicesVersion) return;
    if (!choices.length) {
      menu.replaceChildren(agentNote('No agents are available to this account.'));
      return;
    }
    const hadFocus = menu.contains(document.activeElement);
    menu.replaceChildren(...choices.map(agentRow));
    if (focus || hadFocus) menu.querySelector('button')?.focus({ preventScroll: true });
  }
  async function openAgents() {
    // A second click on + while the agent picker is open selects the current
    // (pre-highlighted) agent and starts a new session, so two quick taps on +
    // open a session with the same agent.
    if (agentMenu) { agentMenu.close(); agentMenu = null; agentMenuBox = null; void create(agentId); return; }
    const menu = document.createElement('div');
    menu.className = 'chat-shelf-agents';
    menu.append(agentNote('Loading agents…'));
    const popover = openPopover({ anchor: fresh, content: menu, label: 'Agents', role: 'menu', placement: 'below', align: 'end', width: 280, onClose: () => { if (agentMenu === popover) { agentMenu = null; agentMenuBox = null; } } });
    agentMenu = popover;
    agentMenuBox = menu;
    await fillAgents(menu, popover, choicesVersion, true);
  }
  fresh.addEventListener('click', () => { void (agents ? openAgents() : create()); });
  if (agents) fresh.setAttribute('aria-haspopup', 'menu');
  modeButton.addEventListener('click', () => {
    writeMode(mode === 'section' ? 'list' : 'section');
    mode = readMode();
    syncModeButton();
    closeAllSwipes();
    list.scrollTop = 0;
    void load({ kept: false });
  });

  // The heading's agent filter: one row for All agents, then each agent this account can use.
  function filterRow(id, label, agent = null) {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'chat-shelf-agent chat-shelf-filter-option';
    row.setAttribute('role', 'menuitemradio');
    row.setAttribute('aria-checked', String(agentFilter === id));
    if (id !== null) row.dataset.agent = id;
    const glyphEl = document.createElement('span');
    glyphEl.className = 'chat-shelf-agent-icon';
    glyphEl.setAttribute('aria-hidden', 'true');
    if (agent) glyphEl.append(agentAvatarElement(agent, 16));
    else glyphEl.innerHTML = icon('users', 16);
    const text = document.createElement('span');
    text.className = 'chat-shelf-agent-text';
    const name = document.createElement('span');
    name.className = 'chat-shelf-agent-name';
    name.textContent = label;
    text.append(name);
    const check = document.createElement('span');
    check.className = 'chat-shelf-filter-check';
    check.setAttribute('aria-hidden', 'true');
    check.innerHTML = icon('check', 16);
    row.append(glyphEl, text, check);
    row.addEventListener('click', () => {
      agentFilter = id;
      filterMenu?.close();
      syncFilter();
      void load();
    });
    return row;
  }
  /** Marks the heading when a filter is applied, so the narrowed list is never unexplained. */
  function syncFilter() {
    if (!filterButton) return;
    filterButton.classList.toggle('is-filtered', agentFilter !== null);
    const name = agentChoices?.find((agent) => agent.id === agentFilter)?.name;
    filterButton.title = agentFilter === null ? 'Filter sessions by agent' : 'Filter sessions: ' + (name || agentFilter);
  }
  async function fillFilter(menu, popover, version, focus) {
    let choices = agentChoices;
    if (!choices) {
      try {
        choices = await loadChoices();
        agentChoices = choices;
      } catch (error) {
        if (filterMenu === popover && version === choicesVersion) menu.replaceChildren(agentNote('Agents unavailable: ' + error.message));
        return;
      }
    }
    if (filterMenu !== popover || version !== choicesVersion) return;
    const hadFocus = menu.contains(document.activeElement);
    menu.replaceChildren(filterRow(null, 'All agents'),
      ...choices.map((agent) => filterRow(agent.id, agent.name || agent.id, agent)));
    syncFilter();
    if (focus || hadFocus) menu.querySelector('[aria-checked="true"]')?.focus({ preventScroll: true });
  }
  async function openFilter() {
    if (filterMenu) { filterMenu.close(); return; }
    const menu = document.createElement('div');
    menu.className = 'chat-shelf-agents';
    menu.append(agentNote('Loading agents…'));
    const popover = openPopover({ anchor: filterButton, content: menu, label: 'Filter sessions by agent', role: 'menu', placement: 'below', align: 'start', width: 280, onClose: () => { if (filterMenu === popover) { filterMenu = null; filterMenuBox = null; } } });
    filterMenu = popover;
    filterMenuBox = menu;
    await fillFilter(menu, popover, choicesVersion, true);
  }

  // A new or changed agent joins an open shelf's filter and New session picker at once,
  // without a full app reload.
  window.addEventListener('v3:agents-changed', () => {
    if (!supportsFilter) return;
    choicesVersion += 1;
    const version = choicesVersion;
    agentChoices = null;
    choicesPromise = null;
    void loadChoices().then(() => {
      if (version !== choicesVersion) return;
      syncFilter();
      if (agentMenu && agentMenuBox) void fillAgents(agentMenuBox, agentMenu, version);
      if (filterMenu && filterMenuBox) void fillFilter(filterMenuBox, filterMenu, version);
    }).catch((error) => {
      if (version !== choicesVersion) return;
      if (agentMenu && agentMenuBox) agentMenuBox.replaceChildren(agentNote('Agents unavailable: ' + error.message));
      if (filterMenu && filterMenuBox) filterMenuBox.replaceChildren(agentNote('Agents unavailable: ' + error.message));
    });
  }, { signal: rosterEvents.signal });

  let sessions = [];
  // Each listed agent's session menu and swipe buttons: a row follows its own agent.
  let controls = {};
  // Right-click or long-press on a row: the session options, in a popover.
  const mutate = async (item, action, fields = {}) => {
    await mutateSession(request, item, action, fields);
    await reloadShown();
  };
  const rename = (item, row) => {
    const label = row.querySelector('.session-row-title-label');
    if (label) renameInline(label, item, (title) => void mutate(item, 'patch', { title }).catch((error) => { status.textContent = error.message; list.prepend(status); }));
  };
  bindSessionMenu(list, {
    rowSelector: '.chat-shelf-row',
    itemFor: (row) => sessions.find((entry) => entry.id === row.dataset.id),
    orderFor: (item) => controls[item.agent_id]?.menu || null,
    actionsFor: (item, row) => ({
      pin: () => mutate(item, 'patch', { pinned: !item.pinned }),
      rename: () => rename(item, row),
      refresh: () => load(),
      flag: (changes) => mutate(item, 'patch', changes),
      settle: () => mutate(item, 'patch', { settled: !item.settled }),
      archive: () => mutate(item, 'archive'),
      unarchive: () => mutate(item, 'unarchive'),
      // The website chat has no All sessions page to go to.
      ...(request === api ? { leave: async () => { if (await leaveChat(item.id, row)) done(); } } : {}),
    }),
    onError: (error) => { status.textContent = error.message; list.prepend(status); },
  });
  // Paging: `nextOffset` is where the next page starts (null: every session is shown); `generation`
  // moves with each reload, so a page that arrives for an older list is dropped.
  let nextOffset = null;
  let loadingMore = false;
  let generation = 0;
  // The agents by id, for each row's avatar.
  let roster = new Map();
  const setRoster = (agents) => { roster = new Map(agents.map((agent) => [agent.id, agent])); };
  const agentFor = (item) => roster.get(item.agent_id)
    || (item.agent_id === agentId ? agentMeta : null)
    || { name: item.agent_name || item.agent_id || agentId };
  const more = document.createElement('p');
  more.className = 'chat-shelf-status chat-shelf-more';
  more.textContent = 'Loading more…';
  const moreObserver = new IntersectionObserver((entries) => {
    if (entries.some((entry) => entry.isIntersecting)) void loadMore();
  }, { root: list, rootMargin: '0px 0px 300px 0px' });
  // Observing again reports the marker's current position, so a page too short to scroll still
  // loads the next one.
  const watchMore = () => {
    moreObserver.disconnect();
    if (nextOffset === null) { more.remove(); return; }
    list.append(more);
    moreObserver.observe(more);
  };
  const frameFor = (item) => applyOpenSwipe(swipeFrameFor(item, rowFor(item, current, agentFor(item)),
    controls[item.agent_id]?.swipe || DEFAULT_SWIPE,
    { pin: pinSwipe, rename: startRename, archive: archiveSwipe }));
  // Section mode's row: the swipe strip holds Settle/Un-settle, Archive/Un-archive and, on active
  // rows, Rename (settle nearest the row); markable rows carry the hover stack of the same two marks.
  function sectionFrameFor(item) {
    const row = rowFor(item, current, agentFor(item), true);
    const wrap = document.createElement('div');
    wrap.className = 'chat-shelf-swipe';
    wrap.dataset.id = item.id;
    wrap.dataset.swipeRow = 'closed';
    wrap.dataset.sectionSwipe = '1';
    const actions = document.createElement('div');
    actions.className = 'chat-shelf-swipe-actions';
    // Section mode's marks and swipe buttons follow the agent's row controls for this person,
    // like list mode: a control the design leaves out is not drawn.
    const agentControls = controls[item.agent_id];
    const menu = agentControls?.menu || MENU_ACTIONS;
    const swipe = agentControls?.swipe || DEFAULT_SWIPE;
    const allowed = (id) => menu.includes(id) || swipe.includes(id);
    const buttons = [];
    if (item.shared !== true) {
      if (isMainChat(item)) {
        if (allowed('rename')) buttons.push(createButton({ size: 'lg', label: 'Rename', iconHtml: icon('pencil', 18), stacked: true, className: 'chat-shelf-swipe-btn is-rename', onPress: () => startRename(wrap) }));
      } else {
        const settled = item.settled === true;
        const archived = isArchived(item);
        if (allowed('flag')) buttons.push(createButton({ size: 'lg', label: settled ? 'Un-settle' : 'Settle', iconHtml: icon('check', 18), stacked: true, className: 'chat-shelf-swipe-btn is-settle' + (settled ? ' is-active' : ''), onPress: () => settleSwipe(wrap) }));
        if (allowed('archive')) buttons.push(archived
          ? createButton({ size: 'lg', label: 'Un-archive', iconHtml: icon('archive', 18), stacked: true, className: 'chat-shelf-swipe-btn is-archive is-active', onPress: () => archiveSwipe(wrap, 'unarchive') })
          : createButton({ size: 'lg', label: 'Archive', iconHtml: icon('archive', 18), stacked: true, kind: 'danger', confirm: 'Archive?', className: 'chat-shelf-swipe-btn is-archive', onPress: () => archiveSwipe(wrap, 'archive') }));
        if (!archived && allowed('rename')) buttons.push(createButton({ size: 'lg', label: 'Rename', iconHtml: icon('pencil', 18), stacked: true, className: 'chat-shelf-swipe-btn is-rename', onPress: () => startRename(wrap) }));
      }
    }
    for (const button of buttons) {
      actions.append(button.element);
      if (button.element.classList.contains('is-archive')) disarmers.set(wrap, button.disarm);
    }
    for (const button of actions.children) button.tabIndex = -1;
    wrap.style.setProperty('--actions-w', actions.children.length * ACTION_W + 'px');
    wrap.append(actions, row);
    if (canMark(item)) {
      const marks = [];
      if (allowed('flag')) marks.push(markButton('settle', item, (kind, active) => pressMark(item, kind, active)));
      if (allowed('archive')) marks.push(markButton('archive', item, (kind, active) => pressMark(item, kind, active)));
      if (marks.length) {
        const box = document.createElement('div');
        box.className = 'chat-shelf-marks sess-marks';
        box.append(...marks);
        wrap.append(box);
      }
    }
    return applyOpenSwipe(wrap);
  }
  /** Keeps the section headers on screen: open ones stack at the top, closed ones at the bottom. */
  function layoutSectionStick() {
    const heads = [...list.querySelectorAll('.chat-shelf-section-head')];
    layoutStickySections(heads.map((el) => ({ el, key: el.dataset.section, expanded: el.getAttribute('aria-expanded') === 'true' })));
  }
  /** Draws the Main Chats block and the six sections from `sessions`, hiding empty ones. */
  function renderSections() {
    const open = new Set(readOpenSections());
    const { mainChats, sections } = groupSessions(sessions);
    const content = document.createElement('div');
    content.className = 'chat-shelf-sections';
    for (const item of mainChats) content.append(sectionFrameFor(item));
    let bottomStarted = false;
    for (const key of SECTION_KEYS) {
      const rows = sections[key] || [];
      if (!rows.length) continue;
      const expanded = open.has(key);
      const head = document.createElement('button');
      head.type = 'button';
      head.className = 'chat-shelf-section-head' + (!bottomStarted && !['needs_input', 'open'].includes(key) ? ' is-bottom-first' : '');
      if (!['needs_input', 'open'].includes(key)) bottomStarted = true;
      head.dataset.section = key;
      head.setAttribute('aria-expanded', String(expanded));
      head.setAttribute('aria-label', SECTION_LABELS[key] + ', ' + rows.length + ' session' + (rows.length === 1 ? '' : 's'));
      head.innerHTML = '<span class="chat-shelf-section-name">' + SECTION_LABELS[key] + '</span><span class="chat-shelf-section-count">' + rows.length + '</span>';
      head.addEventListener('click', () => {
        const hadFocus = document.activeElement === head;
        toggleOpenSection(key);
        const top = list.scrollTop;
        renderSections();
        list.scrollTop = top;
        if (hadFocus) list.querySelector('.chat-shelf-section-head[data-section="' + key + '"]')?.focus({ preventScroll: true });
      });
      content.append(head);
      if (!expanded) continue;
      const block = document.createElement('div');
      block.className = 'chat-shelf-section-rows';
      block.dataset.section = key;
      for (const item of rows) block.append(sectionFrameFor(item));
      content.append(block);
    }
    const scrolled = list.scrollTop;
    list.replaceChildren(content);
    list.scrollTop = scrolled;
    syncOpenWraps();
    layoutSectionStick();
  }
  /** Replaces the list with `page`, the first page of the current filter (list mode). */
  function showFirstPage(page) {
    setFlagCatalog(page.flags);
    sessions = page.sessions;
    controls = page.controls || {};
    nextOffset = page.next;
    if (!sessions.length) {
      moreObserver.disconnect();
      list.replaceChildren(status);
      syncOpenWraps();
      status.textContent = agentFilter === null ? 'No sessions yet.' : 'No sessions for this agent yet.';
      return;
    }
    const scrolled = list.scrollTop > 0;
    list.replaceChildren(...sessions.map(frameFor));
    syncOpenWraps();
    watchMore();
    if (!scrolled) list.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
  }
  /** Replaces the list with every active and archived session for section mode. */
  function showSectionPage(page) {
    setFlagCatalog(page.flags);
    sessions = page.sessions;
    controls = page.controls || {};
    nextOffset = null;
    moreObserver.disconnect();
    more.remove();
    if (!sessions.length) {
      list.replaceChildren(status);
      syncOpenWraps();
      status.textContent = agentFilter === null ? 'No sessions yet.' : 'No sessions for this agent yet.';
      return;
    }
    renderSections();
  }
  /** Shows the current filter's rows: the kept first page at once in list mode, then a fresh page. */
  function load({ kept = true } = {}) {
    const run = ++generation;
    const filter = agentFilter;
    const section = mode === 'section';
    const cached = !section && kept ? cachedFirstPage(request, filter) : null;
    if (cached) {
      setRoster(agentChoices || lastRoster || []);
      showFirstPage(cached);
    }
    const choices = supportsFilter ? loadChoices().catch(() => []) : Promise.resolve([]);
    const page = section ? sectionPages(request, filter) : refreshFirstPage(request, filter);
    return Promise.all([page, choices]).then(([page, choices]) => {
      if (run !== generation) return;
      setRoster(choices);
      if (section) showSectionPage(page); else showFirstPage(page);
    }).catch((error) => {
      if (run !== generation) return;
      if (cached) showError(error);
      else {
        status.textContent = 'Sessions unavailable: ' + error.message;
        if (section) list.replaceChildren(status);
      }
    });
  }
  /** Appends the next page when the list is scrolled near its end (list mode only). */
  function loadMore() {
    if (mode !== 'list' || nextOffset === null || loadingMore) return Promise.resolve();
    loadingMore = true;
    const run = generation;
    return sessionPage(request, agentFilter, nextOffset).then((page) => {
      if (run !== generation) return;
      const shown = new Set(sessions.map((item) => item.id));
      const added = page.sessions.filter((item) => !shown.has(item.id));
      sessions = sessions.concat(added);
      controls = { ...page.controls, ...controls };
      nextOffset = page.next;
      more.before(...added.map(frameFor));
      watchMore();
    }).catch((error) => { if (run === generation) showError(error); })
      .finally(() => { loadingMore = false; });
  }
  /** After a change, fetches fresh rows: every section in section mode, as many as were shown in list mode. */
  async function reloadShown() {
    if (mode === 'section') { await load({ kept: false }); return; }
    const shown = sessions.length;
    await load({ kept: false });
    while (nextOffset !== null && sessions.length < shown) {
      const before = sessions.length;
      await loadMore();
      if (sessions.length === before) break;
    }
  }
  window.addEventListener('resize', () => { if (mode === 'section') layoutSectionStick(); }, { signal: rosterEvents.signal });
  void load();
}
