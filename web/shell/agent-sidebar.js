// The sidebar's agent rows: the agent link and a new-chat button, plus a drag handle and star
// while editing, and the archived agents. Order, stars and the agents the caller archived for
// themselves (`mine`, saved as `archived`) are saved per user. The session shelf's agent list shows
// and changes the same order, keeps its own ticks here (agentSidebar, changeAgentSidebar) and
// hands over the agents it reads (meetAgents); every change says `v3:agent-sidebar-changed` on window.
import { api } from './api.js';
import { icon } from '../components/icon/icon.js';
import { admit, visibleIds, moveBy, moveTo, toggleStar } from './agent-sidebar-state.js';
import { wireAgentMenu } from './agent-menu.js';

let sidebar = { order: [], starred: [], mine: [], shelf_shown: [], shelf_hidden: [], hide_unstarred: false, revision: 0, loaded: false };
let archived = [];
// Agents the safety check stopped, for their owner and administrators; their names are closed too.
let stopped = [];
let roster = new Map();
let saving = Promise.resolve();
// Editing shows every agent with its handle and star; otherwise only starred agents show.
let editing = false;

// Saves a change of the order or stars and redraws the sidebar; set by wireAgentSidebar.
let applyChange = null;
// Takes over an agent list read elsewhere, redrawing the sidebar; set by wireAgentSidebar.
let takeAgents = null;

const tellChanged = () => window.dispatchEvent(new Event('v3:agent-sidebar-changed'));

/** The saved order, stars and shelf ticks and the agents archived for the caller only (`mine`); `loaded` false while unread. */
export const agentSidebar = () => sidebar;

/** Applies and saves `{ order }`, as the sidebar's own handle does, or the shelf's ticks as a function of
    the saved state, `(saved) => ({ shelf_shown, shelf_hidden })`: made again when another tab saved first. */
export function changeAgentSidebar(change) {
  applyChange?.(change);
}

/** Brings the sidebar in step with `list`, the account's agents as just read: agents made or removed
    elsewhere since the page loaded join or leave its order. */
export function meetAgents(list) {
  if (!list.length || (list.length === sidebar.order.length && list.every((agent) => sidebar.order.includes(agent.id)))) return;
  // The order first: the sidebar's own drawing leaves it alone while it shows one agent's pages.
  syncAgentSidebar(list);
  takeAgents?.(list);
  tellChanged();
}

const shownIds = () => visibleIds({ ...sidebar, hide_unstarred: !editing }).filter((id) => !sidebar.mine.includes(id));

// Read the saved order, stars and filter and the caller's archived agents; either may fail.
export async function loadAgentSidebar(agents, colorOf) {
  const [saved, rest] = await Promise.all([
    api('/user/agent-sidebar').catch(() => null),
    api('/models/agents?archived=true').catch(() => null),
  ]);
  const mine = Array.isArray(saved?.archived) ? saved.archived.filter((id) => typeof id === 'string') : [];
  sidebar = { ...admit(agents, { ...saved, mine }), mine, revision: saved?.revision ?? 0, loaded: Boolean(saved) };
  const active = new Set(agents.map((agent) => agent.id));
  const list = Array.isArray(rest) ? rest : rest?.agents || [];
  stopped = (rest?.stopped || []).map((agent) => ({ id: String(agent.id), name: `${agent.name || agent.id} (stopped)` }));
  archived = list
    .filter((agent) => agent.status && agent.status !== 'active' && !active.has(String(agent.id)))
    .map((agent) => ({ id: String(agent.id), name: String(agent.name ?? 'Agent'), avatarColor: colorOf(agent.avatar_color), avatarImage: agent.avatar_image || '', owned: agent.is_owner === true }));
  tellChanged();
}

// Keep the saved order in step with a changed roster (a new or removed agent).
export function syncAgentSidebar(agents) {
  sidebar = { ...sidebar, ...admit(agents, sidebar) };
}

function control(className, iconName, label) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'nav-agent-control ' + className;
  button.setAttribute('aria-label', label);
  button.title = label;
  button.innerHTML = icon(iconName, 14);
  return button;
}

// The agent rows in sidebar order (only starred ones unless editing), then the stopped
// and the archived rows.
export function agentRows(agents, link) {
  const byId = new Map(agents.map((agent) => [agent.id, agent]));
  roster = byId;
  const active = shownIds().map((id) => byId.get(id)).filter(Boolean).map((agent) => {
    const row = document.createElement('div');
    row.className = editing ? 'nav-agent-row is-editing' : 'nav-agent-row';
    row.dataset.agentId = agent.id;
    const chat = control('nav-agent-chat', 'message', `New chat with ${agent.name}`);
    if (!editing) {
      row.append(link(agent), chat);
      return row;
    }
    const starred = sidebar.starred.includes(agent.id);
    const handle = control('nav-agent-handle', 'menu', `Reorder ${agent.name}`);
    handle.title = 'Drag, or press the up and down arrow keys, to reorder';
    const star = control('nav-agent-star', 'star', starred ? `Unstar ${agent.name}` : `Star ${agent.name}`);
    star.setAttribute('aria-pressed', String(starred));
    row.append(handle, link(agent), chat, star);
    return row;
  });
  const mine = sidebar.mine.map((id) => byId.get(id)).filter(Boolean);
  const plain = (agent) => {
    const row = document.createElement('div');
    row.className = 'nav-agent-row is-archived';
    row.dataset.agentId = agent.id;
    row.append(link(agent));
    return row;
  };
  return { active, stopped: stopped.map(plain), archived: [...mine, ...archived].map(plain) };
}

// The button beside the Agent Management heading that turns editing (all agents, handles and stars) on or off.
export function filterButton() {
  const button = control('nav-agent-filter', 'filter', editing ? 'Done editing agents' : 'Edit agents: show all, reorder and star');
  button.classList.replace('nav-agent-control', 'nav-group-action');
  button.setAttribute('aria-pressed', String(editing));
  return button;
}

async function save() {
  if (!sidebar.loaded) return;
  try {
    const body = await api('/user/agent-sidebar', 'PUT', {
      order: sidebar.order, starred: sidebar.starred, archived: sidebar.mine, shelf_shown: sidebar.shelf_shown, shelf_hidden: sidebar.shelf_hidden, hide_unstarred: sidebar.hide_unstarred, expected_revision: sidebar.revision,
    });
    sidebar.revision = typeof body.revision === 'number' ? body.revision : sidebar.revision + 1;
  } catch (error) {
    return error.status === 409 ? 'stale' : 'failed';
  }
}

// Start a new chat with one agent and open it in that agent's own floating widget.
async function newChatWith(agentId) {
  // On a phone the sidebar slides away so the agent's widget opens as the full chat.
  if (document.body.classList.contains('menu-open')) document.getElementById('sidebar-button')?.click();
  try {
    const created = await api('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID() });
    const session = created.session || created;
    if (!session?.id) return;
    const { openAgentWidget } = await import('./site-chat.js');
    await openAgentWidget(agentId, { ...session, agent_id: session.agent_id || agentId });
  } catch (error) {
    console.warn('sidebar: the new chat could not start', error);
  }
}

// Star, filter, new-chat, keyboard reorder and drag on the sidebar's agent rows.
export function wireAgentSidebar(host, { redraw, reload, refresh, take = null }) {
  takeAgents = take;
  // Archive or restore an agent for the caller only; a stale save reloads and reports it.
  const setPersonal = async (id, on) => {
    const mine = sidebar.mine.filter((item) => item !== id);
    if (on) mine.push(id);
    sidebar.mine = mine;
    tellChanged();
    await saving;
    const result = await save();
    if (result === 'stale') { await reload(); redraw(); throw Error('The sidebar changed in another tab; try again.'); }
    if (result === 'failed') { await reload(); redraw(); throw Error('Your sidebar could not be saved; try again.'); }
  };
  wireAgentMenu(host, {
    info: (id) => {
      const old = archived.find((agent) => agent.id === id);
      if (old) return { ...old, archived: true };
      const agent = roster.get(id);
      return agent && { ...agent, personal: sidebar.mine.includes(id) };
    },
    setPersonal,
    refresh: refresh || (async () => { await reload(); redraw(); }),
  });
  // The changes given as functions that no save has carried yet.
  let unsaved = [];
  const apply = (change) => Object.assign(sidebar, typeof change === 'function' ? change(sidebar) : change);
  const update = (change, focus) => {
    apply(change);
    if (typeof change === 'function') unsaved.push(change);
    redraw();
    if (focus) host.querySelector(focus)?.focus();
    tellChanged();
    saving = saving.then(async () => {
      for (let tries = 0; ; tries += 1) {
        const sent = [...unsaved];
        const result = await save();
        if (result !== 'stale') { unsaved = unsaved.filter((one) => !sent.includes(one)); return; }
        // Another tab saved first: its state, with this tab's ticks made again on top, twice at most.
        await reload();
        if (tries === 2) unsaved = [];
        for (const one of unsaved) apply(one);
        redraw();
        if (!unsaved.length) return;
        tellChanged();
      }
    });
  };
  applyChange = update;
  const rowFocus = (id, part) => `.nav-agent-row[data-agent-id="${CSS.escape(id)}"] .${part}`;
  host.addEventListener('click', (event) => {
    const button = event.target.closest('.nav-agent-control, .nav-agent-filter');
    if (!button) return;
    event.stopPropagation();
    if (button.classList.contains('nav-agent-filter')) {
      editing = !editing;
      redraw();
      host.querySelector('.nav-agent-filter')?.focus();
      return;
    }
    const id = button.closest('.nav-agent-row')?.dataset.agentId;
    if (!id) return;
    if (button.classList.contains('nav-agent-star')) update({ starred: toggleStar(sidebar, id) }, rowFocus(id, 'nav-agent-star'));
    else if (button.classList.contains('nav-agent-chat')) void newChatWith(id);
  });
  host.addEventListener('keydown', (event) => {
    const handle = event.target.closest?.('.nav-agent-handle');
    if (!handle || (event.key !== 'ArrowUp' && event.key !== 'ArrowDown')) return;
    event.preventDefault();
    const id = handle.closest('.nav-agent-row').dataset.agentId;
    const order = moveBy(sidebar.order, shownIds(), id, event.key === 'ArrowUp' ? -1 : 1);
    if (order.join() !== sidebar.order.join()) update({ order }, rowFocus(id, 'nav-agent-handle'));
  });
  let dragged = null;
  const settle = () => {
    for (const row of host.querySelectorAll('.nav-agent-row[draggable="true"]')) row.draggable = false;
    host.querySelector('.is-dragging')?.classList.remove('is-dragging');
  };
  host.addEventListener('pointerdown', (event) => {
    const row = event.target.closest('.nav-agent-handle')?.closest('.nav-agent-row');
    if (row) row.draggable = true;
  });
  host.addEventListener('pointerup', settle);
  host.addEventListener('dragstart', (event) => {
    const row = event.target.closest?.('.nav-agent-row');
    if (!row?.draggable) return;
    dragged = row.dataset.agentId;
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', dragged);
    row.classList.add('is-dragging');
  });
  host.addEventListener('dragover', (event) => {
    if (dragged && event.target.closest?.('.nav-agent-row:not(.is-archived)')) event.preventDefault();
  });
  host.addEventListener('drop', (event) => {
    const row = event.target.closest?.('.nav-agent-row:not(.is-archived)');
    if (!dragged || !row) return;
    event.preventDefault();
    const box = row.getBoundingClientRect();
    const id = dragged;
    dragged = null;
    settle();
    const order = moveTo(sidebar.order, id, row.dataset.agentId, event.clientY > box.top + box.height / 2);
    if (order.join() !== sidebar.order.join()) update({ order });
  });
  host.addEventListener('dragend', () => { dragged = null; settle(); });
}
