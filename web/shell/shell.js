// Shell behaviour: theme, sidebar, phone drawer and the hash router.
// Plain modules, no build step. Admin pages are imported only when an
// administrator opens them, so a signed-out visitor never fetches that folder.
//
// The chat column is gone: this release is the frame only. Components are
// ported back one at a time, so nothing mounts into #page-body by itself.

import { brand } from '../shared-assets/brand/brand.js';
import { icon } from '../components/icon/icon.js';
import { reportScriptErrors } from './script-errors.js';
import { loadAgentSidebar, syncAgentSidebar, agentRows, filterButton, wireAgentSidebar } from './agent-sidebar.js';
import { agentBackground, agentColor, agentLetter } from '../components/agent-avatar/agent-avatar.js';
import { installPullToRefresh, wireRefreshButton } from '../components/refresh/refresh.js';
import { answerBack, backSettled, consumeBack, installEscapeClose, pushBackHandler } from './history-back.js';
import { legacyRoute, startHash } from './legacy-url.js';
import { agentRoute, openRoute, readAgentPath, sessionInAddress, shownAddress } from './agent-address.js';
import { takeInvitation, watchJoinLinks } from './join-link.js';
import { installAppPalette } from './app-palette.js';
import { waveColours } from './colour-wave.js';
import { installEnvironment } from './environment.js';
import { installViewport } from './viewport.js';
import { installPress } from '../components/press/press.js';
import { installMotion, unfold } from '../components/motion/motion.js';
import { installSelectLists } from '../components/select-list/select-list.js';
import { installHighlightRelease } from '../components/highlight-release/highlight-release.js';
import { installHoverTips } from '../components/tooltip/tooltip.js';
import { loadSharedStyles } from '../components/appearance/appearance.js';
import { stampedModule } from './version.js';
import { mountAccountPanel } from './account-panel.js';
import { watchSignIn } from './sign-in-again.js';
import { addDrawer } from '../components/drawer-swipe/drawer-swipe.js';
import { createShelf } from '../components/shelf/shelf.js';
import { installLayoutDebug } from './layout-debug.js';
import { paintNotificationCount, startNotificationCount } from './notification-count.js';
import { createAgentNav } from './agent-nav.js';
import { ADMIN_PAGES, PINNED_PAGES } from './nav-pages.js';
import { linkAgentBrowser } from '../pages/agent/browser/agent-link.js';
import { keptAs, nowHere } from '../pages/agent/browser/visitor.js';

// The phone header switch shows a chat bubble on the panel and a back chevron on chat.
const CHAT_ICON =
  '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 11.5a8 8 0 0 1-8.2 8 8.6 8.6 0 0 1-3.5-.7L4 20l1.3-4a8 8 0 0 1-1.3-4.4A8 8 0 0 1 12 3.5a8 8 0 0 1 8 8z"/></svg>';
const BACK_ICON =
  '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M15 6l-6 6 6 6"/></svg>';

const THEME_KEY = 'webagent.web.theme';
const COLLAPSE_KEY = 'webagent.web.sidebar';

let accountPanel = null;

const state = {
  me: null,
  // Whether the page catalog lists the Automations module page (#433): its link shows only then.
  automations: false,
  agents: [],
  route: '',
  // Which view is on stage on a phone: 'content' or 'chat'. A desktop always shows 'content'
  // (the chat page, when routed there, lives in the content body).
  view: '',
  // Counts navigations: a page that finishes loading after a newer one began stays hidden.
  turn: 0,
  pages: new Map(),
  // Moved pages start once and stay mounted (their timers and listeners survive navigation):
  // the key each module was loaded under, and the mount it started in.
  keys: new Map(),
  mounts: new Map(),
};

/* ── Theme: OS default, with a remembered per-browser override ── */
function applyTheme() {
  const saved = localStorage.getItem(THEME_KEY);
  const prefersLight = window.matchMedia('(prefers-color-scheme: light)').matches;
  const light = saved ? saved === 'light' : prefersLight;
  document.body.classList.toggle('light-mode', light);
}

// A theme change while the app is open sweeps across it; one that changes nothing stays still.
function switchTheme(origin = null) {
  const light = document.body.classList.contains('light-mode');
  const saved = savedTheme();
  const next = saved === 'system' ? window.matchMedia('(prefers-color-scheme: light)').matches : saved === 'light';
  if (next !== light) waveColours(applyTheme, origin);
}

// The account section's theme choice: 'light', 'dark', or 'system' (no saved override).
function savedTheme() {
  return localStorage.getItem(THEME_KEY) || 'system';
}

function setTheme(value, origin = null) {
  if (value === 'system') localStorage.removeItem(THEME_KEY);
  else localStorage.setItem(THEME_KEY, value);
  switchTheme(origin);
}

/* The installed app's system-bar colour: the phone paints it past a view card's clipped
   corners (shell.css, phone block), and the browser bar follows <meta name="theme-color">.
   The manifest is the one place it is defined; the stylesheet's --system-bar fallback paints
   until this lands, so nothing flashes. */
async function readSystemBarColour() {
  const link = document.querySelector('link[rel="manifest"]');
  if (!link) return;
  try {
    const response = await fetch(link.getAttribute('href'), { credentials: 'same-origin' });
    if (!response.ok) return;
    const manifest = await response.json();
    const value = typeof manifest?.theme_color === 'string' ? manifest.theme_color.trim() : '';
    if (!value || !CSS.supports('color', value)) return;
    document.documentElement.style.setProperty('--system-bar', value);
    let meta = document.querySelector('meta[name="theme-color"]');
    if (!meta) {
      meta = document.createElement('meta');
      meta.name = 'theme-color';
      document.head.append(meta);
    }
    meta.content = value;
  } catch (error) {
    console.warn('shell: the manifest theme colour is unavailable', error);
  }
}

/* ── Sidebar ── */
function applyCollapse() {
  const collapsed = localStorage.getItem(COLLAPSE_KEY) === 'collapsed';
  document.body.classList.toggle('sidebar-collapsed', collapsed);
  const button = document.getElementById('sidebar-toggle');
  if (!button) return;
  button.setAttribute('aria-expanded', String(!collapsed));
  button.title = collapsed ? 'Expand sidebar' : 'Collapse sidebar';
  button.setAttribute('aria-label', button.title);
}

const CHAT_HIDDEN_KEY = 'webagent.web.chat-column';

function applyChatHidden() {
  let hidden = false;
  try { hidden = localStorage.getItem(CHAT_HIDDEN_KEY) === 'hidden'; } catch { /* default shown */ }
  document.body.classList.toggle('chat-hidden', hidden);
}

function toggleCollapse() {
  const collapsed = !document.body.classList.contains('sidebar-collapsed');
  localStorage.setItem(COLLAPSE_KEY, collapsed ? 'collapsed' : 'expanded');
  applyCollapse();
}

// The phone's back press closes the open sidebar before it leaves the page.
let sidebarBack = null;
// The open drawer's second entry, held while it shows a list under the main menu (syncListBack).
let listBack = null;

// The sidebar and its backdrop belong to the shell; on a phone they move inside the view on
// stage and come back here when the drawer closes.
const drawerSidebar = document.getElementById('sidebar');
const drawerBackdrop = document.getElementById('sidebar-backdrop');
const sidebarHome = {
  panel: { parent: drawerSidebar?.parentNode, next: drawerSidebar?.nextSibling },
  backdrop: { parent: drawerBackdrop?.parentNode, next: drawerBackdrop?.nextSibling },
};
// The shared slide-in shelf the sidebar drawer uses on phones and tablets up to 900 px.
let sidebarShelf = null;

function closeMenu({ immediate = false } = {}) {
  const back = sidebarBack;
  sidebarBack = null;
  // Two entries go one after the other: the browser may merge two steps back into one.
  if (listBack) { dropListBack(); void backSettled().then(back); }
  else back?.();
  document.body.classList.remove('menu-open');
  for (const button of document.querySelectorAll('.sidebar-button')) {
    button.setAttribute('aria-expanded', 'false');
  }
  sidebarShelf?.close({ immediate });
}

/* Opens the drawer inside the card on stage, or moves an already open one to the new card. */
function placeDrawer() {
  if (!window.matchMedia('(max-width: 900px)').matches) return;
  sidebarShelf?.open(drawerFrame());
}

/* The view whose corners the drawers open inside: the chat card the chat view (or, at tablet
   widths, the chat page in the content body) is showing, else the content panel. A Components page
   example is no chat to open in. */
function drawerFrame() {
  const chat = document.querySelector('#chat-view .chat-surface') || document.querySelector('#page-body .chat-surface:not([data-chat-preview] *)');
  if (chat?.getClientRects().length) return chat;
  return document.getElementById('content');
}

/* ── Data ── */
// Saves this browser's time zone on the account while the person has not chosen one by hand
// (the server keeps a manual choice). Guests are skipped: their zone goes with each message.
function syncTimeZone(me) {
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  if (!me?.user_id || me.role === 'guest' || !zone || me.time_zone === zone || me.time_zone_source === 'manual') return;
  void import('./api.js').then(({ api }) => api('/auth/time-zone', 'PUT', { time_zone: zone, source: 'browser' })).catch(() => {});
}

async function loadMe() {
  try {
    const response = await fetch('/api/v3/auth/me', { headers: { accept: 'application/json' } });
    if (!response.ok) return { is_admin: false };
    return await response.json();
  } catch {
    return { is_admin: false };
  }
}

// The roster's agents as the sidebar and the pages use them.
function agentEntries(list) {
  return list.map((agent) => ({
    id: String(agent.id ?? agent.agent_id ?? agent.name),
    name: String(agent.name ?? 'Agent'),
    shortName: String(agent.short_name || ''),
    avatarColor: agentColor(agent.avatar_color),
    avatarImage: agent.avatar_image || '',
    owned: Boolean(agent.owned ?? agent.is_owner),
    // The agent pages show operator pages to managers and owner pages to owners.
    canManage: agent.can_manage === true,
    // Browser Control on for this person: the agent has its Browser page.
    browserControl: agent.browser_control === true,
  }));
}

// The caller's agents from the API. A failed read returns an empty list and sets
// state.agentsFailed, so the sidebar says it could not load them and offers Retry.
async function loadAgents() {
  state.agentsFailed = false;
  try {
    const response = await fetch('/api/v3/models/agents', { headers: { accept: 'application/json' } });
    if (response.ok) {
      const body = await response.json();
      const list = Array.isArray(body) ? body : body.agents || [];
      return agentEntries(list);
    }
  } catch {
    /* reported below */
  }
  state.agentsFailed = true;
  return [];
}

// The Agent Management note shown with no agents: "No agents yet", or a load failure with Retry.
function agentsNote() {
  const note = document.createElement('div');
  note.className = 'nav-note';
  note.setAttribute('role', 'status');
  note.textContent = state.agentsFailed ? "Couldn't load agents" : 'No agents yet';
  if (state.agentsFailed) note.append(retryAgentsButton());
  return note;
}

// Rereads the agents and redraws the sidebar; the button is disabled only while it runs.
function retryAgentsButton() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'nav-retry';
  button.textContent = 'Retry';
  button.addEventListener('click', async () => {
    button.disabled = true;
    try {
      state.agents = await loadAgents();
      await loadAgentSidebar(state.agents, agentColor);
      renderNav();
    } catch (error) {
      console.warn('agents:', error?.message);
    } finally {
      button.disabled = false;
    }
  });
  return button;
}

/* ── Sidebar markup ── */
function navItem({ iconName, label, href, count, avatar, active }) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'nav-item' + (active ? ' active' : '');
  button.dataset.href = href;
  if (avatar) {
    const badge = document.createElement('span');
    badge.className = 'nav-avatar';
    badge.setAttribute('aria-hidden', 'true');
    badge.textContent = agentLetter(avatar);
    badge.style.background = agentBackground(avatar, '');
    if (avatar.avatar_color) badge.style.color = '#fff';
    button.append(badge);
  } else {
    button.insertAdjacentHTML('beforeend', icon(iconName, 16));
  }
  const name = document.createElement('span');
  name.className = 'nav-label';
  name.textContent = label;
  button.append(name);
  if (count) {
    const badge = document.createElement('span');
    badge.className = 'nav-count';
    badge.textContent = count;
    button.append(badge);
  }
  button.title = label;
  return button;
}

const GROUPS_KEY = 'webagent.web.navGroups';

function groupChoices() {
  try { return JSON.parse(localStorage.getItem(GROUPS_KEY) || '{}') || {}; } catch { return {}; }
}

/* A group with `open` set is collapsible: its title is a button that shows or hides the items,
   starting from `open` until the viewer chooses (remembered in this browser). A group holding
   the current page opens. The icon rail shows every item whatever the choice. An item may be a
   prebuilt `node`; `action` is a button at the end of a fixed group's title; `key` names the remembered choice.
   Without a `title` the items stand alone. */
function navGroup(title, items, { open, action, key = title } = {}) {
  const group = document.createElement('div');
  group.className = 'nav-group';
  if (!title) {
    for (const item of items) group.append(item.node || navItem(item));
    return group;
  }
  if (open === undefined) {
    const heading = document.createElement('div');
    heading.className = 'nav-group-title';
    heading.textContent = title;
    group.id = 'nav-group-' + title.toLowerCase().replace(/[^a-z]+/g, '-');
    // The action sits inside the title line, so it centres on the heading text.
    if (action) heading.append(action);
    group.append(heading);
    for (const item of items) group.append(item.node || navItem(item));
    return group;
  }
  const list = document.createElement('div');
  list.className = 'nav-group-items';
  list.id = 'nav-group-' + title.toLowerCase().replace(/[^a-z]+/g, '-');
  for (const item of items) list.append(item.node || navItem(item));
  const heading = document.createElement('button');
  heading.type = 'button';
  heading.className = 'nav-group-title nav-group-toggle';
  heading.setAttribute('aria-controls', list.id);
  heading.innerHTML = `<span class="nav-group-name"></span>${icon('chevron', 12)}`;
  heading.querySelector('.nav-group-name').textContent = title;
  const current = items.some((item) => item.href === '#' + openRoute() || openRoute().startsWith(item.href.slice(1) + '/'));
  const choice = groupChoices()[key];
  const set = (value) => {
    group.classList.toggle('is-closed', !value);
    heading.setAttribute('aria-expanded', String(value));
  };
  set(current || (typeof choice === 'boolean' ? choice : open));
  heading.addEventListener('click', () => {
    const value = group.classList.contains('is-closed');
    set(value);
    unfold(list, value);
    try { localStorage.setItem(GROUPS_KEY, JSON.stringify({ ...groupChoices(), [key]: value })); } catch { /* not remembered */ }
  });
  group.append(heading, list);
  return group;
}

/* The main menu; agent-nav.js swaps it for an agent's own pages, or the administrators', while they are picked. */
function drawApp(host) {
  // The first group has no heading. All sessions always shows, for everyone, even with no sessions yet.
  host.append(navGroup('', [
    ...(state.me?.is_admin ? [{ node: nav.adminRow(), href: '' }] : []),
    { iconName: 'message', label: 'All Sessions', href: '#/sessions' },
    ...(state.automations ? [{ iconName: 'zap', label: 'Automations', href: '#/automations' }] : []),
  ]));

  syncAgentSidebar(state.agents);
  const link = (agent) => navItem({
    avatar: { name: agent.name, avatar_color: agent.avatarColor, avatar_image: agent.avatarImage },
    label: agent.name,
    href: `#/agents/${encodeURIComponent(agent.id)}`,
  });
  const asItem = (node) => ({ node, href: node.querySelector('.nav-item').dataset.href });
  const rows = agentRows(state.agents, link);
  const agentItems = rows.active.map(asItem);
  if (!rows.active.length) agentItems.push({ node: agentsNote(), href: '' });
  agentItems.push(...rows.stopped.map(asItem));
  agentItems.push({ iconName: 'plus', label: 'New Agent', href: '#/agents/new' });
  host.append(navGroup('Agent Management', agentItems, { action: filterButton() }));
  if (rows.archived.length) {
    host.append(navGroup(`Archived (${rows.archived.length})`, rows.archived.map(asItem), { open: false, key: 'Archived agents' }));
  }
}

// A sidebar link opens its page. With the phone sidebar open, the link replaces the sidebar's
// back entry, so one back press then returns to the page the sidebar was opened on. A main page
// needs no ?main= (its address already names it): dropping a stale one makes the chosen page
// the one the phone chat swipes back to. `stay` (an agent picked in the drawer) keeps the drawer
// open on that agent's pages, and its back entry with it.
let keepMenuOpen = false;
let sidebarPick = 0;
async function openFromSidebar(href, { stay = false } = {}) {
  const pick = ++sidebarPick;
  // The page takes the drawer's history entry, so the entry of the list above it goes first. Every
  // press waits for that: a second quick one finds it dropped but its step back still on the way.
  dropListBack();
  await backSettled();
  if (pick !== sidebarPick) return;
  const url = new URL(window.location.href);
  url.hash = href;
  url.searchParams.delete('main');
  keepMenuOpen = stay && Boolean(sidebarBack);
  goTo(url.href, Boolean(sidebarBack), keepMenuOpen ? history.state : null);
}

// While the open drawer shows an agent's or the administrators' pages, the next back press returns
// to the main menu, whatever page was open before.
function dropListBack() {
  const back = listBack;
  listBack = null;
  back?.();
}
function syncListBack() {
  if (!sidebarBack || !nav?.inList()) dropListBack();
  else listBack ||= pushBackHandler(() => { listBack = null; nav.back(); return true; });
}

const sidebarNavHost = document.getElementById('sidebar-nav');
const nav = sidebarNavHost && createAgentNav(sidebarNavHost, {
  agents: () => state.agents,
  me: () => state.me,
  adminPages: () => (state.me?.is_admin ? ADMIN_PAGES : []),
  pinsHost: document.getElementById('sidebar-pins'),
  pins: PINNED_PAGES,
  drawApp,
  navItem,
  goTo: openFromSidebar,
  onList: syncListBack,
});

function renderNav() {
  if (!nav) return;
  nav.draw();
  paintNotificationCount();
  nav.follow(state.route);
}

// A changed agent name or avatar is pushed into the loaded roster and repainted.
window.addEventListener('v3:agent-identity-changed', (event) => {
  const next = event?.detail?.agent;
  if (!next?.id) return;
  state.agents = state.agents.map((agent) => agent.id === next.id
    ? { ...agent, name: next.name || agent.name, shortName: next.short_name || agent.shortName, avatarColor: agentColor(next.avatar_color) || agent.avatarColor, avatarImage: next.avatar_image ?? agent.avatarImage }
    : agent);
  renderNav();
  // Another name gave the agent another short name, which its page's address is made of.
  if (next.short_name && state.route) showAddress();
});

// Rereads the roster and redraws the sidebar; a failed read keeps the roster already shown.
async function refreshAgents() {
  const next = await loadAgents();
  if (state.agentsFailed) return;
  state.agents = next;
  renderNav();
}

// A newly created agent joins the loaded roster at once, so its page opens on the way to it,
// then the roster is read again for the full record.
function addCreatedAgent(created) {
  if (!created?.id) return refreshAgents();
  const id = String(created.id);
  if (!state.agents.some((agent) => agent.id === id)) {
    state.agents = [...state.agents, {
      id, name: String(created.name ?? 'Agent'),
      avatarColor: '', avatarImage: '', owned: true, canManage: true,
    }];
    state.agentsFailed = false;
    renderNav();
  }
  return refreshAgents();
}
window.addEventListener('v3:agents-changed', (event) => {
  void addCreatedAgent(event?.detail?.agent);
});

/* ── Router ── */
// Renamed pages: old addresses open the new one and the address bar shows its new name.
const RENAMED_ROUTES = { '/admin/models': '/admin/model-catalog', '/admin/host-admin': '/admin/builds' };
// The agent an /agent/<name> address was opened with, before or without a roster that lists it.
const linkedNames = new Map();
const agentIdOf = (name) => state.agents.find((agent) => agent.shortName === name)?.id || linkedNames.get(name) || '';
function shortNameOf(id) {
  const listed = state.agents.find((agent) => agent.id === id)?.shortName;
  return listed || [...linkedNames].find(([, one]) => one === id)?.[0] || '';
}
/* A link inside the app is '#/…' and wins; otherwise an /agent/ address names the page (agent-address.js). */
function currentRoute() {
  const path = readAgentPath(window.location.pathname);
  const agent = !window.location.hash.startsWith('#/') && path && agentIdOf(path.name);
  // A computer shows a chat in the column beside the list, a phone on its own page.
  if (agent) return path.page || phoneNow() ? agentRoute(path, agent) : '/sessions';
  const hash = window.location.hash || '#/sessions';
  const route = hash.startsWith('#') ? hash.slice(1) : hash;
  if (!RENAMED_ROUTES[route]) return route;
  history.replaceState(history.state, '', '#' + RENAMED_ROUTES[route]);
  return RENAMED_ROUTES[route];
}

async function resolvePage(route) {
  if (route.startsWith('/agents/new')) return loadPage('../pages/new-agent/page.js', 'new-agent');
  if (route.startsWith('/agents/')) return loadPage('../pages/agent/page.js', 'agent');
  if (route.startsWith('/sessions')) return loadPage('../pages/sessions/page.js', 'sessions');
  if (route.startsWith('/chat')) return loadPage('../pages/chat/page.js', 'chat');
  if (route.startsWith('/wiki')) return loadPage('../pages/wiki/page.js', 'wiki');
  if (route.startsWith('/account')) return loadPage('../pages/account/page.js', 'account');
  if (route.startsWith('/plans')) return loadPage('../pages/plans/page.js', 'plans');
  if (route.startsWith('/notifications')) return loadPage('../pages/notifications/page.js', 'notifications');
  if (route.startsWith('/session-metrics')) return loadPage('../pages/session-metrics/page.js', 'session-metrics');
  // #433: Automations is a module page (abilities/Core/automation/service/page.json), served by the module asset
  // route; the old shell found it in /api/v3/pages/catalog, this one names it (left out by the web port on 11-29).
  if (route.startsWith('/automations')) {
    moduleStyles('/api/v3/modules/automation/assets/page.css');
    return loadPage('/api/v3/modules/automation/assets/page.js', 'automation');
  }
  const admin = route.match(/^\/admin\/([a-z-]+)(?:\/.*)?$/);
  if (admin) {
    const name = admin[1];
    if (!state.me?.is_admin) return missingPage('Administrator pages');
    // Dynamic so the administrator folder is never fetched by other visitors.
    return loadPage(`../admin/pages/${name}/page.js`, name);
  }
  return loadPage('../pages/sessions/page.js', 'sessions');
}

/* A module page's stylesheet, linked once. */
function moduleStyles(href) {
  if (document.querySelector(`link[data-module-css="${href}"]`)) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = stampedModule(href);
  link.dataset.moduleCss = href;
  document.head.append(link);
}

async function loadPage(specifier, key) {
  if (!state.pages.has(key)) {
    const module = await import(stampedModule(specifier));
    state.pages.set(key, module);
    state.keys.set(module, key);
  }
  return state.pages.get(key);
}

/* A page moved from the old ui starts once in its own mount, which is shown again on later visits. */
async function showMounted(body, page, current) {
  const key = state.keys.get(page);
  const host = viewHost(key) || body;
  let mount = state.mounts.get(key);
  if (!mount) {
    mount = document.createElement('div');
    mount.className = 'page-mount';
    mount.dataset.pageMount = key;
    state.mounts.set(key, mount);
    host.append(mount);
    // A ported page's CSS is written for the old app's containers (#tab-builds, #app-models-page):
    // meta.legacyIds rebuilds that chain, outermost first, and the page starts in the innermost.
    let target = mount;
    for (const [index, id] of (page.meta?.legacyIds || []).entries()) {
      if (index === 0) { mount.id = id; continue; }
      const inner = document.createElement('div');
      inner.id = id;
      target.append(inner);
      target = inner;
    }
    try {
      await page.start(target);
    } catch (error) {
      mount.replaceChildren(noteLine(`${page.meta?.title || 'This page'} could not load: ${error.message}`));
      console.error(error);
    }
  } else if (mount.parentElement !== host) {
    // The window crossed the phone breakpoint: the chat page belongs in the other host now.
    // A DOM move keeps the running chat (its listeners and scroll state) intact.
    host.append(mount);
  }
  // A click made while this page was still starting has moved on; leave the mount hidden.
  if (current()) mount.hidden = false;
}

function missingPage(title) {
  return {
    meta: { title, note: 'Not available' },
    render(host) {
      host.append(noteLine('Administrator only.'));
    },
  };
}

function noteLine(text) {
  const note = document.createElement('p');
  note.className = 'card-note';
  note.textContent = text;
  return note;
}

// The phone switch points at the chat page, and back at the panel once there.
function syncChatSwitch() {
  const button = document.getElementById('chat-button');
  if (!button) return;
  const onChat = state.route.startsWith('/chat');
  button.setAttribute('aria-pressed', String(onChat));
  button.setAttribute('aria-label', onChat ? 'Back to the panel' : 'Open chat');
  button.innerHTML = onChat ? BACK_ICON : CHAT_ICON;
}

// The phone chat page keeps the main page it was opened from in the address (?main=), so the
// address holds both views and the chat can swipe back to that page.
// Without one in the address (a link straight to the chat), the last main page shown in this
// tab is used, so a window narrowed from desktop still swipes back to its page.
let lastMainRoute = '';
function savedMainRoute() {
  const main = new URL(window.location.href).searchParams.get('main') || '';
  const usable = (route) => route.startsWith('/') && !route.startsWith('/chat');
  if (usable(main)) return main;
  return usable(lastMainRoute) ? lastMainRoute : '/sessions';
}

/** The address of the chat page (toChat) or of the saved main page, keeping the chat session. */
function phoneViewUrl(toChat) {
  const url = new URL(window.location.href);
  if (toChat) {
    url.searchParams.set('main', currentRoute());
    url.hash = '#/chat';
  } else {
    url.hash = '#' + savedMainRoute();
  }
  return url.href;
}

// Moves to an address inside the app without reloading the document: a changed ?main= would
// make location.assign load the page again, so history is written directly and the usual
// hashchange is raised for the router and every other listener.
function goTo(href, replace = false, entryState = null) {
  const oldURL = window.location.href;
  // The new entry carries no back-claim marker (as location.replace would leave it), so the
  // sidebar closing on the way does not step back over the page just chosen. A drawer that
  // stays open passes its entry's state to keep its claim.
  if (replace) history.replaceState(entryState, '', href);
  else history.pushState(null, '', href);
  window.dispatchEvent(new HashChangeEvent('hashchange', { oldURL, newURL: window.location.href }));
}

/** Leave the chat page for the saved main page without adding another history entry. */
function closeChatPage() {
  history.replaceState(history.state, '', phoneViewUrl(false));
  void renderRoute();
}

/* ── The phone's two views ────────────────────────────────────
   A phone shows one view at a time: the content panel (#content) or the chat (#chat-view).
   The chat page mounts into #chat-view below 800px so the two can slide past each other; the
   slide classes, edges and duration live in shell.css (phone block). A desktop keeps the chat
   page in the content body and never slides. */
const PHONE_VIEW = '(max-width: 800px)';
const viewOf = (route) => (route.startsWith('/chat') ? 'chat' : 'content');
const phoneNow = () => window.matchMedia(PHONE_VIEW).matches;
const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const viewElement = (view) => document.getElementById(view === 'chat' ? 'chat-view' : 'content');

const chatSurface = () => (phoneNow() ? document.querySelector('.chat-page') : document.getElementById('chat-panel'));
/** The agent of the chat on screen. A chat opened without naming one is the app's own agent's. */
function shownChatAgent() {
  const chat = chatSurface()?.dataset;
  return chat?.chatAgent || window.__webagentChatAgent || (chat?.chatMount ? 'shared_default' : '');
}
/** Shows the address of the page and the conversation that are open; adds no history entry. */
function showAddress() {
  const url = new URL(window.location.href);
  // A computer opened by a chat's link keeps the chat's address until another page is chosen.
  if (url.hash.startsWith('#/')) state.chatLink = false;
  const beside = state.chatLink && !phoneNow() && state.route === '/sessions';
  const chatAgent = shownChatAgent();
  if (!beside || shortNameOf(chatAgent)) {
    const next = shownAddress(url.href, { route: beside ? '/chat' : state.route, nameOf: shortNameOf, chatAgent, session: sessionInAddress(url.href) });
    if (next !== url.pathname + url.search + url.hash) history.replaceState(history.state, '', next);
  }
  state.hash = window.location.hash;
  document.body.dataset.route = state.route;
}
// The chat says which conversation it opened (chat/session/address.js).
// A link followed just before is still in the '#/…' part: the page it opens shows the address, and
// rewriting it here would lose the link.
window.addEventListener('v3:chat-address', () => {
  const { hash } = window.location;
  const followed = hash.startsWith('#/') && hash !== state.hash && hash !== '#' + state.route;
  if (state.route && !followed) showAddress();
});

/* The element a page mounts into: the phone's chat view, else the content body. */
function viewHost(key) {
  const chat = document.getElementById('chat-view');
  return key === 'chat' && chat && phoneNow() ? chat : document.getElementById('page-body');
}

/* Shows one view and hides the other at once: first paint, reduced motion, a breakpoint change. */
function applyView(view) {
  const content = document.getElementById('content');
  const chat = document.getElementById('chat-view');
  const shown = phoneNow() ? view : 'content';
  if (content) {
    content.classList.toggle('is-view-away', shown === 'chat');
    content.classList.remove('is-view-left');
    content.inert = shown === 'chat';
  }
  if (chat) {
    chat.hidden = shown !== 'chat';
    chat.classList.toggle('is-view-away', shown !== 'chat');
    chat.classList.remove('is-view-right');
    chat.inert = shown !== 'chat';
  }
  for (const element of [content, chat]) {
    if (!element) continue;
    element.style.removeProperty('transform');
    element.style.removeProperty('opacity');
    element.style.removeProperty('transition');
  }
}

// Each view parks across its own screen edge (shell.css): the content panel left, the chat right.
const parkSide = (view) => (view === 'chat' ? 'is-view-right' : 'is-view-left');

let slideEnd = null;

/* Completes the switch in flight instead of waiting for its transition. */
function finishSlide() {
  const end = slideEnd;
  slideEnd = null;
  end?.();
}

/* Puts the incoming view off its edge before its page is drawn, so the switch has a painted
   position to start from instead of jumping there. */
function prepareSlide(view) {
  const incoming = viewElement(view);
  if (!incoming) return;
  incoming.hidden = false;
  incoming.classList.remove('is-view-away');
  incoming.classList.add(parkSide(view));
  incoming.inert = false;
  // Commit the parked position before the transition is enabled.
  void incoming.offsetWidth;
}

/* Runs the switch once the destination page has drawn: the incoming returns from its edge
   while the outgoing leaves across the other. A swipe may have left both views mid-strip, so
   their inline offsets become the starting point and the transition carries on from there. */
function playSlide(view) {
  const stage = document.querySelector('.shell-body');
  const incoming = viewElement(view);
  const outgoing = viewElement(view === 'chat' ? 'content' : 'chat');
  if (!stage || !incoming || !outgoing) {
    applyView(view);
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    let done = false;
    let timer = 0;
    const settle = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      outgoing.removeEventListener('transitionend', onEnd);
      stage.classList.remove('is-view-sliding');
      incoming.classList.remove('is-view-left', 'is-view-right');
      outgoing.classList.add('is-view-away');
      outgoing.classList.remove('is-view-left', 'is-view-right');
      if (outgoing.id === 'chat-view') outgoing.hidden = true;
      outgoing.inert = true;
      if (slideEnd === settle) slideEnd = null;
      resolve();
    };
    const onEnd = (event) => { if (event.target === outgoing && event.propertyName === 'transform') settle(); };
    outgoing.addEventListener('transitionend', onEnd);
    stage.classList.add('is-view-sliding');
    outgoing.inert = true;
    for (const element of [incoming, outgoing]) {
      element.style.removeProperty('transform');
      element.style.removeProperty('opacity');
      element.style.removeProperty('transition');
    }
    incoming.classList.remove(parkSide(view));
    outgoing.classList.add(parkSide(view === 'chat' ? 'content' : 'chat'));
    // A background tab may never report the transition; the timer ends it regardless.
    timer = setTimeout(settle, 400);
    slideEnd = settle;
  });
}

async function renderRoute() {
  const turn = ++state.turn;
  const current = () => turn === state.turn;
  state.route = currentRoute();
  showAddress();
  if (!state.route.startsWith('/chat')) lastMainRoute = state.route;
  // The view the route asks for, and whether this route change is a phone switch between the
  // two; a desktop always draws the content view (the chat page keeps the content body there).
  const view = phoneNow() ? viewOf(state.route) : 'content';
  const previous = state.view;
  state.view = view;
  const sliding = Boolean(previous) && previous !== view && phoneNow() && !reducedMotion();
  nav?.follow(state.route);
  syncChatSwitch();
  // The chat page fills the panel edge to edge, so the shell drops its body padding there.
  document.body.classList.toggle('chat-route', state.route.startsWith('/chat'));
  const titleHost = document.getElementById('page-title');
  const noteHost = document.getElementById('page-note');
  const body = document.getElementById('page-body');
  if (!body) return;
  // A switch started by an earlier navigation (a slow page, a fast second tap) finishes first.
  finishSlide();
  // Persistent mounts are hidden, not removed; everything else is redrawn per visit. The mount
  // the outgoing view is drawing stays visible for the whole switch: the view's own class hides
  // it, and the next swipe back needs the page drawn behind the chat.
  const leaving = sliding
    ? [...body.children].filter((child) => child.dataset.pageMount && !child.hidden)
    : [];
  for (const child of [...body.children]) {
    if (!child.dataset.pageMount) { child.remove(); continue; }
    if (!leaving.includes(child)) child.hidden = true;
  }
  if (titleHost) titleHost.hidden = false;
  // Navigating closes the phone sidebar now, not once the page has loaded: a sidebar opened
  // while a slow page loads stays open. An agent picked in the drawer keeps it open on its pages.
  if (keepMenuOpen) keepMenuOpen = false;
  else closeMenu();
  if (sliding) prepareSlide(view);
  try {
    const page = await resolvePage(state.route);
    if (!current()) { finishSlide(); return; }
    // The Automations module page exports no meta, so the shell names it (#433).
    const meta = page.meta || (state.route.startsWith('/automations') ? { title: 'Automations', wide: true } : {});
    document.body.classList.toggle('page-full-bleed', meta.fullBleed === true);
    // Every page is one column of --page-max (shell.css); meta `wide: true` lifts that width for the page.
    document.body.classList.toggle('page-wide', meta.wide === true);
    // Every scroller fades at its edges (components/scrollbars); meta `scrollFade: false` turns that
    // off for the page.
    if (meta.scrollFade === false) body.dataset.waFade = 'off'; else delete body.dataset.waFade;
    if (titleHost) titleHost.textContent = meta.title || 'Page';
    if (noteHost) noteHost.textContent = meta.note || '';
    if (typeof page.start === 'function') await showMounted(body, page, current);
    else page.render(body, { route: state.route, me: state.me, agents: state.agents });
    if (!current()) { finishSlide(); return; }
    if (sliding) await playSlide(view);
    else applyView(view);
  } catch (error) {
    if (!current()) { finishSlide(); return; }
    document.body.classList.remove('page-full-bleed', 'page-wide');
    delete body.dataset.waFade;
    if (titleHost) titleHost.textContent = 'Page';
    if (noteHost) noteHost.textContent = '';
    body.append(noteLine('This page could not be loaded.'));
    console.error(error);
    applyView(view);
  }
}

/* ── Boot ── */
/* Code ported from the old UI writes Lucide placeholders (<i data-lucide="bot">) and relied on the old
   shell to draw them; one observer draws any that appear, batched to one pass per frame. */
function drawLucideIcons() {
  if (!window.lucide?.createIcons) return;
  let queued = false;
  const draw = () => { queued = false; window.lucide.createIcons(); };
  new MutationObserver((changes) => {
    if (queued) return;
    const found = changes.some((change) => [...change.addedNodes].some((node) => node.nodeType === 1
      && (node.matches('i[data-lucide]') || node.querySelector('i[data-lucide]'))));
    if (found) { queued = true; requestAnimationFrame(draw); setTimeout(() => queued && draw(), 200); }
  }).observe(document.body, { childList: true, subtree: true });
  draw();
}

// A shared link names the agent by its short name (basil-ember) or by its id. Only a short name is
// looked up; when the server does not know it, or does not answer in time, it is used as it is.
async function linkedAgent(name) {
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(name) || /^agent-[0-9a-f]{32}$/.test(name)) return name;
  try {
    const response = await fetch('/api/v3/agent-names/' + name, { credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(4000) });
    return (response.ok && (await response.json()).id) || name;
  } catch { return name; }
}

async function boot() {
  // An invitation link has its own page, signed in or not, before anything of the app loads; joined
  // or not, the app then starts as usual, on the joined chat.
  const invitation = takeInvitation();
  watchJoinLinks();
  let joined = false;
  if (invitation !== null) {
    applyTheme();
    const { showJoin } = await import('../pages/join/join.js');
    const answer = await showJoin(invitation, { onDrawn: () => window.__boot?.shellReady() });
    joined = Boolean(answer.joined);
    const url = new URL(window.location.href);
    if (joined) {
      url.searchParams.set('session_id', answer.joined.id);
      window.addEventListener('webagent-app-ready', answer.finish, { once: true });
    }
    // The link's page keeps no place in the history.
    history.replaceState(history.state, '', url.pathname + url.search);
  }
  // Signed out, a mailed link or the widget's sign-in popup: that screen instead of the shell.
  const { gate } = await import('./sign-in/sign-in.js');
  if (await gate(linkedAgent)) {
    // Signed out: this browser's saved conversations go, as the old shell's sign-out did.
    void import('../chat/core/conversation-cache.js').then((cache) => cache.clearConversations());
    // The Builds page's kept list for this tab (admin/pages/builds/builds.js keep()).
    try { sessionStorage.removeItem('v3-builds-last-answer'); } catch {}
    window.__boot?.reveal();
    return;
  }
  // An old /app link (or a deep link) becomes this shell's route; its session waits for the chat. The
  // session id stays in the address bar so a reload restores it.
  const legacy = legacyRoute(window.location.href);
  // The page to show (startHash): a phone link with a session opens its chat page, a desktop
  // shows the list beside the chat column for #/chat; the same 800 px line as the column.
  // A signed-out visitor (open registration, sign-in/sign-in.js gate) starts on the same page as a member.
  const signedOut = window.__webagentSignedOut || null;
  // An agent's address (/agent/<name>, agent-address.js) opens its chat, one conversation or a settings page; the
  // server decides who may use it.
  const linked = window.location.hash.startsWith('#/') ? null : readAgentPath(window.location.pathname);
  if (linked) {
    const id = await linkedAgent(linked.name);
    linkedNames.set(linked.name, id);
    if (!linked.page) window.__webagentChatAgent = id;
    if (linked.session) window.__webagentOpenSession = linked.session;
  }
  state.chatLink = linked ? !linked.page : Boolean(legacy?.sessionId && !legacy.hash && !window.location.hash.startsWith('#/'));
  const hash = linked || (state.chatLink && !phoneNow()) ? window.location.hash : startHash({ legacy, hash: window.location.hash, narrow: window.matchMedia('(max-width: 800px)').matches });
  if (legacy) {
    if (legacy.sessionId) window.__webagentOpenSession = legacy.sessionId;
    const url = new URL(window.location.href);
    if (legacy.sessionId) url.searchParams.set('session_id', legacy.sessionId);
    history.replaceState(history.state, '', url.pathname + url.search + hash);
  } else if (hash !== window.location.hash) {
    // A bare /app keeps its default page in the address bar so the route survives a reload.
    history.replaceState(history.state, '', window.location.pathname + window.location.search + hash);
  }
  drawLucideIcons();
  installHighlightRelease();
  void installPress();
  void installMotion();
  installSelectLists();
  installHoverTips();
  // Fetch the style recipes before any surface mounts, so a recipe never lands a frame late.
  void loadSharedStyles();
  applyTheme();
  installAppPalette();
  applyCollapse();
  void readSystemBarColour();

  const media = window.matchMedia('(prefers-color-scheme: light)');
  media.addEventListener?.('change', () => {
    if (!localStorage.getItem(THEME_KEY)) switchTheme();
  });

  // Crossing the phone breakpoint moves the kept chat page between the two view hosts and
  // redraws the route; a resize never plays the view slide.
  window.matchMedia(PHONE_VIEW).addEventListener?.('change', () => {
    finishSlide();
    const mount = state.mounts.get('chat');
    const host = viewHost('chat');
    if (mount && mount.parentElement !== host) host.append(mount);
    state.view = phoneNow() ? viewOf(state.route) : 'content';
    applyView(state.view);
    void renderRoute();
  });

  document.getElementById('sidebar-toggle')?.addEventListener('click', toggleCollapse);

  // A sidebar button asks to open the sidebar; the host owns what that means: on a phone or tablet
  // it opens the shelf, and on a desktop, where the content header shows none (content.css), one
  // placed elsewhere collapses or expands the rail.
  document.addEventListener('shell:sidebar', () => {
    if (window.matchMedia('(min-width: 901px)').matches) { toggleCollapse(); return; }
    if (document.body.classList.contains('menu-open')) { closeMenu(); return; }
    placeDrawer();
    document.body.classList.add('menu-open');
    nav?.drawerOpened();
    document.body.classList.remove('sidebar-collapsed');
    for (const button of document.querySelectorAll('.sidebar-button')) {
      button.setAttribute('aria-expanded', 'true');
    }
    sidebarBack ||= pushBackHandler(() => { sidebarBack = null; closeMenu(); return true; });
    syncListBack();
  });
  const sidebarBackdrop = document.getElementById('sidebar-backdrop');
  sidebarBackdrop?.addEventListener('click', closeMenu);
  // A rotation, a resize or the keyboard keeps the open drawer inside the view's corners.
  const refitDrawer = () => {
    if (!document.body.classList.contains('menu-open')) return;
    if (window.matchMedia('(max-width: 900px)').matches) placeDrawer();
    else closeMenu({ immediate: true });
  };
  window.addEventListener('resize', refitDrawer);
  window.visualViewport?.addEventListener('resize', refitDrawer);
  // The chat card's corners are the shown agent's: a repaint or an agent swap keeps an open
  // drawer on the current ones.
  document.addEventListener('chat:window', (event) => {
    if (event.detail?.action === 'look') refitDrawer();
  });
  // Phone drawer swipes: the sidebar follows the finger in from the left edge and back out;
  // from the right edge the session shelf follows it in on the chat page, and any other page
  // switches to the chat. Not while a dialog is on screen (the chat keeps hidden ones mounted
  // after it closes, so only a visible one counts).
  const noDialog = () => ![...document.querySelectorAll('[role="dialog"]')].some((node) => node.getClientRects().length);
  // The phone's two views are neighbours: a swipe carries both as one strip, so the page
  // arriving is already beside the one leaving rather than being uncovered from empty space.
  const viewWidth = () => document.querySelector('.shell-body')?.getBoundingClientRect().width || window.innerWidth;
  const viewGap = () => {
    const stage = document.querySelector('.shell-body');
    const gap = parseFloat(stage ? getComputedStyle(stage).getPropertyValue('--view-gap') : '');
    return Number.isFinite(gap) ? gap : 20;
  };
  // The pair travels as one strip: the view on stage leaves (shrinking and dimming toward the
  // black backdrop) while the other arrives (growing back to full), `base` being its slot.
  const viewPair = (arriving) => {
    const chat = document.getElementById('chat-view');
    const content = document.getElementById('content');
    if (!chat || !content) return [];
    const span = viewWidth() + viewGap();
    const sign = arriving === 'content' ? 1 : -1;
    const entries = arriving === 'content'
      ? [{ element: chat, base: 0, leaving: true }, { element: content, base: -span, leaving: false }]
      : [{ element: content, base: 0, leaving: true }, { element: chat, base: span, leaving: false }];
    return entries.map(({ element, base, leaving }) => ({
      element,
      base,
      style: ({ at }) => {
        const progress = Math.min(1, at / span);
        const scale = leaving ? 1 - 0.06 * progress : 0.94 + 0.06 * progress;
        const opacity = leaving ? 1 - 0.55 * progress : 0.45 + 0.55 * progress;
        return { transform: `translateX(${sign * at + base}px) scale(${scale.toFixed(4)})`, opacity };
      },
    }));
  };
  // Shows the view behind the moving one for the length of the gesture.
  const revealView = (id) => {
    const element = document.getElementById(id);
    if (!element) return;
    element.hidden = false;
    element.classList.remove('is-view-away');
    element.inert = false;
  };
  let settleToken = 0;
  const beginGesture = (id) => { settleToken += 1; revealView(id); };
  // A cancelled swipe springs the strip back before the view behind it is hidden again.
  const settleGesture = (fired) => {
    if (fired) return;
    const token = ++settleToken;
    setTimeout(() => { if (token === settleToken) applyView(state.view); }, 280);
  };
  sidebarShelf = createShelf({
    side: 'left',
    panel: drawerSidebar,
    backdrop: sidebarBackdrop,
    home: sidebarHome,
    swipe: {
      isOpen: () => document.body.classList.contains('menu-open'),
      open: () => document.dispatchEvent(new CustomEvent('shell:sidebar')),
      close: closeMenu,
      canBack: () => Boolean(nav?.inList()),
      back: () => nav.back(),
      enabled: () => noDialog() && !currentRoute().startsWith('/chat'),
    },
  });
  // On the phone chat page the left edge goes back to the saved main page instead: both views
  // travel as one strip, so the panel arriving is already beside the chat.
  addDrawer({
    side: 'left',
    enabled: () => noDialog() && currentRoute().startsWith('/chat'),
    follow: () => viewPair('content'),
    begin: () => beginGesture('content'),
    trigger: () => document.dispatchEvent(new CustomEvent('shell:chat')),
    settle: settleGesture,
  });
  addDrawer({
    side: 'right',
    enabled: () => noDialog() && currentRoute().startsWith('/chat'),
    open: () => [...document.querySelectorAll('.chat-session-title')].find((button) => button.offsetParent)?.click(),
  });
  addDrawer({
    side: 'right',
    enabled: () => noDialog() && !currentRoute().startsWith('/chat'),
    follow: () => viewPair('chat'),
    begin: () => beginGesture('chat-view'),
    trigger: () => document.dispatchEvent(new CustomEvent('shell:chat')),
    settle: settleGesture,
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      closeMenu();
      accountPanel?.close();
    }
  });

  const sidebarNav = document.getElementById('sidebar-nav');
  if (sidebarNav) {
    wireAgentSidebar(sidebarNav, {
      redraw: renderNav,
      reload: () => loadAgentSidebar(state.agents, agentColor),
      // The session shelf read the roster: agents made or removed elsewhere show here too.
      take: (list) => { state.agents = agentEntries(list); state.agentsFailed = false; renderNav(); },
      // After an agent is renamed, archived, deleted or left, reread the roster and redraw.
      refresh: async () => {
        state.agents = await loadAgents();
        await loadAgentSidebar(state.agents, agentColor);
        renderNav();
      },
    });
  }
  // Sidebar links open through agent-nav.js (openFromSidebar).
  window.addEventListener('hashchange', renderRoute);
  // A back press goes to the surfaces that claim one before anything else: the router
  // never needs it, because a hash pop already arrives as a hashchange.
  // One spare history entry, so the first back press lands on a same-document entry the
  // shell can answer; the press after that leaves the app the way the browser normally does.
  try {
    history.pushState({ ...history.state, webagentBack: true }, '', location.href);
  } catch {
    // Without history the app still runs; back then leaves on the first press.
  }
  // The pointer type drives every size token, so it is settled before anything renders.
  installEnvironment();
  // The layout follows the visual viewport, so the composer stays above the soft keyboard.
  installViewport();
  window.addEventListener('popstate', () => {
    // A sidebar link changes the hash, which also fires popstate: that is a navigation, not a
    // back press, and the hashchange that follows renders it. A back press lands on an entry
    // with the same route (the spare entry and surface entries copy the current URL).
    if (currentRoute() !== state.route) {
      // Between two addresses with the same '#' part the browser raises no hashchange, so it is raised here.
      if (window.location.hash === state.hash) window.dispatchEvent(new HashChangeEvent('hashchange'));
      return;
    }
    if (consumeBack()) return;
    // Back on the chat page has nothing behind it on a fresh load, so it opens the panel.
    if (state.route.startsWith('/chat')) closeChatPage();
  });
  answerBack();
  installEscapeClose();

  // The Manage account page reports a sign-out (password change, own sign-in revoked);
  // reloading drops every mounted page and shows the signed-out shell.
  window.addEventListener('v3-account-signed-out', async (event) => {
    // Notifications stop here first, whatever the sign-out answered (at most 2 seconds).
    await import('../push/device.js').then((push) => push.signedOut()).catch(() => {});
    const cache = await import('../chat/core/conversation-cache.js');
    await cache.clearConversations().catch(() => {});
    try { sessionStorage.removeItem('v3-builds-last-answer'); } catch {}
    // The sign-in form shows why after the reload (for example, too many wrong passwords). Kept only now: a form that
    // opens on this page meanwhile would use it up.
    try { if (event.detail?.message) sessionStorage.setItem('v3-signed-out-message', event.detail.message); } catch {}
    window.location.reload();
  });

  // The content header's chat button asks to show the chat; the host routes it. Beside the
  // chat column (desktop) it hides or shows the column instead, remembered per browser.
  applyChatHidden();
  // Opened by a notification tap (web/push/worker.js): its chat shows beside the page for this
  // visit, without changing the remembered choice; then the marker leaves the address.
  // So does a chat just joined by a link.
  if (joined) document.body.classList.remove('chat-hidden');
  try {
    const url = new URL(window.location.href);
    if (url.searchParams.get('from') === 'push') {
      if (window.matchMedia('(min-width: 801px)').matches) document.body.classList.remove('chat-hidden');
      url.searchParams.delete('from');
      history.replaceState(history.state, '', url.pathname + url.search + url.hash);
    }
  } catch { /* The marker stays in the address; nothing reads it again. */ }
  document.addEventListener('shell:chat', () => {
    if (window.matchMedia('(min-width: 801px)').matches && document.getElementById('chat-panel')?.childElementCount) {
      const hidden = !document.body.classList.contains('chat-hidden');
      try { localStorage.setItem(CHAT_HIDDEN_KEY, hidden ? 'hidden' : 'shown'); } catch { /* not remembered */ }
      applyChatHidden();
      return;
    }
    goTo(phoneViewUrl(!currentRoute().startsWith('/chat')));
  });

  // Everything below the curtain loads at once: each step waiting for the last cost one network
  // round trip apiece. The content header, ui-config and chat-shell config do not depend on the account.
  const contentModule = import('../content/content.js');
  const uiConfigLoad = fetch('/api/v3/auth/ui-config', { credentials: 'same-origin' })
    .then((response) => (response.ok ? response.json() : null))
    .catch(() => null);
  const chatShellConfig = loadChatShellConfig();
  const agentsLoad = signedOut ? null : loadAgents();
  state.me = await loadMe();
  // A read that failed says nothing about who is signed in.
  if (signedOut || state.me.user_id) watchSignIn(signedOut ? null : state.me);
  void reportScriptErrors(signedOut ? null : state.me);
  installLayoutDebug(state.me?.user);
  syncTimeZone(state.me);
  // Notifications on this device (web/push/device.js): kept current for a person, paused for a guest.
  if (!signedOut && state.me?.csrf_token) {
    void import('../push/device.js')
      .then((push) => (state.me.role === 'guest' ? push.pause() : push.start(state.me)))
      .catch((error) => console.warn('push:', error));
  }
  // The Automations link shows only while its module is installed and served (the catalog drops it otherwise).
  if (!signedOut) void fetch('/api/v3/pages/catalog', { credentials: 'same-origin', cache: 'no-store' })
    .then((response) => (response.ok ? response.json() : null))
    .then((catalog) => {
      state.automations = Object.values(catalog || {}).some((pages) => Array.isArray(pages) && pages.some((page) => page.id === 'automation' && page.entry));
      if (state.automations) renderNav();
    }).catch(() => {});
  if (signedOut) {
    // A signed-out visitor has only the onboarding agent until the first send creates the guest account.
    state.agents = [{ id: signedOut.agent, name: brand.name, owned: false, canManage: false }];
  } else {
    state.agents = await agentsLoad;
    await loadAgentSidebar(state.agents, agentColor);
  }
  // The agent's browser on this page (docs/browser-page.md) hears the chats, so it starts before they mount.
  const startBrowser = () => linkAgentBrowser({ userId: keptAs(state.me.user_id, state.me.role === 'guest'), agents: () => state.agents });
  let agentBrowser = !signedOut && state.me?.user_id ? startBrowser() : null;
  /** What a signed-out visitor's chat said before their first message made them a guest: chat → { session, runs }. */
  const heard = new Map();
  if (signedOut) {
    void nowHere('');
    for (const what of ['session', 'runs']) document.addEventListener('chat:' + what, ({ target, detail }) => { if (!agentBrowser) heard.set(target, { ...heard.get(target), [what]: detail[what] }); });
  }
  // The chat column is the same for members and visitors; a visitor's first send signs in as a guest.
  // It mounts while the first page renders; the curtain lifts once both are drawn.
  const chatColumn = chatShellConfig.then(mountChatColumn);
  // The sidebar's account row shows who is signed in and opens the account section.
  const name = signedOut ? 'Guest' : state.me?.display_name || state.me?.user || (state.me?.is_admin ? 'Administrator' : 'Account');
  const nameHost = document.getElementById('account-name');
  if (nameHost) nameHost.textContent = name;
  const roleHost = document.getElementById('account-role');
  if (roleHost) roleHost.textContent = signedOut ? 'Not signed in' : state.me?.user || (state.me?.is_admin ? 'Administrator' : 'Member');
  const avatarHost = document.querySelector('#account-button .account-avatar');
  if (avatarHost) avatarHost.textContent = name.slice(0, 1).toUpperCase();
  const accountHost = document.getElementById('account-panel');
  const accountButton = document.getElementById('account-button');
  if (accountHost && accountButton) {
    accountPanel = mountAccountPanel(accountHost, accountButton, {
      me: state.me,
      signedOut: Boolean(signedOut),
      getTheme: savedTheme,
      setTheme,
      // The icon rail has no room for the section, so opening it widens the rail first.
      beforeOpen: () => {
        if (document.body.classList.contains('sidebar-collapsed') && window.matchMedia('(min-width: 901px)').matches) {
          toggleCollapse();
        }
      },
    });
  }

  // A signed-out visitor starts with the account section open, where signing in is offered.
  if (signedOut) accountPanel?.open({ immediate: true });
  renderNav();
  // A visitor's first send made a guest account: reread the account and agents and redraw the sidebar.
  window.addEventListener('v3-guest-signed-in', async () => {
    state.me = await loadMe();
    state.agents = await loadAgents();
    await loadAgentSidebar(state.agents, agentColor);
    if (roleHost) roleHost.textContent = 'Guest account';
    renderNav();
    startNotificationCount(state.me, () => state.agents);
    if (agentBrowser || !state.me?.user_id) return;
    agentBrowser = startBrowser();
    for (const [chat, { session, runs }] of heard) {
      if (session) agentBrowser.session(chat, session);
      if (runs) agentBrowser.runs(chat, runs);
    }
    heard.clear();
  });

  // The content shell renders its own header: sidebar button left, chat button right.
  const { mountContentHeader } = await contentModule;
  mountContentHeader(document.getElementById('content'));
  // After the header: its bell and chat button carry the numbers.
  if (!signedOut) startNotificationCount(state.me, () => state.agents);

  // The refresh component is the shell's refresh action: the header button runs the
  // hard refresh (administrators only, as in the app) and the pull gesture offers both
  // stages — refresh, then hard refresh.
  const refreshButton = document.getElementById('refresh-button');
  if (refreshButton) {
    refreshButton.hidden = !state.me?.is_admin;
    wireRefreshButton(refreshButton);
  }
  // The pull's start band comes from app-settings ui.pull_to_refresh.start_zone_px.
  const uiConfig = await uiConfigLoad;
  const startZone = uiConfig?.app_ui?.pull_to_refresh?.start_zone_px;
  installPullToRefresh(Number.isFinite(startZone) ? { startZone } : {});

  await renderRoute();
  await chatColumn;
  // On a phone the sign-in form sits in the sidebar drawer, so a signed-out visitor starts
  // with it open. Drawing the first page closes the drawer, so this comes after it. A link to a chat
  // or to Plans (the landing page's pricing) shows that instead, unless the form says why this browser was signed out.
  // Any other page opens the form, also when its address keeps the conversation beside it.
  const pageLink = state.chatLink || /^\/(chat|plans)/.test(state.route);
  if (signedOut && (!pageLink || window.__webagentSignedOutReason) && !window.matchMedia('(min-width: 901px)').matches && !document.body.classList.contains('menu-open')) {
    document.dispatchEvent(new CustomEvent('shell:sidebar'));
  }
  // The first page has drawn: lift the boot curtain (web/boot/boot.js).
  window.__boot?.reveal();
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', boot, { once: true });
} else {
  boot();
}

/* ── Chat shell: configuration, the always-visible desktop column and its divider ──
   The view type is declared by the mount, never inferred from width: this column
   mounts the desktop profile, the chat page mounts the mobile one, a widget would
   mount the widget profile. narrow_follows_mobile lets a profile hand a narrow
   window to the mobile profile. */

/* The server resolves each profile's shell file (common, then the profile) into one flat document,
   so nothing is merged here. The column is drawn before any agent is known, so these are the app's
   own values; chat/chat.js paints the frame again from the active agent's. */
async function loadChatShellConfig() {
  const { loadChatConfig } = await import('../components/chat-config/chat-config.js');
  const [desktop, mobile] = await Promise.all(
    ['desktop', 'mobile'].map((profile) => loadChatConfig('chat-shell.json', { profile })),
  );
  return { desktop, mobile };
}

function chatShellProfile(config, mount) {
  const desktop = { ...(config?.desktop || {}) };
  const mobile = { ...(config?.mobile || {}) };
  // The mount decides the shape, so a missing or unreachable config is never a reason
  // to drop the chat: an absent chat_is falls back to what this mount is.
  if (!desktop.chat_is) desktop.chat_is = 'column';
  if (!mobile.chat_is) mobile.chat_is = 'page';
  if (mount === 'page') return mobile;
  const mobileAt = mobile.breakpoints?.mobile_px ?? 800;
  const narrow = window.matchMedia(`(max-width: ${mobileAt}px)`).matches;
  return narrow && desktop.narrow_follows_mobile === true ? mobile : desktop;
}

/* Reads the column's starting width (width + unit px or %, 45% when unset); zero hides the chat at boot. */
function chatStartWidth(column) {
  const raw = Number(column.width);
  const unit = column.unit === 'px' ? 'px' : '%';
  const width = Number.isFinite(raw) && raw >= 0 ? (unit === '%' ? Math.min(raw, 100) : raw) : 45;
  return { width, unit, css: `${width}${unit}` };
}

/* Writes the active profile's geometry onto the document as CSS variables. */
function applyChatShellProfile(profile) {
  const style = document.documentElement.style;
  const column = profile.column || {};
  const divider = profile.divider || {};
  style.setProperty('--chat-panel-width', chatStartWidth(column).css);
  style.setProperty('--chat-panel-min-width', `${column.min_width_px ?? 250}px`);
  style.setProperty('--chat-divider-hit-width', `${divider.hit_width_px ?? 14}px`);
  style.setProperty('--chat-divider-grip-width', `${divider.grip_width_px ?? 2}px`);
  style.setProperty('--chat-divider-grip-height', `${divider.grip_height_px ?? 36}px`);
  style.setProperty('--chat-divider-grip-height-active', `${divider.grip_height_active_px ?? 56}px`);
  document.body.dataset.chatProfile = profile.chat_is || 'column';
  return profile;
}

/* The column is always visible for now; showing and hiding it is a later decision. */
async function mountChatColumn(config) {
  const host = document.getElementById('chat-panel');
  if (!host) return;
  const profile = applyChatShellProfile(chatShellProfile(config, 'column'));
  if (profile.chat_is !== 'column') return;
  if (chatStartWidth(profile.column || {}).width === 0) {
    host.hidden = true;
    const divider = document.getElementById('chat-divider');
    if (divider) divider.hidden = true;
    return;
  }
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  // The panel frame paints from the same surface block as every other configured element.
  const { paintFrame } = await import('../components/appearance/appearance.js');
  await paintFrame(host, profile);
  const { mountChat } = await import('../chat/chat.js');
  const own = window.__webagentChatAgent || '';
  const agent = state.agents.find((entry) => entry.id === (own || 'shared_default')) || (own ? null : state.agents[0]) || null;
  await mountChat(host, 'desktop', own, null, null,
    agent ? { name: agent.name, avatar_color: agent.avatarColor, avatar_image: agent.avatarImage } : null, narrow);
  wireChatDivider(profile);
}

/* Drag or arrow-key the divider to set the column width, clamped to the config. */function wireChatDivider(profile) {
  const divider = document.getElementById('chat-divider');
  const stage = document.querySelector('.shell-body');
  if (!divider || !stage) return;
  const column = profile.column || {};
  const min = column.min_width_px ?? 250;
  const current = () => Math.round(document.getElementById('chat-panel')?.getBoundingClientRect().width || 0);
  const clamp = (px) => {
    const stageWidth = stage.getBoundingClientRect().width;
    return Math.round(Math.min(Math.max(min, stageWidth - Math.min(320, stageWidth / 2)), Math.max(min, px)));
  };
  const apply = (px) => {
    const width = clamp(px);
    document.documentElement.style.setProperty('--chat-panel-width', `${width}px`);
    divider.setAttribute('aria-valuenow', String(width));
    return width;
  };

  divider.setAttribute('aria-valuemin', String(min));
  // The starting width is clamped once to the stage like a drag, so both panels stay usable.
  const start = chatStartWidth(column);
  apply(start.unit === '%' ? (stage.getBoundingClientRect().width * start.width) / 100 : start.width);

  let dragging = false;
  divider.addEventListener('pointerdown', (event) => {
    dragging = true;
    divider.classList.add('resizing');
    document.body.classList.add('chat-resizing');
    divider.setPointerCapture?.(event.pointerId);
    event.preventDefault();
  });
  divider.addEventListener('pointermove', (event) => {
    if (!dragging) return;
    const box = stage.getBoundingClientRect();
    document.documentElement.style.setProperty('--drag-y', `${Math.round(event.clientY - box.top)}px`);
    apply(box.right - event.clientX);
  });
  const end = (event) => {
    if (!dragging) return;
    dragging = false;
    divider.classList.remove('resizing');
    document.body.classList.remove('chat-resizing');
    if (event?.pointerId !== undefined) divider.releasePointerCapture?.(event.pointerId);
  };
  divider.addEventListener('pointerup', end);
  divider.addEventListener('pointercancel', end);
  divider.addEventListener('lostpointercapture', end);
  divider.addEventListener('keydown', (event) => {
    const step = event.shiftKey ? 50 : 10;
    if (event.key === 'ArrowLeft') apply(current() + step);
    else if (event.key === 'ArrowRight') apply(current() - step);
    else if (event.key === 'Home') apply(min);
    else if (event.key === 'End') apply(stage.getBoundingClientRect().width);
    else return;
    event.preventDefault();
  });
}
