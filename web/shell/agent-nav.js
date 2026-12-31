// The sidebar's agent navigation. Picking an agent swaps the sidebar to that agent: a back row
// (arrow, avatar and name) over the agent's own pages, and opens its landing page. The back row
// returns to the main menu. Opening any page of an agent follows it there; the chat page leaves
// the sidebar as it is. The swap slides (shell.css, .sidebar-scroll[data-swap]).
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

const drawerOpen = () => document.body.classList.contains('menu-open');

// The page rules until catalog.js exports its own: operator pages for the agent's managers,
// owner pages for its owner and administrators (pages/agent/page.js).
const fallbackAllowed = (me) => (page, agent) =>
  page.owner ? agent?.owned === true || me?.is_admin === true : agent?.canManage === true || !page.operator;
const fallbackLanding = (pages) => pages.find((page) => page.id === 'dashboard') || pages[0];

/**
 * Draws the sidebar in `host` (#sidebar-nav). `agents()` is the roster, `drawApp(host)` appends the
 * main menu, `navItem` builds one link and `goTo(href, { stay })` opens a page; `stay` keeps an open
 * phone drawer open. Returns { draw, follow(route), mark, drawerOpened }.
 */
export function createAgentNav(host, { agents, me = () => null, drawApp, navItem, goTo }) {
  let shown = '';
  let followed = '';
  let route = '';
  let scrolled = 0;
  let turn = 0;
  let pagesOf = null;
  let landing = null;
  let reading = null;
  const find = (id) => agents().find((agent) => agent.id === id);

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

  function backRow(agent) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'nav-agent-back';
    button.setAttribute('aria-label', agent.name + ': back to the main menu');
    button.title = 'Back to the main menu';
    const picture = { name: agent.name, avatar_color: agent.avatarColor, avatar_image: agent.avatarImage };
    const avatar = document.createElement('span');
    avatar.className = 'nav-avatar';
    avatar.textContent = agentLetter(picture);
    avatar.setAttribute('aria-hidden', 'true');
    avatar.style.background = agentBackground(picture, '');
    if (agent.avatarColor) avatar.style.color = '#fff';
    const name = document.createElement('span');
    name.className = 'nav-label';
    name.textContent = agent.name;
    button.innerHTML = icon('arrow-left', 16);
    button.append(avatar, name);
    return button;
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
    const agent = find(shown);
    if (!agent) shown = '';
    host.replaceChildren();
    host.setAttribute('aria-label', agent ? agent.name + ' pages' : 'Sections');
    if (agent) host.append(backRow(agent), pageRows(agent));
    else drawApp(host);
    mark();
  }

  function mark() {
    for (const item of host.querySelectorAll('.nav-item')) {
      const isAgent = Boolean(item.closest('.nav-agent-row')?.dataset.agentId);
      const active = onRoute(item.dataset.href || '', route, isAgent);
      item.classList.toggle('active', active);
      if (active) item.setAttribute('aria-current', 'page');
      else item.removeAttribute('aria-current');
    }
  }

  // Swap to one agent ('' = the main menu). Focus inside the sidebar moves to the back row, or
  // back to the agent's row; the main menu keeps its scroll position across the swap.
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
        : host.querySelector(`.nav-agent-row[data-agent-id="${CSS.escape(left)}"] .nav-item`);
      target?.focus({ preventScroll: true });
    }
  }

  // Called on every route: an agent's page shows that agent; another page (not the chat) the main menu.
  function follow(next) {
    route = next;
    if (!next.startsWith('/chat')) {
      const agent = agentOfRoute(next, agents());
      if (agent !== followed) {
        followed = agent;
        show(agent);
      }
    }
    mark();
  }

  // Picking an agent shows its pages and opens its landing page, unless one of its pages is open.
  async function open(agent) {
    show(agent.id);
    if (agentOfRoute(route, agents()) === agent.id) return;
    if (!landing) await read().catch(() => {});
    if (shown !== agent.id) return;
    const next = address(agent, landing?.(agent));
    if (next !== route) goTo('#' + next, { stay: drawerOpen() });
  }

  host.addEventListener('click', (event) => {
    if (event.target.closest('.nav-agent-back')) { show(''); return; }
    const item = event.target.closest('.nav-item');
    if (!item) return;
    const agent = find(item.closest('.nav-agent-row')?.dataset.agentId);
    if (agent) void open(agent);
    else goTo(item.dataset.href || '');
  });
  read().catch(() => {});

  return {
    draw,
    follow,
    mark,
    // The phone drawer opens on the agent of the page on screen, else the main menu.
    drawerOpened() {
      show(find(followed) ? followed : '');
      mark();
    },
  };
}
