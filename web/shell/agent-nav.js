// The sidebar's navigation. Picking an agent swaps the sidebar to that agent: a back row
// (arrow, avatar and name) over the agent's own pages, and opens its landing page. The Administrator
// row does the same with the administrators' pages. The back row returns to the main menu. Opening
// any page of an agent, or an administrator page, follows it there; the chat page leaves the sidebar
// as it is. The swap slides (shell.css, .sidebar-scroll[data-swap]). The pinned pages under it stay.
import { agentBackground, agentLetter } from '../components/agent-avatar/agent-avatar.js';
import { icon } from '../components/icon/icon.js';

// The agent a route belongs to: /agents/<id>/... for an agent in the roster, else ''.
export function agentOfRoute(route, agents) {
  const id = /^\/agents\/([^/?]+)/.exec(route)?.[1];
  if (!id || id === 'new') return '';
  let name = id;
  try { name = decodeURIComponent(id); } catch { /* the raw segment */ }
  return agents.some((agent) => agent.id === name) ? name : '';
}

// Whether a sidebar link is the current page; an agent's link also covers its pages.
export function onRoute(href, route, isAgent) {
  const own = href.startsWith('#') ? href.slice(1) : '';
  // An open conversation belongs to its page's link.
  const page = route.replace(/^(\/notifications|\/admin\/messages)\/.*/, '$1');
  return Boolean(own) && (own === page || (isAgent && route.startsWith(own + '/')));
}

// Stands for the administrators' pages where an agent's id could; no agent id has a slash.
const ADMIN = '/admin';

const drawerOpen = () => document.body.classList.contains('menu-open');

// The page rules until catalog.js exports its own: operator pages for the agent's managers,
// owner pages for its owner and administrators (pages/agent/page.js).
const fallbackAllowed = (me) => (page, agent) =>
  page.owner ? agent?.owned === true || me?.is_admin === true : agent?.canManage === true || !page.operator;
const fallbackLanding = (pages) => pages.find((page) => page.id === 'dashboard') || pages[0];

/**
 * Draws the sidebar in `host` (#sidebar-nav). `agents()` is the roster, `drawApp(host)` appends the
 * main menu, `navItem` builds one link and `goTo(href, { stay })` opens a page; `stay` keeps an open
 * phone drawer open. `adminPages()` is the administrators' list, empty for others; `pins` are the pages kept
 * in `pinsHost`; `onList()` hears that the list on screen changed and its page is open. Returns { draw,
 * follow(route), mark, adminRow, drawerOpened, inList, back }; `adminRow()` builds the main menu's
 * Administrator row, `inList()` says whether an agent's or the administrators' list shows, `back()` leaves it.
 */
export function createAgentNav(host, { agents, me = () => null, adminPages = () => [], pinsHost = null, pins = [], drawApp, navItem, goTo, onList = () => {} }) {
  let shown = '';
  let followed = '';
  let route = '';
  let scrolled = 0;
  let turn = 0;
  let pagesOf = null;
  let landing = null;
  let reading = null;
  const find = (id) => agents().find((agent) => agent.id === id);
  // Whose pages the route is one of: an agent's id, ADMIN or '' (the main menu).
  const ownerOf = (next) => agentOfRoute(next, agents())
    || (adminPages().some((page) => onRoute(page.href, next, true)) ? ADMIN : '');
  const known = (id) => (id === ADMIN ? adminPages().length > 0 : Boolean(find(id)));

  // The agent pages from the catalog, read once (a failed read is tried again next time).
  function read() {
    reading ??= import('../pages/agent/catalog.js').then(async (catalog) => {
      const allowed = catalog.agentPageAllowed || fallbackAllowed(me());
      const pages = (await catalog.loadAgentPages()).filter((page) => page.type === 'agent_configuration');
      pagesOf = (agent) => pages.filter((page) => allowed(page, agent));
      landing = (agent) => (catalog.landingPage || fallbackLanding)(pagesOf(agent));
    });
    reading.catch(() => { reading = null; });
    return reading;
  }

  const address = (agent, page) => `/agents/${encodeURIComponent(agent.id)}${page ? '/' + page.id : ''}`;

  function backRow(name, badge) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'nav-agent-back';
    button.setAttribute('aria-label', name + ': back to the main menu');
    button.title = 'Back to the main menu';
    const label = document.createElement('span');
    label.className = 'nav-label';
    label.textContent = name;
    button.innerHTML = icon('arrow-left', 16);
    if (badge) button.append(badge);
    else button.insertAdjacentHTML('beforeend', icon('shield-check', 16));
    button.append(label);
    return button;
  }

  function avatarOf(agent) {
    const picture = { name: agent.name, avatar_color: agent.avatarColor, avatar_image: agent.avatarImage };
    const avatar = document.createElement('span');
    avatar.className = 'nav-avatar';
    avatar.textContent = agentLetter(picture);
    avatar.setAttribute('aria-hidden', 'true');
    avatar.style.background = agentBackground(picture, '');
    if (agent.avatarColor) avatar.style.color = '#fff';
    return avatar;
  }

  function adminRow() {
    const row = navItem({ iconName: 'shield-check', label: 'Administrator', href: adminPages()[0].href });
    row.dataset.adminRow = '';
    return row;
  }

  function adminRows() {
    const group = document.createElement('div');
    group.className = 'nav-group nav-agent-pages';
    group.append(...adminPages().map(navItem));
    return group;
  }

  function pageRows(agent) {
    const group = document.createElement('div');
    group.className = 'nav-group nav-agent-pages';
    const fill = () => {
      group.replaceChildren(...pagesOf(agent).map((page) =>
        navItem({ iconName: page.icon, label: page.title, href: '#' + address(agent, page) })));
      mark();
    };
    const load = () => read().then(fill, () => {
      const note = document.createElement('div');
      note.className = 'nav-note';
      note.setAttribute('role', 'status');
      note.textContent = 'Couldn’t load this agent’s pages';
      const retry = document.createElement('button');
      retry.type = 'button';
      retry.className = 'nav-retry';
      retry.textContent = 'Retry';
      retry.addEventListener('click', () => { retry.disabled = true; load(); });
      note.append(retry);
      group.replaceChildren(note);
    });
    if (pagesOf) fill(); else load();
    return group;
  }

  function draw() {
    if (shown && !known(shown)) { shown = ''; onList(); }
    const agent = find(shown);
    host.replaceChildren();
    host.setAttribute('aria-label', agent ? agent.name + ' pages' : shown ? 'Administrator pages' : 'Sections');
    if (agent) host.append(backRow(agent.name, avatarOf(agent)), pageRows(agent));
    else if (shown) host.append(backRow('Administrator'), adminRows());
    else drawApp(host);
    mark();
  }

  // The pinned pages, drawn with the menu but not on its swaps.
  function drawPins() {
    pinsHost?.replaceChildren(...pins.map(navItem));
  }

  // Whose pages a row of the main menu opens: an agent's id, ADMIN or '' (it opens one page).
  const rowOf = (item) => (item.dataset.adminRow === '' ? ADMIN : item.closest('.nav-agent-row')?.dataset.agentId || '');

  function mark() {
    const owner = ownerOf(route);
    for (const item of [...host.querySelectorAll('.nav-item'), ...(pinsHost?.children || [])]) {
      const opens = rowOf(item);
      const active = opens ? opens === owner : onRoute(item.dataset.href || '', route, shown === ADMIN && host.contains(item));
      item.classList.toggle('active', active);
      if (active) item.setAttribute('aria-current', 'page');
      else item.removeAttribute('aria-current');
      // The open page is one of this row's: pressing it only swaps the list, so nothing asks about unsaved changes.
      item.toggleAttribute('data-stays', Boolean(opens) && opens === owner);
    }
  }

  // Swap to one agent or ADMIN ('' = the main menu). Focus inside the sidebar moves to the back row, or
  // back to the row that was picked; the main menu keeps its scroll position across the swap.
  function show(id) {
    if (id === shown) return;
    const held = host.contains(document.activeElement);
    const left = shown;
    if (!shown) scrolled = host.scrollTop;
    shown = id;
    host.dataset.swap = id ? 'in' : 'out';
    const now = ++turn;
    setTimeout(() => { if (now === turn) delete host.dataset.swap; }, 300);
    draw();
    host.scrollTop = id ? 0 : scrolled;
    if (held) {
      const target = id
        ? host.querySelector('.nav-agent-back')
        : host.querySelector(left === ADMIN ? '[data-admin-row]' : `.nav-agent-row[data-agent-id="${CSS.escape(left)}"] .nav-item`);
      target?.focus({ preventScroll: true });
    }
    if (!id) onList();
  }

  // Called on every route: an agent's page shows that agent, an administrator page the administrators' list;
  // another page (not the chat) the main menu.
  function follow(next) {
    route = next;
    if (!next.startsWith('/chat')) {
      const owner = ownerOf(next);
      if (owner !== followed) {
        followed = owner;
        show(owner);
      }
    }
    mark();
  }

  // Picking an agent or Administrator shows its pages and opens its landing page, unless one of its pages is open.
  async function open(id) {
    show(id);
    if (ownerOf(route) === id) { onList(); return; }
    if (id !== ADMIN && !landing) await read().catch(() => {});
    if (shown !== id) return;
    const agent = find(id);
    const next = id === ADMIN ? adminPages()[0].href.slice(1) : address(agent, landing?.(agent));
    if (next !== route) await goTo('#' + next, { stay: drawerOpen() });
    onList();
  }

  host.addEventListener('click', (event) => {
    if (event.target.closest('.nav-agent-back')) { show(''); return; }
    const item = event.target.closest('.nav-item');
    if (!item) return;
    const id = rowOf(item);
    if (id && known(id)) void open(id);
    else goTo(item.dataset.href || '');
  });
  pinsHost?.addEventListener('click', (event) => {
    const item = event.target.closest('.nav-item');
    if (item) goTo(item.dataset.href);
  });
  read().catch(() => {});

  return {
    draw() { drawPins(); draw(); },
    follow,
    mark,
    adminRow,
    inList: () => Boolean(shown),
    back: () => show(''),
    // The phone drawer opens on the list of the page on screen, else the main menu.
    drawerOpened() {
      show(known(followed) ? followed : '');
      mark();
    },
  };
}
