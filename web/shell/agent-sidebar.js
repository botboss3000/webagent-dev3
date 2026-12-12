// The sidebar's agent rows: the agent link and a new-chat button, plus a drag handle and star
// while editing, and the archived agents. Order and stars are saved per user.
import { api } from './api.js';
import { icon } from '../components/icon/icon.js';
import { arrange, visibleIds, moveBy, moveTo, toggleStar } from './agent-sidebar-state.js';

let sidebar = { order: [], starred: [], hide_unstarred: false, revision: 0, loaded: false };
let archived = [];
let saving = Promise.resolve();
// Editing shows every agent with its handle and star; otherwise only starred agents show.
let editing = false;

const shownIds = () => visibleIds({ ...sidebar, hide_unstarred: !editing });

// Read the saved order, stars and filter and the caller's archived agents; either may fail.
export async function loadAgentSidebar(agents, colorOf) {
  const [saved, rest] = await Promise.all([
    api('/user/agent-sidebar').catch(() => null),
    api('/models/agents?archived=true').catch(() => null),
  ]);
  sidebar = { ...arrange(agents, saved || {}), revision: saved?.revision ?? 0, loaded: Boolean(saved) };
  const active = new Set(agents.map((agent) => agent.id));
  const list = Array.isArray(rest) ? rest : rest?.agents || [];
  archived = list
    .filter((agent) => agent.status && agent.status !== 'active' && !active.has(String(agent.id)))
    .map((agent) => ({ id: String(agent.id), name: String(agent.name ?? 'Agent'), avatarColor: colorOf(agent.avatar_color) }));
}

// Keep the saved order in step with a changed roster (a new or removed agent).
export function syncAgentSidebar(agents) {
  sidebar = { ...sidebar, ...arrange(agents, sidebar) };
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

// The agent rows in sidebar order (only starred ones unless editing), then the archived rows.
export function agentRows(agents, link) {
  const byId = new Map(agents.map((agent) => [agent.id, agent]));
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
  const old = archived.map((agent) => {
    const row = document.createElement('div');
    row.className = 'nav-agent-row is-archived';
    row.dataset.agentId = agent.id;
    row.append(link(agent));
    return row;
  });
  return { active, archived: old };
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
      order: sidebar.order, starred: sidebar.starred, hide_unstarred: sidebar.hide_unstarred, expected_revision: sidebar.revision,
    });
    sidebar.revision = typeof body.revision === 'number' ? body.revision : sidebar.revision + 1;
  } catch (error) {
    if (error.status === 409) return 'stale';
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
export function wireAgentSidebar(host, { redraw, reload }) {
  const update = (change, focus) => {
    Object.assign(sidebar, change);
    redraw();
    if (focus) host.querySelector(focus)?.focus();
    saving = saving.then(save).then(async (result) => {
      if (result === 'stale') { await reload(); redraw(); }
    });
  };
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
