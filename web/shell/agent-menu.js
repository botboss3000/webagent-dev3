// The right-click / long-press menu on sidebar agent rows: open in the chat panel, rename in
// place, archive, unarchive, delete permanently, and leave an agent the caller does not own.
import { api } from './api.js';
import { menuItems } from './agent-sidebar-state.js';

const LONG_PRESS_MS = 500;
let open = null;

// The agent's current record (active or archived), for its revision and ownership.
async function current(id) {
  for (const path of ['/models/agents', '/models/agents?archived=true']) {
    const data = await api(path);
    const found = (Array.isArray(data) ? data : data?.agents || []).find((agent) => String(agent.id) === id);
    if (found) return found;
  }
  throw Error('Agent not found');
}

// The caller's active sessions with one agent; the server lists every session, so filter here.
async function sessionsWith(agentId) {
  const found = [];
  let offset = 0;
  for (;;) {
    const data = await api(`/sessions/stats?status=active&limit=100&offset=${offset}`);
    const page = data.sessions || [];
    found.push(...page.filter((session) => session.agent_id === agentId));
    // Stop on an empty page too, so a server that always names a next page cannot loop forever.
    if (!page.length || typeof data.next_offset !== 'number' || data.next_offset <= offset) return found;
    offset = data.next_offset;
  }
}

// Archive (and with `erase`, then delete) the caller's sessions with an agent; Main Chat stays.
async function clearSessions(agentId, erase) {
  let kept = 0;
  for (const session of await sessionsWith(agentId)) {
    if (session.main_chat === true || session.can_delete === false) { kept += 1; continue; }
    const id = encodeURIComponent(session.id);
    const done = await api(`/sessions/${id}/archive`, 'POST', { client_request_id: crypto.randomUUID(), expected_revision: session.metadata_revision });
    if (erase) {
      await api(`/sessions/${id}`, 'DELETE', { client_request_id: crypto.randomUUID(), expected_revision: done.session?.metadata_revision ?? session.metadata_revision + 1 });
    }
  }
  return kept;
}

async function openInPanel(agentId) {
  if (document.body.classList.contains('menu-open')) document.getElementById('sidebar-button')?.click();
  const created = await api('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID() });
  const session = created.session || created;
  const panel = document.getElementById('chat-panel');
  if (innerWidth <= 800 || typeof panel?.openSession !== 'function') {
    window.__webagentOpenSession = session.id;
    location.hash = '#/chat';
  } else {
    panel.openSession(session);
  }
}

let lifted = null;
let follow = null;

// On a phone, scroll an agent row near the top of the sidebar before a field takes the keyboard,
// padding the sidebar's scroller so even the last row can rise; `drop()` undoes the padding.
function lift(row) {
  if (innerWidth > 800) return;
  let scroller = row.parentElement;
  while (scroller && !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
  if (!scroller) return;
  if (!lifted) { lifted = { scroller, padding: scroller.style.paddingBottom }; scroller.style.paddingBottom = innerHeight + 'px'; }
  scroller.scrollTop += row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 8;
}

function drop() {
  if (follow) window.visualViewport?.removeEventListener('resize', follow);
  follow = null;
  if (!lifted) return;
  lifted.scroller.style.paddingBottom = lifted.padding;
  lifted = null;
}

function close() {
  open?.remove();
  open = null;
  drop();
}

// Keep the menu inside the visible area, which shrinks above the phone keyboard.
function place(menu, x, y) {
  const view = window.visualViewport;
  const top = view ? view.offsetTop : 0;
  const bottom = top + (view ? view.height : innerHeight);
  menu.style.left = Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4)) + 'px';
  menu.style.top = Math.max(top + 4, Math.min(y, bottom - menu.offsetHeight - 4)) + 'px';
}

function status(menu, text) {
  let line = menu.querySelector('.nav-agent-menu-status');
  if (!line) {
    line = document.createElement('p');
    line.className = 'nav-agent-menu-status';
    line.setAttribute('role', 'status');
    menu.append(line);
  }
  line.textContent = text;
}

// Swap the menu for a field that enables Delete only once the agent's exact name is typed.
function confirmDelete(menu, agent, run) {
  menu.replaceChildren();
  const label = document.createElement('label');
  label.className = 'nav-agent-menu-label';
  label.textContent = `Type ${agent.name} to delete it and all its sessions forever`;
  const input = document.createElement('input');
  input.className = 'nav-agent-menu-input';
  input.autocomplete = 'off';
  label.append(input);
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'nav-agent-menu-item is-danger';
  button.textContent = 'Delete permanently';
  button.disabled = true;
  input.addEventListener('input', () => { button.disabled = input.value !== agent.name; });
  button.addEventListener('click', () => run());
  menu.append(label, button);
  input.focus();
}

// Replace the row's name with a field; Enter saves the new name, Escape keeps the old one.
function rename(row, agent, refresh) {
  const link = row.querySelector('.nav-item');
  if (!link) return;
  const input = document.createElement('input');
  input.className = 'nav-agent-rename';
  input.value = agent.name;
  input.setAttribute('aria-label', `New name for ${agent.name}`);
  input.maxLength = 120;
  link.hidden = true;
  link.after(input);
  lift(row);
  input.focus();
  input.select();
  let done = false;
  const finish = async (save) => {
    if (done) return;
    done = true;
    const name = input.value.trim();
    if (save && name && name !== agent.name) {
      try {
        const fresh = await current(agent.id);
        await api(`/models/agents/${encodeURIComponent(agent.id)}/identity`, 'PUT', { revision: fresh.revision, name });
        window.dispatchEvent(new CustomEvent('v3:agent-identity-changed', { detail: { agent_id: agent.id, name } }));
      } catch (error) {
        console.warn('sidebar: rename failed', error);
      }
    }
    input.remove();
    link.hidden = false;
    drop();
    await refresh();
  };
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') { event.preventDefault(); void finish(true); }
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); void finish(false); }
  });
  input.addEventListener('blur', () => void finish(true));
}

// Open the agent menu for one sidebar row at a point.
function show(row, x, y, { info, setPersonal, refresh }) {
  close();
  const agent = info(row.dataset.agentId);
  if (!agent) return;
  const items = menuItems(agent);
  if (!items.length) return;
  const menu = document.createElement('div');
  menu.className = 'nav-agent-menu';
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', `${agent.name} actions`);
  const act = async (action) => {
    const path = `/models/agents/${encodeURIComponent(agent.id)}`;
    const revision = async () => ({ expected_revision: (await current(agent.id)).revision });
    status(menu, 'Working…');
    try {
      let note = '';
      if (action === 'open') await openInPanel(agent.id);
      else if (action === 'archive') await api(path + '/remove', 'POST', await revision());
      else if (action === 'unarchive') await api(path + '/unarchive', 'POST', await revision());
      else if (action === 'restore') await setPersonal(agent.id, false);
      else if (action === 'delete') {
        if (!agent.archived) await api(path + '/remove', 'POST', await revision());
        await api(path, 'DELETE', await revision());
      } else if (action === 'leave-archive') {
        const kept = await clearSessions(agent.id, false);
        await setPersonal(agent.id, true);
        if (kept) note = 'Your Main Chat with this agent was kept.';
      } else if (action === 'leave') {
        const kept = await clearSessions(agent.id, true);
        await api(path + '/remove', 'POST', await revision());
        await setPersonal(agent.id, false);
        if (kept) note = 'Your Main Chat with this agent was kept.';
      }
      // Close (or show the note) as soon as the change is saved; the sidebar redraws behind it.
      if (action !== 'open' && action !== 'restore') row.hidden = true;
      if (note) status(menu, note); else close();
      refresh().catch((error) => console.warn('sidebar: refresh failed', error));
    } catch (error) {
      status(menu, error.message || 'That did not work. Try again.');
    }
  };
  for (const item of items) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'nav-agent-menu-item' + (/delete|leave$/.test(item.action) ? ' is-danger' : '');
    button.setAttribute('role', 'menuitem');
    button.dataset.action = item.action;
    button.textContent = item.label;
    button.addEventListener('click', () => {
      if (item.action === 'rename') { close(); rename(row, agent, refresh); return; }
      if (item.action === 'delete') {
        // Lift the row first so the menu, placed just under it, stays above the keyboard.
        lift(row);
        confirmDelete(menu, agent, () => act('delete'));
        follow = () => { if (open === menu) place(menu, x, row.getBoundingClientRect().bottom); };
        follow();
        window.visualViewport?.addEventListener('resize', follow);
        return;
      }
      void act(item.action);
    });
    menu.append(button);
  }
  document.body.append(menu);
  place(menu, x, y);
  open = menu;
  menu.querySelector('button')?.focus();
}

// Right-click, or a long press on touch, opens an agent row's menu; outside clicks and Escape close it.
export function wireAgentMenu(host, actions) {
  host.addEventListener('contextmenu', (event) => {
    const row = event.target.closest('.nav-agent-row');
    if (!row || event.target.closest('.nav-agent-rename')) return;
    event.preventDefault();
    if (open?.dataset.agentId === row.dataset.agentId) return;
    show(row, event.clientX, event.clientY, actions);
    if (open) open.dataset.agentId = row.dataset.agentId;
  });
  let timer = null;
  let start = null;
  let pressed = false;
  host.addEventListener('pointerdown', (event) => {
    const row = event.target.closest('.nav-agent-row');
    if (event.pointerType !== 'touch' || !row || event.target.closest('.nav-agent-control')) return;
    start = { x: event.clientX, y: event.clientY };
    timer = setTimeout(() => {
      timer = null;
      pressed = true;
      show(row, start.x, start.y, actions);
      if (open) open.dataset.agentId = row.dataset.agentId;
    }, LONG_PRESS_MS);
  });
  const cancel = () => { clearTimeout(timer); timer = null; };
  host.addEventListener('pointermove', (event) => {
    if (timer && start && Math.hypot(event.clientX - start.x, event.clientY - start.y) > 10) cancel();
  });
  host.addEventListener('pointerup', cancel);
  host.addEventListener('pointercancel', cancel);
  // The tap that ends a long press must not also open the agent.
  host.addEventListener('click', (event) => {
    if (!pressed) return;
    pressed = false;
    event.preventDefault();
    event.stopImmediatePropagation();
  }, true);
  document.addEventListener('pointerdown', (event) => {
    if (open && !open.contains(event.target) && !event.target.closest?.('.nav-agent-row')) close();
  });
  document.addEventListener('keydown', (event) => { if (event.key === 'Escape') close(); });
}
