// Session shelf: slides in from the right when the header's session title is pressed and lists
// the sessions with the same two-line rows as the old session dropdown
// (web/chat/controls/session-dropdown/row.js). It shows the sessions of the agents ticked
// in its heading's list, the sidebar's starred ones until a tick is changed; the list also shows one
// agent alone and reorders them (shelf-agents.js).
// Choosing a row, or New session, hands the session to `select` and closes the shelf. New session
// first lists the agents this account can start a session with; the chosen agent starts the
// session through `startAgent`. With one usable agent there is no heading list and New session
// starts at once.
// The heading's mode button switches between section mode (session/sections.js: Main Chats above
// six status sections, every section header kept on screen, settle/archive marks on hover and in
// the swipe strip with an overswipe that acts on the first button) and list mode (every active
// session that isn't settled). Only the groups' counts
// and their first rows are read (shelf-pages.js); more rows load as the list is scrolled to them.
// A change shows at once: the row glides to its new place (row-motion.js) while the server saves
// it, and goes back if the save is refused. A long press or right-click on a section's heading
// offers Settle all and Archive all.
// On a touch screen a row swiped left slides aside to show the buttons its agent's design names
// (Pin, Rename and Archive unless changed; at most three fit), which follow the finger in from
// the right edge. Rename opens an expanding composer over the row with the session's name;
// Archive asks for a second tap, as the right-click menu does. Two fingers sideways on a touchpad
// move a row the same way, but never press a button by themselves.

import { api } from '../../shell/api.js';
import { ALL_GROUPS, MOST_ROWS, PAGE_SIZE, keepGroups, keptGroups, narrowGroups, readGroups } from './shelf-pages.js';
import { filterRows, hiddenAgents, newSessionRows, shownLabel, sortAgents } from './shelf-agents.js';
import { watchPlaces } from './row-motion.js';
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
import { changeSection, sectionActions, sectionChange } from './section-changes.js';
import { SECTION_KEYS, SECTION_LABELS, canMark, goToSection, isArchived, isMainChat, keepHeaderInView, layoutStickySections, markButton, readMode, readOpenSections, sessionSection, toggleOpenSection, writeMode } from './sections.js';

// The agent avatar and its Main Chat and live-run treatments come from the session list styles.
const STYLES = ['row.css', 'session-list.css', 'menu.css'].map((name) => `/web/chat/controls/session-dropdown/${name}`)
  .concat('/web/chat/session-avatar/session-avatar.css');

// Width of one swipe action button's slot, in CSS px.
const ACTION_W = 72;
// How far a touch moves before it counts as a swipe or a scroll.
const SWIPE_LOCK_PX = 10;
// How far past fully open a section-mode swipe arms its first button, in CSS px.
const OVER_W = 24;
// A touchpad does not tell when the fingers are lifted: its swipe ends after this pause.
const WHEEL_END_MS = 120;
// How long the shelf waits after a page of rows could not be read before it asks again.
const READ_AGAIN_MS = 3000;
// How often an open agent list reads the agents again.
const ROSTER_MS = 10000;

let open = null;
// Each swipe frame's Archive button disarm, so closing the row also cancels an armed Archive.
const disarmers = new WeakMap();
// The agent roster the shelf last loaded, so rows drawn from a kept page get their avatars at once.
let lastRoster = null;
// The app's sidebar state (web/shell/agent-sidebar.js): the order, stars and ticks the shelf follows.
// Only loaded where the account's agents are listed, never in a website's chat.
let sidebar = null;
let sidebarLoad = null;
const loadSidebar = () => (sidebarLoad ||= import('../../shell/agent-sidebar.js').then((module) => { sidebar = module; }).catch(() => { sidebarLoad = null; }));
const savedAgents = () => sidebar?.agentSidebar() || null;
const agentList = (body) => (Array.isArray(body) ? body : body.agents || [])
  .filter((agent) => agent && typeof agent.id === 'string');
/** The groups drawn first in one view. */
const drawnGroups = (mode) => (mode === 'section' ? ['main', ...readOpenSections()] : ['list']);

/** Fetches ahead what the shelf opens on: its styles, the agents and the first rows. */
export async function prefetchShelf({ agentId, request = api, agents = null, profile }) {
  addShelfStyles();
  if (agents) {
    await loadSidebar();
    // Only a list just read: an older one would take a new agent out of the sidebar again.
    if (!lastRoster) { lastRoster = agentList(await agents()); sidebar?.meetAgents(lastRoster); }
  }
  const scope = agents ? { without: hiddenAgents(savedAgents()) } : { agent: agentId };
  if (!keptGroups(request, scope)) keepGroups(request, scope, await readGroups(request, scope, drawnGroups(readMode()), { profile }));
}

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
 * lists the ticked agents' sessions, its heading chooses them, and New session lists
 * the account's agents; `startAgent(agentId, item)` opens the chosen one's session on that agent's
 * surface. Without it (the embed widget), the shelf lists `agentId`'s sessions and a session starts
 * for that agent directly. `container` (the corner chat's window panel) holds the shelf inside that
 * window instead of over the whole page. `profile` is the layout the rows' menu and swipe buttons follow (the
 * app's desktop or mobile one when left out).
 */
export function openShelf({ agentId, current, select, trigger, request = api, agents = null, startAgent = null, agentMeta = null, container = null, profile }) {
  if (open) return;
  addShelfStyles();
  const supportsFilter = typeof agents === 'function';
  // null lists the ticked agents' sessions; an agent id shows that agent alone. A single-agent
  // host keeps showing only its own sessions.
  let agentFilter = supportsFilter ? null : agentId;
  let agentChoices = null;
  let choicesPromise = null;
  let choicesVersion = 0;
  // The roster supplies every row's stored colour, so it is loaded once for the shelf rather
  // than only when the picker or filter opens.
  function loadChoices() {
    if (agentChoices) return Promise.resolve(agentChoices);
    if (!choicesPromise) {
      const version = choicesVersion;
      choicesPromise = Promise.resolve().then(agents)
        .then(async (body) => {
          const list = agentList(body);
          await loadSidebar();
          if (version !== choicesVersion) return list;
          const same = JSON.stringify(list) === JSON.stringify(lastRoster);
          lastRoster = agentChoices = list;
          setRoster(list);
          // The agent shown alone may be gone.
          if (supportsFilter && agentFilter !== null && !list.some((agent) => agent.id === agentFilter)) agentFilter = null;
          // An agent made or removed since the page loaded joins or leaves the ticks' order.
          sidebar?.meetAgents(list);
          // An unchanged list stays as it is, under a finger dragging in it too.
          if (!same) redrawChoices();
          return list;
        })
        .catch((error) => {
          if (version === choicesVersion) choicesPromise = null;
          throw error;
        });
    }
    return choicesPromise;
  }
  /** Reads the agents again, unless a reading is on its way. */
  function rereadChoices() {
    if (agentChoices) { choicesVersion += 1; agentChoices = null; choicesPromise = null; }
    return loadChoices();
  }
  /** What the agents decide: the heading, an open list and, when other agents are left out now, the rows. */
  function redrawChoices() {
    if (open !== done) return;
    syncHead();
    drawFilter();
    drawPicker();
    if (hidden !== null && hidden !== JSON.stringify(scopeNow())) void load();
  }
  // The agents as the sidebar sorts them, from the roster read last until this one's arrives.
  const sorted = () => sortAgents(agentChoices || lastRoster || [], savedAgents());
  const labelNow = () => shownLabel(sorted(), savedAgents(), agentFilter);
  const severalAgents = () => supportsFilter && sorted().usable.length > 1;
  // Whose sessions are read: one agent's, or everybody's but the unticked agents'.
  const scopeNow = () => (agentFilter === null ? { without: hiddenAgents(savedAgents()) } : { agent: agentFilter });
  const backdrop = document.createElement('div');
  backdrop.className = 'chat-shelf-backdrop';
  const shelf = document.createElement('aside');
  shelf.className = 'chat-shelf';
  shelf.setAttribute('role', 'dialog');
  shelf.setAttribute('aria-label', 'Sessions');

  const head = document.createElement('div');
  head.className = 'chat-shelf-head';
  const title = document.createElement('h2');
  title.className = 'chat-shelf-title';
  const filterButton = document.createElement('button');
  filterButton.type = 'button';
  filterButton.className = 'chat-shelf-filter';
  filterButton.title = 'Choose whose sessions show';
  filterButton.setAttribute('aria-haspopup', 'dialog');
  filterButton.setAttribute('aria-expanded', 'false');
  filterButton.innerHTML = '<span class="chat-shelf-filter-label"></span><span class="chat-shelf-filter-icon">' + icon('filter', 16) + '</span>';
  filterButton.addEventListener('click', () => { void openFilter(); });
  /** Names whose sessions show; one usable agent leaves nothing to choose, so the name is plain text. */
  function syncHead() {
    const several = severalAgents();
    const label = labelNow();
    filterButton.querySelector('.chat-shelf-filter-label').textContent = label;
    filterButton.classList.toggle('is-filtered', label !== 'All Visible');
    if (several && !filterButton.isConnected) title.replaceChildren(filterButton);
    else if (!several) title.textContent = 'Sessions';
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
  syncHead();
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
  // Whether Show more is open in either list, kept while the shelf is open.
  const pickerState = { more: false };
  const filterState = { more: false };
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
    clearTimeout(wheelTimer);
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
  // Off the rows and headings, which have menus of their own, a right-click or long press does nothing.
  for (const part of [shelf, backdrop]) {
    part.addEventListener('contextmenu', (event) => { if (!event.target.closest('input, textarea')) event.preventDefault(); });
  }
  close.addEventListener('click', done);

  const showError = (error) => { status.textContent = error.message; list.prepend(status); };

  // Swipe actions: each row swiped left stays open with its buttons, so several rows can be
  // swiped and their buttons pressed in turn; `swipe` is the drag in progress.
  let swipe = null;
  const openWraps = new Set();
  const openSwipeIds = new Set();
  let swipeEndedAt = 0;
  let wheelTimer = 0;
  const widthOf = (wrap) => wrap.querySelectorAll('.chat-shelf-swipe-btn').length * ACTION_W;
  const setSwipeX = (wrap, x) => wrap.style.setProperty('--swipe-x', x + 'px');
  const itemOf = (wrap) => findItem(wrap.dataset.id);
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
      drawPending();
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
    closeSwipe(wrap);
    void mutate(item, action).catch(showError);
  }
  // The hover stack's mark button: settle, archive (second press confirms) or un-archive.
  function pressMark(item, kind, active) {
    const done = kind === 'settle' ? mutate(item, 'patch', { settled: !active })
      : active ? mutate(item, 'unarchive') : mutate(item, 'archive');
    return done.catch((error) => { showError(error); throw error; });
  }
  list.addEventListener('pointerdown', (event) => {
    if (event.pointerType === 'touch') endSwipe();
    // A new press is no longer the release of the last swipe.
    swipeEndedAt = 0;
    if (event.pointerType !== 'touch') return;
    const wrap = event.target.closest('.chat-shelf-swipe');
    if (!wrap || !widthOf(wrap) || wrap.classList.contains('is-renaming') || event.target.closest('.chat-shelf-marks')) return;
    const base = wrap.dataset.swipeRow === 'open' ? -widthOf(wrap) : 0;
    swipe = { wrap, id: event.pointerId, startX: event.clientX, startY: event.clientY, lastX: event.clientX, base, x: base, dir: 0, locked: false, section: wrap.dataset.sectionSwipe === '1', over: 0 };
  }, { passive: true });
  list.addEventListener('pointermove', (event) => {
    if (!swipe || event.pointerId !== swipe.id) return;
    const dx = event.clientX - swipe.startX;
    const dy = event.clientY - swipe.startY;
    if (!swipe.locked) {
      if (Math.max(Math.abs(dx), Math.abs(dy)) < SWIPE_LOCK_PX) return;
      // Steeper than 45 degrees is a scroll; a rightward swipe on a closed row is left to close the shelf.
      if (Math.abs(dx) < Math.abs(dy) || (dx > 0 && swipe.base === 0)) { swipe = null; return; }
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
    const { wrap, locked, dir, x, section, over, wheel } = swipe;
    clearTimeout(wheelTimer);
    swipe = null;
    if (!locked) return;
    wrap.classList.remove('is-dragging');
    if (!wheel) swipeEndedAt = Date.now();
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
    // Past the buttons it springs back to them. Short of them it settles the way the finger was last
    // moving; holding still keeps the nearer end.
    const opening = x <= -widthOf(wrap) || (dir ? dir < 0 : x < -widthOf(wrap) / 2);
    if (opening) openSwipe(wrap); else closeSwipe(wrap);
    drawPending();
  };
  list.addEventListener('pointerup', endSwipe, { passive: true });
  list.addEventListener('pointercancel', endSwipe, { passive: true });
  // The touchpad's sideways swipe: the row follows the fingers and settles once they rest. It keeps
  // its row until then, whatever the pointer is over. The first SWIPE_LOCK_PX tell whether it is a
  // swipe or, steeper than 45 degrees, a scroll; it stays that until the fingers rest.
  let wheelAxis = '';
  let wheelX = 0;
  let wheelY = 0;
  const endWheel = () => { wheelAxis = ''; wheelX = 0; wheelY = 0; endSwipe(); };
  list.addEventListener('wheel', (event) => {
    if (event.ctrlKey || (swipe && !swipe.wheel)) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? list.clientWidth : 1;
    let dx = -event.deltaX * unit;
    clearTimeout(wheelTimer);
    wheelTimer = setTimeout(endWheel, WHEEL_END_MS);
    // A whole notch of a mouse wheel is a scroll from its first step, left to the browser to animate.
    if (!wheelAxis && !wheelX && !wheelY && Math.abs(event.deltaY * unit) >= SWIPE_LOCK_PX && Math.abs(event.deltaY) >= Math.abs(event.deltaX)) wheelAxis = 'y';
    if (wheelAxis === 'y') return;
    // Also where no row moves: the browser would go back or forward a page.
    event.preventDefault();
    if (!wheelAxis) {
      wheelX += dx;
      wheelY += event.deltaY * unit;
      if (Math.max(Math.abs(wheelX), Math.abs(wheelY)) < SWIPE_LOCK_PX) return;
      wheelAxis = Math.abs(wheelX) > Math.abs(wheelY) ? 'x' : 'y';
      if (wheelAxis === 'y') { list.scrollTop += wheelY; return; }
      dx = wheelX;
    }
    if (!swipe) {
      const wrap = event.target.closest('.chat-shelf-swipe');
      if (!wrap || !widthOf(wrap) || wrap.classList.contains('is-renaming')) return;
      const base = wrap.dataset.swipeRow === 'open' ? -widthOf(wrap) : 0;
      if (dx > 0 && base === 0) return;
      swipe = { wrap, x: base, dir: Math.sign(dx), turned: 0, locked: true, wheel: true };
      wrap.classList.add('is-dragging');
    }
    // A small step back is the fingers' own wobble, not a change of mind.
    swipe.turned = Math.sign(dx) === swipe.dir ? 0 : swipe.turned + dx;
    if (Math.abs(swipe.turned) >= 4) { swipe.dir = Math.sign(dx); swipe.turned = 0; }
    swipe.x = Math.max(-widthOf(swipe.wrap), Math.min(0, swipe.x + dx));
    setSwipeX(swipe.wrap, swipe.x);
  }, { passive: false });

  const choose = (item) => { done(); select(item); };
  // The release that ends a swipe is not a tap on the row or on the button it began on.
  list.addEventListener('click', (event) => {
    if (!event.isTrusted || Date.now() - swipeEndedAt >= 400) return;
    event.preventDefault();
    event.stopPropagation();
  }, { capture: true });
  list.addEventListener('click', (event) => {
    // The action buttons, the hover mark stack, the rename composer and the headings handle their own presses.
    if (event.target.closest('.chat-shelf-section-head, .chat-shelf-swipe-actions, .chat-shelf-marks, .chat-shelf-rename')) return;
    const row = event.target.closest('.chat-shelf-row');
    const wrap = row?.closest('.chat-shelf-swipe');
    // A tap on an open row closes just that row; any other tap while rows show their buttons
    // only puts them away.
    if (wrap && openWraps.has(wrap)) { closeSwipe(wrap); return; }
    if (openWraps.size) { closeAllSwipes(); return; }
    const item = row && findItem(row.dataset.id);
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
  const agentNote = (text) => Object.assign(document.createElement('p'), {
    className: 'chat-shelf-agents-note', textContent: text,
  });
  // Redraws a list in place; the focused control keeps its focus.
  function fill(menu, rows) {
    const focused = menu.contains(document.activeElement) ? document.activeElement : null;
    const line = focused?.closest('[data-agent-row]')?.dataset.agentRow;
    const part = ['is-handle', 'is-tick', 'chat-shelf-agent'].find((name) => focused?.classList.contains(name));
    const more = focused?.classList.contains('chat-shelf-agents-more');
    menu.replaceChildren(...rows);
    if (!focused) return;
    const same = more ? menu.querySelector('.chat-shelf-agents-more')
      : line && menu.querySelector(`[data-agent-row="${CSS.escape(line)}"] .${part}`);
    (same || menu.querySelector('button'))?.focus({ preventScroll: true });
  }
  const drawPicker = () => {
    if (!agentMenuBox) return;
    const agents = sorted();
    if (!agents.starred.length) pickerState.more = true;
    fill(agentMenuBox, agents.usable.length ? newSessionRows(agents, {
      current: agentId, state: pickerState, redraw: drawPicker,
      onPick: (id) => { agentMenu?.close(); void create(id); },
    }) : [agentNote('No agents are available to this account.')]);
    agentMenu?.place();
  };
  const drawFilter = () => {
    if (!filterMenuBox) return;
    const agents = sorted();
    if (!agents.starred.length) filterState.more = true;
    fill(filterMenuBox, filterRows(agents, {
      chosen: agentFilter, saved: () => savedAgents() || { order: [], starred: [] }, state: filterState, redraw: drawFilter,
      onChange: (change) => {
        // A tick answers for all agents again, not for the one shown alone.
        if (typeof change === 'function') agentFilter = null;
        sidebar?.changeAgentSidebar(change);
      },
      onPick: (id) => {
        // The name of the agent shown alone goes back to the ticked ones.
        agentFilter = id === agentFilter ? null : id;
        filterMenu?.close();
      },
    }));
    filterMenu?.place();
  };
  /** Opens an agent list under `anchor` once the agents are known; resolves to the popover. */
  async function openList(anchor, options, mount, draw) {
    const menu = document.createElement('div');
    menu.className = 'chat-shelf-agents';
    menu.append(agentNote('Loading agents…'));
    menu.addEventListener('contextmenu', (event) => event.preventDefault());
    mount(menu, openPopover({ anchor, content: menu, placement: 'below', width: 280, ...options, onClose: () => { clearInterval(rereading); mount(null, null); } }));
    // An agent made meanwhile, here or anywhere, joins the open list by itself.
    const rereading = setInterval(() => { void rereadChoices().catch(() => {}); }, ROSTER_MS);
    void rereadChoices().catch(() => {});
    if (!agentChoices && !lastRoster) {
      try { await loadChoices(); } catch (error) {
        menu.replaceChildren(agentNote('Agents unavailable: ' + error.message));
        return;
      }
    }
    draw();
    (menu.querySelector('[aria-current="true"]') || menu.querySelector('.chat-shelf-agent'))?.focus({ preventScroll: true });
  }
  async function openAgents() {
    // A second click on + while the agent picker is open selects the current
    // (pre-highlighted) agent and starts a new session, so two quick taps on +
    // open a session with the same agent.
    if (agentMenu) { agentMenu.close(); void create(agentId); return; }
    if (!agentChoices && !lastRoster) await loadChoices().catch(() => {});
    if (open !== done) return;
    const { usable } = sorted();
    if (usable.length === 1) { void create(usable[0].id); return; }
    await openList(fresh, { label: 'Agents', role: 'menu', align: 'end' }, (box, popover) => { agentMenuBox = box; agentMenu = popover; }, drawPicker);
  }
  fresh.addEventListener('click', () => { void (agents ? openAgents() : create()); });
  modeButton.addEventListener('click', () => writeMode(mode === 'section' ? 'list' : 'section'));
  // The other view is drawn at once from the rows already read, from its top.
  window.addEventListener('v3:sessions-mode-changed', (event) => {
    if (event.detail?.mode === mode) return;
    mode = event.detail?.mode === 'list' ? 'list' : 'section';
    syncModeButton();
    closeAllSwipes();
    draw({ top: true });
    if (shownKeys().some((key) => !groups[key]?.rows)) void load();
  }, { signal: rosterEvents.signal });

  async function openFilter() {
    if (filterMenu) { filterMenu.close(); return; }
    await openList(filterButton, { label: 'Agents', align: 'start' }, (box, popover) => {
      filterMenuBox = box;
      filterMenu = popover;
      if (!box) showChoice();
    }, drawFilter);
  }
  // Whose sessions the rows on screen are, as scopeNow() said it; null before the first reading.
  let hidden = null;
  /** The heading's list closed: the heading and the rows take the agent chosen in it. */
  function showChoice() {
    if (open !== done) return;
    syncHead();
    if (hidden !== JSON.stringify(scopeNow())) void load();
  }
  // A tick, or a star or new order made in the sidebar, shows at once.
  window.addEventListener('v3:agent-sidebar-changed', () => {
    if (supportsFilter) redrawChoices();
  }, { signal: rosterEvents.signal });

  // A new or changed agent joins an open shelf's filter and New session picker at once,
  // without a full app reload.
  window.addEventListener('v3:agents-changed', () => {
    if (!supportsFilter) return;
    choicesVersion += 1;
    const version = choicesVersion;
    agentChoices = null;
    choicesPromise = null;
    void loadChoices().catch((error) => {
      if (version !== choicesVersion) return;
      for (const box of [agentMenuBox, filterMenuBox]) box?.replaceChildren(agentNote('Agents unavailable: ' + error.message));
    });
  }, { signal: rosterEvents.signal });

  // What the server said of each group: { count, rows (null until read), next (where more start) }.
  let groups = {};
  // Each listed agent's session menu and swipe buttons: a row follows its own agent.
  let controls = {};
  const isOpen = (key) => readOpenSections().includes(key);
  const leadKey = () => (mode === 'section' ? 'main' : 'list');
  // List mode has no headings; settled and archived sessions are in section mode only.
  const sectionKeys = () => (mode === 'section' ? SECTION_KEYS : []);
  const shownKeys = () => [leadKey(), ...sectionKeys().filter(isOpen)];
  function findItem(id) {
    for (const key of ALL_GROUPS) {
      const found = groups[key]?.rows?.find((entry) => entry.id === id);
      if (found) return found;
    }
    return null;
  }
  // The groups a row counts in: Main Chats or its section, and the list while active and not settled.
  function groupsOf(item) {
    const key = isMainChat(item) && !isArchived(item) ? 'main' : sessionSection(item);
    return key === 'settled' || key === 'archived' ? [key] : [key, 'list'];
  }
  const newer = (a, b) => (b.last_active_at || 0) - (a.last_active_at || 0) || String(a.id).localeCompare(String(b.id));
  const listed = (a, b) => (b.main_chat === true) - (a.main_chat === true) || (b.pinned === true) - (a.pinned === true) || newer(a, b);
  /** Applies `change` to a session and puts its row in the place that gives it. */
  function applyChange(item, change) {
    const from = groupsOf(item);
    const next = { ...item, ...change };
    const to = groupsOf(next);
    for (const key of from) {
      const group = groups[key];
      if (!group) continue;
      group.count = Math.max(0, group.count - 1);
      if (group.rows) group.rows = group.rows.filter((entry) => entry.id !== item.id);
    }
    for (const key of to) {
      const group = (groups[key] ||= { count: 0, rows: [], next: null });
      group.count += 1;
      if (!group.rows) continue;
      const rows = group.rows.concat(next).sort(key === 'main' || key === 'archived' ? newer : listed);
      // Past the last row read, it waits for the page it belongs to.
      if (group.next === null || rows.at(-1) !== next) group.rows = rows;
    }
    return next;
  }
  // Right-click or long-press on a row: the session options, in a popover. The change shows at once
  // and is taken back when the server refuses it.
  const saving = new Map();
  let unsaved = 0;
  const mutate = async (item, action, fields = {}) => {
    const change = action === 'archive' ? { status: 'archived' } : action === 'unarchive' ? { status: 'active' } : fields;
    const back = Object.fromEntries(Object.keys(change).map((key) => [key, item[key]]));
    moveRows(() => applyChange(item, change), { over: item.id });
    generation += 1;
    unsaved += 1;
    const before = saving.get(item.id) || Promise.resolve();
    const run = before.catch(() => {}).then(() => mutateSession(request, findItem(item.id) || item, action, fields)).then((saved) => {
      const revision = (saved?.session || saved)?.metadata_revision;
      if (Number.isInteger(revision)) for (const key of ALL_GROUPS) for (const entry of groups[key]?.rows || []) if (entry.id === item.id) entry.metadata_revision = revision;
    });
    saving.set(item.id, run);
    try { await run; } catch (error) {
      moveRows(() => applyChange(findItem(item.id) || { ...item, ...change }, back), { over: item.id });
      throw error;
    } finally {
      unsaved -= 1;
      if (saving.get(item.id) === run) saving.delete(item.id);
      if (!unsaved && open === done) void load();
    }
  };
  // A section heading's Settle all, Archive all and their opposites, shown before the server is done.
  async function changeGroup(key, action) {
    const change = sectionChange(action);
    const scope = scopeNow();
    moveRows(() => {
      const group = groups[key];
      if (!group) return;
      const unread = group.count - (group.rows?.length || 0);
      const target = action === 'settle' ? 'settled' : action === 'archive' ? 'archived' : null;
      for (const item of [...(group.rows || [])]) if (canMark(item)) applyChange(item, change);
      group.next = null;
      if (!target || unread <= 0) return;
      group.count -= unread;
      groups[target].count += unread;
      // The rows not read yet join it on the next answer.
      groups[target].next ??= groups[target].rows?.length ?? 0;
      if (key !== 'settled') groups.list.count -= unread;
    });
    generation += 1;
    unsaved += 1;
    try { await changeSection(request, action, key, scope); } finally {
      unsaved -= 1;
      if (!unsaved && open === done) await load();
    }
  }
  // None while the groups only stand in for the answer after a tick: their counts are not what would be changed.
  const headingActions = ({ dataset: { section: key } }) => (Object.values(groups).some((group) => group.partial) ? [] : sectionActions(key, groups[key]?.count || 0, (action) => changeGroup(key, action)));
  const rename = (item, row) => {
    const label = row.querySelector('.session-row-title-label');
    if (label) renameInline(label, item, (name) => void mutate(item, 'patch', { title: name }).catch(showError));
  };
  bindSessionMenu(list, {
    rowSelector: '.chat-shelf-row',
    itemFor: (row) => findItem(row.dataset.id),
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
    onError: showError,
  });
  // The app's own chats, the corner chat too; a website's visitors have no whole-section changes.
  if (request === api || supportsFilter) {
    bindSessionMenu(list, {
      rowSelector: '.chat-shelf-section-head', itemFor: () => ({}), actionsFor: () => ({}), leadFor: headingActions, onError: showError,
    });
  }
  // Moves with each reading and each change, so an answer that began before them is dropped.
  let generation = 0;
  // The agents by id, for each row's avatar.
  let roster = new Map();
  const setRoster = (agents) => { roster = new Map(agents.map((agent) => [agent.id, agent])); };
  const agentFor = (item) => roster.get(item.agent_id)
    || (item.agent_id === agentId ? agentMeta : null)
    || { name: item.agent_name || item.agent_id || agentId };
  // A line at the end of a group with more rows; scrolled near, it reads the next page.
  const reading = new Set();
  let moreObserver = new IntersectionObserver(() => {});
  function markerFor(key) {
    const line = document.createElement('p');
    line.className = 'chat-shelf-status chat-shelf-more';
    line.dataset.group = key;
    line.textContent = 'Loading more…';
    return line;
  }
  /** Watches the lines; what the headings stacked at the top cover does not count as in view. */
  function watchMore(covered) {
    moreObserver.disconnect();
    moreObserver = new IntersectionObserver((entries) => {
      for (const entry of entries) if (entry.isIntersecting) void loadMore(entry.target.dataset.group);
    }, { root: list, rootMargin: `-${covered}px 0px 300px 0px` });
    for (const line of list.querySelectorAll('.chat-shelf-more')) moreObserver.observe(line);
  }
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
  /** Keeps every section header on screen, stacked at the top or the bottom. */
  function layoutSectionStick() {
    const heads = [...list.querySelectorAll('.chat-shelf-section-head')];
    watchMore(layoutStickySections(heads) * heads.length);
  }
  const frame = (item) => {
    const wrap = mode === 'section' ? sectionFrameFor(item) : frameFor(item);
    wrap.dataset.place = item.id;
    return wrap;
  };
  /** A group's rows, with the line that reads more of them. */
  function rowsOf(key) {
    const group = groups[key];
    const rows = (group?.rows || []).map(frame);
    if (group && (group.rows === null || group.next !== null)) rows.push(markerFor(key));
    return rows;
  }
  function headFor(key) {
    const { count, partial, next } = groups[key];
    // Not known until the server answers: the rows not read yet may be of agents now left out.
    const unsure = partial && next !== null;
    const head = document.createElement('button');
    head.type = 'button';
    head.className = 'chat-shelf-section-head';
    head.dataset.section = key;
    head.dataset.place = 'section:' + key;
    head.setAttribute('aria-expanded', String(isOpen(key)));
    head.setAttribute('aria-label', SECTION_LABELS[key] + (unsure ? '' : ', ' + count + ' session' + (count === 1 ? '' : 's')));
    head.innerHTML = '<span class="chat-shelf-section-name">' + SECTION_LABELS[key] + '</span><span class="chat-shelf-section-count">' + (unsure ? '…' : count) + '</span>';
    head.addEventListener('click', () => toggleSection(key, head));
    return head;
  }
  function toggleSection(key, head) {
    if (isOpen(key) && goToSection(list, head)) return;
    const hadFocus = document.activeElement === head;
    moveRows(() => toggleOpenSection(key), { opened: isOpen(key) ? null : key, settle: () => {
      const now = list.querySelector('.chat-shelf-section-head[data-section="' + key + '"]');
      if (!now) return;
      keepHeaderInView(list, now, { expanded: isOpen(key) });
      if (hadFocus) now.focus({ preventScroll: true });
    } });
    if (isOpen(key) && !groups[key]?.rows) void loadMore(key);
  }
  /** Changes the rows, redraws, and lets every row glide from its old place to the new one. */
  function moveRows(change, { settle = () => {}, over = null, opened = null } = {}) {
    const play = watchPlaces(list);
    change();
    draw();
    settle();
    play({ over, into: headingOf, opened: opened && 'section:' + opened });
  }
  /** The place key of the heading a session's row belongs under. */
  function headingOf(place) {
    const item = findItem(place);
    const key = item && groupsOf(item).find((group) => sectionKeys().includes(group));
    return key ? 'section:' + key : null;
  }
  let drawn = '';
  let waiting = false;
  // Not under a finger swiping a row, nor while a name is being typed.
  const busy = () => swipe !== null || !!list.querySelector('.is-renaming, .session-row-title-input');
  function drawPending() { if (waiting && !busy()) { waiting = false; draw(); } }
  const lookOf = () => JSON.stringify([mode, shownKeys(), sectionKeys().map((key) => groups[key]?.count), shownKeys().map((key) => [groups[key]?.rows, groups[key]?.next, groups[key]?.partial]), controls]);
  /** Draws Main Chats or the list, then each section with a session, from what was read. */
  function draw({ top = false } = {}) {
    drawn = lookOf();
    const total = [leadKey(), ...sectionKeys()].reduce((sum, key) => sum + (groups[key]?.count || 0), 0);
    if (!total) {
      moreObserver.disconnect();
      list.replaceChildren(status);
      syncOpenWraps();
      status.textContent = !Object.keys(groups).length ? 'Loading sessions…'
        : agentFilter !== null ? 'No sessions for this agent yet.'
          : severalAgents() && labelNow() === 'No Agents' ? 'No agent is ticked. Open the list above to choose whose sessions show.'
            : mode === 'list' && (groups.settled?.count || groups.archived?.count) ? 'No active sessions. Settled and archived ones are in the section view.'
              : 'No sessions yet.';
      return;
    }
    const content = document.createElement('div');
    content.className = 'chat-shelf-sections';
    content.append(...rowsOf(leadKey()));
    let bottomStarted = false;
    for (const key of sectionKeys()) {
      if (!groups[key]?.count) continue;
      const head = headFor(key);
      if (!bottomStarted && !['needs_input', 'open'].includes(key)) {
        head.classList.add('is-bottom-first');
        bottomStarted = true;
      }
      content.append(head);
      if (!isOpen(key)) continue;
      const block = document.createElement('div');
      block.className = 'chat-shelf-section-rows';
      block.dataset.section = key;
      block.append(...rowsOf(key));
      content.append(block);
    }
    const scrolled = top ? 0 : list.scrollTop;
    list.replaceChildren(content);
    list.scrollTop = scrolled;
    syncOpenWraps();
    layoutSectionStick();
  }
  /** Takes over an answer: a group only counted keeps rows read before while its count still fits. */
  function adopt(page) {
    setFlagCatalog(page.flags);
    controls = { ...controls, ...page.controls };
    for (const [key, group] of Object.entries(page.groups)) {
      const old = groups[key];
      // An unchanged count keeps the same object, so a page of it on its way still fits.
      if (group.rows || old?.partial || old?.count !== group.count) groups[key] = group;
    }
  }
  // Agents met in an answer that the roster did not list: read once, then taken as they are
  // (a chat shared by someone else belongs to an agent outside the roster).
  const metAgents = new Set();
  /** Reads the roster when rows name an agent it lacks; true when that changes whose sessions show. */
  async function meetNewAgents(page) {
    if (!supportsFilter) return false;
    const listed = new Set((agentChoices || lastRoster || []).map((agent) => agent.id));
    const fresh = Object.values(page.groups).flatMap((group) => group.rows || []).map((item) => item.agent_id)
      .filter((id) => id && !listed.has(id) && !metAgents.has(id));
    if (!fresh.length) return false;
    for (const id of fresh) metAgents.add(id);
    await rereadChoices().catch(() => {});
    return hidden !== JSON.stringify(scopeNow());
  }
  /**
   * Reads the current choice's sessions: the rows kept from last time show at once, then what is
   * drawn is read, then the other groups' first rows, so opening one or changing the view is instant.
   */
  async function load() {
    const run = ++generation;
    if (supportsFilter && !sidebar) await loadSidebar();
    if (run !== generation) return;
    const scope = scopeNow();
    const changed = hidden !== JSON.stringify(scope);
    hidden = JSON.stringify(scope);
    if (changed) {
      const kept = keptGroups(request, scope);
      // Never read before: what is on screen of these agents stays, and the rest joins it.
      groups = kept ? { ...kept.groups } : narrowGroups(groups, scope);
      controls = kept ? kept.controls : controls;
      if (kept) setFlagCatalog(kept.flags);
      setRoster(agentChoices || lastRoster || []);
      status.textContent = 'Loading sessions…';
      const play = list.querySelector('.chat-shelf-row') ? watchPlaces(list) : null;
      draw({ top: true });
      play?.();
    }
    const read = async (keys) => {
      const most = Math.max(PAGE_SIZE, ...keys.map((key) => groups[key]?.rows?.length || 0));
      const page = await readGroups(request, scope, keys, { limit: Math.min(MOST_ROWS, most), profile });
      if (run !== generation) return false;
      if (await meetNewAgents(page)) { if (run === generation) void load(); return false; }
      if (run !== generation) return false;
      const play = watchPlaces(list);
      adopt(page);
      keepGroups(request, scope, { groups, flags: page.flags, controls });
      if (lookOf() === drawn && list.querySelector('.chat-shelf-row')) return true;
      if (busy()) waiting = true;
      else {
        const empty = !list.querySelector('.chat-shelf-row');
        draw();
        if (!empty) play();
      }
      return true;
    };
    try {
      const first = shownKeys();
      if (await read(first)) await read(ALL_GROUPS.filter((key) => !first.includes(key)));
    } catch (error) {
      if (run !== generation) return;
      if (list.querySelector('.chat-shelf-row')) showError(error);
      else status.textContent = 'Sessions unavailable: ' + error.message;
      // What only stands in for the answer is not left standing.
      if (Object.values(groups).some((group) => group.partial)) setTimeout(() => { if (open === done && run === generation) void load(); }, READ_AGAIN_MS);
    }
  }
  /** Reads a group's next page (its first, when only its count is known) and adds the rows. */
  async function loadMore(key) {
    const group = groups[key];
    if (!group || group.partial || reading.has(key) || (group.rows && group.next === null)) return;
    reading.add(key);
    const run = generation;
    let wait = 0;
    try {
      const page = await readGroups(request, scopeNow(), [key], { offset: group.rows ? group.next : 0, profile });
      const answer = page.groups[key];
      // Dropped when the shelf was read again meanwhile; the line, watched again below, asks anew.
      if (run === generation && groups[key] === group) {
        if (!answer?.rows) throw Error('The sessions could not be read.');
        const first = !group.rows;
        const known = new Set((group.rows || []).map((item) => item.id));
        const added = answer.rows.filter((item) => !known.has(item.id));
        status.remove();
        Object.assign(group, { count: answer.count, rows: (group.rows || []).concat(added), next: answer.next });
        controls = { ...page.controls, ...controls };
        const line = list.querySelector(`.chat-shelf-more[data-group="${key}"]`);
        // The first rows of a section opened before they were read come out of its heading too.
        const play = first && line ? watchPlaces(list) : null;
        line?.before(...added.map(frame));
        if (answer.next === null) line?.remove();
        play?.({ into: headingOf, opened: 'section:' + key });
        if (line) drawn = lookOf();
      }
    } catch (error) {
      if (run === generation) showError(error);
      wait = READ_AGAIN_MS;
    } finally { reading.delete(key); }
    // Watching again reports a line still in view, so a page too short to scroll reads on.
    setTimeout(() => { if (open === done) layoutSectionStick(); }, wait);
  }
  window.addEventListener('resize', () => layoutSectionStick(), { signal: rosterEvents.signal });
  if (supportsFilter) {
    void loadChoices().then(() => { syncHead(); if (!busy() && list.querySelector('.chat-shelf-row')) draw(); }).catch(() => {});
  }
  void load();
}
