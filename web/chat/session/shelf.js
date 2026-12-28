// Session shelf: slides in from the right when the header's session title is pressed and lists
// the active sessions with the same two-line rows as the old session dropdown
// (web/chat/controls/session-dropdown/row.js). The heading is a filter: it starts at All agent
// sessions, and its popover offers All agents and this account's agents (the same `agents`
// loader the sidebar uses) to narrow the list. Choosing a row, or New session, hands the session
// to `select` and closes the shelf. New session first lists the agents this account can start a
// session with; the chosen agent starts the session through `startAgent`.
// On a touch screen a row swiped left slides aside to show the buttons its agent's design names
// (Pin, Rename and Archive unless changed; at most three fit),
// which follow the finger in from the right edge. Rename opens an expanding composer over the
// row with the session's name; Archive asks for a second tap, as the right-click menu does.
// The list shows the first 40 sessions (the last ones fetched at once, then fresh ones) and loads
// the next 40 when it is scrolled near its end (session/shelf-pages.js).

import { api } from '../../shell/api.js';
import { cachedFirstPage, refreshFirstPage, sessionPage } from './shelf-pages.js';
import { createButton } from '../../components/button/button.js';
import { createExpandingComposer } from '../../components/expanding-composer/expanding-composer.js';
import { openPopover } from '../../components/popover/popover.js';
import { bindSessionMenu, mutateSession, renameInline, rowActions } from '../../components/session-menu/session-menu.js';
import { icon } from '../../components/icon/icon.js';
import { createShelf } from '../../components/shelf/shelf.js';
import { backAnswered, pushBackHandler } from '../../shell/history-back.js';
import { agentAvatarElement } from '../../components/agent-avatar/agent-avatar.js';
import { leaveChat } from '../sharing/leave-chat.js';
import { createBlock, fillBlock, isLive, liveRingHTML, setFlagCatalog, tickTimes } from '../controls/session-dropdown/row.js';

// The agent avatar and its Main Chat and live-run treatments come from the session list styles.
const STYLES = ['row.css', 'session-list.css', 'menu.css'].map((name) => `/web/chat/controls/session-dropdown/${name}`)
  .concat('/web/chat/session-avatar/session-avatar.css');

// Width of one swipe action button's slot, in CSS px.
const ACTION_W = 72;
// How far a touch moves before it counts as a swipe or a scroll.
const SWIPE_LOCK_PX = 10;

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

function rowFor(item, current, agent) {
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
  row.append(avatar, fillBlock(createBlock(), item, item.main_chat ? 'Main Chat' : item.title || 'New Session'));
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
  head.append(title, fresh, close);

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

  // Swipe actions: at most one row shows its buttons; `swipe` is the drag in progress.
  let swipe = null;
  let openWrap = null;
  let swipeEndedAt = 0;
  const widthOf = (wrap) => wrap.querySelectorAll('.chat-shelf-swipe-btn').length * ACTION_W;
  const setSwipeX = (wrap, x) => wrap.style.setProperty('--swipe-x', x + 'px');
  const itemOf = (wrap) => sessions.find((entry) => entry.id === wrap.dataset.id);
  function closeSwipe(wrap = openWrap) {
    if (!wrap) return;
    wrap.classList.remove('is-dragging');
    setSwipeX(wrap, 0);
    wrap.dataset.swipeRow = 'closed';
    for (const button of wrap.querySelectorAll('.chat-shelf-swipe-btn')) button.tabIndex = -1;
    disarmers.get(wrap)?.();
    if (openWrap === wrap) openWrap = null;
  }
  function openSwipe(wrap) {
    if (openWrap && openWrap !== wrap) closeSwipe(openWrap);
    setSwipeX(wrap, -widthOf(wrap));
    wrap.dataset.swipeRow = 'open';
    for (const button of wrap.querySelectorAll('.chat-shelf-swipe-btn')) button.tabIndex = 0;
    openWrap = wrap;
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
  // Archive runs on the Archive button's confirming second tap.
  function archiveSwipe(wrap) {
    const item = itemOf(wrap);
    if (!item) return;
    wrap.classList.add('is-archiving');
    void mutate(item, 'archive').catch((error) => {
      wrap.classList.remove('is-archiving');
      closeSwipe(wrap);
      showError(error);
    });
  }
  list.addEventListener('pointerdown', (event) => {
    if (event.pointerType !== 'touch') return;
    const wrap = event.target.closest('.chat-shelf-swipe');
    if (!wrap || !widthOf(wrap) || wrap.classList.contains('is-renaming') || event.target.closest('.chat-shelf-swipe-actions')) return;
    const base = wrap.dataset.swipeRow === 'open' ? -widthOf(wrap) : 0;
    swipe = { wrap, id: event.pointerId, startX: event.clientX, startY: event.clientY, lastX: event.clientX, base, x: base, dir: 0, locked: false };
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
      if (openWrap && openWrap !== swipe.wrap) closeSwipe(openWrap);
      try { swipe.wrap.setPointerCapture(event.pointerId); } catch { /* the drag still follows */ }
    }
    const width = widthOf(swipe.wrap);
    let x = Math.min(0, swipe.base + dx);
    // Past fully open the buttons stretch a little and resist.
    if (x < -width) x = -width + (x + width) * 0.3;
    const step = event.clientX - swipe.lastX;
    if (Math.abs(step) >= 4) { swipe.dir = Math.sign(step); swipe.lastX = event.clientX; }
    swipe.x = x;
    setSwipeX(swipe.wrap, x);
  }, { passive: true });
  const endSwipe = () => {
    if (!swipe) return;
    const { wrap, locked, dir, x } = swipe;
    swipe = null;
    if (!locked) return;
    wrap.classList.remove('is-dragging');
    swipeEndedAt = Date.now();
    // Settles the way the finger was last moving; holding still keeps the nearer end.
    const opening = dir ? dir < 0 : x < -widthOf(wrap) / 2;
    if (opening) openSwipe(wrap); else closeSwipe(wrap);
  };
  list.addEventListener('pointerup', endSwipe, { passive: true });
  list.addEventListener('pointercancel', endSwipe, { passive: true });

  const choose = (item) => { done(); select(item); };
  list.addEventListener('click', (event) => {
    // The release that ends a swipe is not a tap on the row; the action buttons and the rename
    // composer handle their own presses.
    if (Date.now() - swipeEndedAt < 400) return;
    if (event.target.closest('.chat-shelf-swipe-actions, .chat-shelf-rename')) return;
    // A tap anywhere while a row shows its buttons only puts them away.
    if (openWrap) { closeSwipe(openWrap); return; }
    const row = event.target.closest('.chat-shelf-row');
    const item = row && sessions.find((entry) => entry.id === row.dataset.id);
    if (item) choose(item);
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
      archive: () => mutate(item, 'archive'),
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
  const frameFor = (item) => swipeFrameFor(item, rowFor(item, current,
    roster.get(item.agent_id)
      || (item.agent_id === agentId ? agentMeta : null)
      || { name: item.agent_name || item.agent_id || agentId }), controls[item.agent_id]?.swipe || DEFAULT_SWIPE,
    { pin: pinSwipe, rename: startRename, archive: archiveSwipe });
  /** Replaces the list with `page`, the first page of the current filter. */
  function showFirstPage(page) {
    setFlagCatalog(page.flags);
    sessions = page.sessions;
    controls = page.controls || {};
    nextOffset = page.next;
    openWrap = null;
    if (!sessions.length) {
      moreObserver.disconnect();
      list.replaceChildren(status);
      status.textContent = agentFilter === null ? 'No sessions yet.' : 'No sessions for this agent yet.';
      return;
    }
    const scrolled = list.scrollTop > 0;
    list.replaceChildren(...sessions.map(frameFor));
    watchMore();
    if (!scrolled) list.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
  }
  /** Shows the current filter's first page: the kept one at once (unless `kept` is false), then a fresh one. */
  function load({ kept = true } = {}) {
    const run = ++generation;
    const filter = agentFilter;
    const cached = kept ? cachedFirstPage(request, filter) : null;
    if (cached) {
      setRoster(agentChoices || lastRoster || []);
      showFirstPage(cached);
    }
    const choices = supportsFilter ? loadChoices().catch(() => []) : Promise.resolve([]);
    return Promise.all([refreshFirstPage(request, filter), choices]).then(([page, choices]) => {
      if (run !== generation) return;
      setRoster(choices);
      showFirstPage(page);
    }).catch((error) => {
      if (run !== generation) return;
      if (cached) showError(error);
      else status.textContent = 'Sessions unavailable: ' + error.message;
    });
  }
  /** Appends the next page when the list is scrolled near its end. */
  function loadMore() {
    if (nextOffset === null || loadingMore) return Promise.resolve();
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
  /** After a change, fetches fresh rows for as many sessions as were shown. */
  async function reloadShown() {
    const shown = sessions.length;
    await load({ kept: false });
    while (nextOffset !== null && sessions.length < shown) {
      const before = sessions.length;
      await loadMore();
      if (sessions.length === before) break;
    }
  }
  void load();
}
