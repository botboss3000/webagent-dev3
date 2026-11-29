// Session details: what the open session has beyond its messages (its sub-agent sessions, task
// list, broker builds, artifacts, recorded actions and Main Notes), each a section of a shelf
// that slides in from the right when the header's More button is pressed. A section's contents
// are the old chat's header panel for it (ui/chat/controls/*-chip.js and
// ui/chat/elements/main-notes), drawn into the section instead of a popup.
//
//   mountDetails(...)   per attached session: keeps every section's data current
//   openDetails(...)    the shelf itself, opened from the More button

import { icon } from '../../components/icon/icon.js';
import { createExpandList } from '../../../ui/components/expand-list/expand-list.js';
import { createTasksChip } from '../../../ui/chat/controls/tasks-chip.js';
import { createBrokerChip } from '../../../ui/chat/controls/broker-chip.js';
import { createArtifactsChip } from '../../../ui/chat/controls/artifacts-chip.js';
import { createActionsChip } from '../../../ui/chat/controls/actions-chip.js';
import { createMainNotes } from '../../../ui/chat/elements/main-notes/index.js';

// The old chat's panel skins; details.css lays them flat inside the shelf.
const STYLES = [
  '/ui/chat/header.css',
  '/ui/components/expand-list/expand-list.css',
  '/ui/chat/controls/broker-chip.css',
  '/ui/chat/controls/artifacts-chip.css',
  '/ui/chat/controls/tasks-chip.css',
  '/ui/chat/controls/actions-chip.css',
  '/ui/shared/actions/actions-list.css',
  new URL('./shelf.css', import.meta.url).href,
  new URL('./details.css', import.meta.url).href,
];

// Which sections are expanded, kept per browser.
const OPEN_KEY = 'chat-details-open';

const make = (tag, className = '', text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
};

/** The sub-agent sessions under the open session's root: Main first, then every sub-agent. */
function createSubagents({ request, sessionId, agentId, host, onChange, openSession }) {
  let items = [];
  let rootId = sessionId;
  let members = [];
  const children = () => {
    const ids = new Set(items.map((item) => item.id));
    const map = new Map();
    for (const item of items) {
      if (!item.parent_session_id || !ids.has(item.parent_session_id)) continue;
      if (!map.has(item.parent_session_id)) map.set(item.parent_session_id, []);
      map.get(item.parent_session_id).push(item);
    }
    return map;
  };
  const below = (id, kids = children()) => {
    const out = [];
    const walk = (parent) => { for (const child of kids.get(parent) || []) { out.push(child); walk(child.id); } };
    walk(id);
    return out;
  };
  async function load() {
    try {
      const listing = await request('/sessions?status=active');
      items = (Array.isArray(listing) ? listing : listing.sessions || []).filter((item) => item.agent_id === agentId);
    } catch { return; }
    // The root is the open session's furthest loaded ancestor; a cycle stops the walk.
    rootId = sessionId;
    const seen = new Set([rootId]);
    for (let item = items.find((row) => row.id === rootId); item?.parent_session_id && !seen.has(item.parent_session_id);) {
      seen.add(item.parent_session_id);
      item = items.find((row) => row.id === item.parent_session_id);
      if (!item) break;
      rootId = item.id;
    }
    members = below(rootId);
    onChange();
  }
  function draw() {
    const box = make('div', 'sub-chip-menu family-spawn-menu spawn-panel');
    box.setAttribute('aria-label', 'Sub-agent sessions');
    if (!members.length) { host.replaceChildren(make('p', 'chat-details-empty', 'No sub-agent sessions.')); return; }
    const main = items.find((item) => item.id === rootId) || { id: rootId };
    const people = [[main, 'Main session', -1], ...members.map((member, index) => [member, `Sub-agent ${index + 1}`, index])];
    // Opening a row loads that session's first message (a sub-agent's starting prompt); pressing it opens the session.
    const list = createExpandList({
      label: 'Sub-agent sessions',
      defaultOpen: () => false,
      onExpand: async (row, open, slot) => {
        if (!open) return;
        slot.replaceChildren(make('p', 'spawn-prompt-status', 'Loading…'));
        let text = '';
        try { text = (await request(`/sessions/${encodeURIComponent(row.id)}/first-message`))?.text || ''; } catch (error) {
          slot.replaceChildren(make('p', 'spawn-prompt-status', error.message));
          delete slot.dataset.loaded;
          return;
        }
        const link = make('button', 'spawn-prompt', text || 'No message yet');
        link.type = 'button';
        link.title = 'Open ' + row.title;
        link.addEventListener('click', (event) => { event.stopPropagation(); if (row.id !== sessionId) void openSession(row.id); });
        slot.replaceChildren(link);
      },
    });
    list.update(people.map(([item, label, index]) => ({
      id: item.id, title: label, lazy: true, status: 'pending', pill: item.id === sessionId ? 'Open' : false,
      icon: index < 0 ? 'LayoutDashboard' : 'GitBranch', badges: [item.title || (index < 0 ? 'Main chat' : 'New Session')],
    })));
    box.append(list.element);
    host.replaceChildren(box);
    window.lucide?.createIcons?.();
  }
  return {
    load,
    async panel() { await load(); draw(); },
    summary: () => (members.length ? String(members.length) : ''),
    // The broker list also reads the builds of the open session's own sub-agents.
    family: () => below(sessionId).map((member, index) => ({ id: member.id, label: 'Spawn ' + (index + 1) })),
  };
}

/**
 * Keeps the open session's details current. `update(data)` takes each snapshot, `published(item)`
 * each new message; `sections` is what the shelf draws.
 */
export function mountDetails({ sessionId, agentId, request, sendText, openSession, canEdit, canControl, note }) {
  let changed = () => {};
  const onChange = () => changed();
  // Each section draws into its own host, which the shelf places under the section's heading.
  const hosts = Object.fromEntries(['subagents', 'tasks', 'builds', 'artifacts', 'actions', 'notes'].map((id) => [id, make('div', 'chat-details-body')]));
  const subagents = createSubagents({ request, sessionId, agentId, host: hosts.subagents, onChange, openSession });
  const tasks = createTasksChip({ session: () => sessionId, request, note, canEdit, host: hosts.tasks, onChange });
  const builds = createBrokerChip({ request, note, family: () => subagents.family(), host: hosts.builds, onChange });
  const artifacts = createArtifactsChip({ session: () => sessionId, send: sendText, host: hosts.artifacts, onChange });
  const actions = createActionsChip({ session: () => sessionId, request, canResolve: canControl, host: hosts.actions, onChange });
  const notes = createMainNotes({ request, agentId, host: hosts.notes, onChange });
  // blank: an empty section says so instead of drawing an empty panel.
  const section = (id, title, provider, blank) => ({ id, title, blank, host: hosts[id], panel: () => provider.panel(), summary: () => provider.summary() });
  builds.open(sessionId);
  actions.open();
  void subagents.load();
  return {
    sections: [
      section('subagents', 'Sub-agents', subagents, false),
      section('tasks', 'Tasks', tasks, false),
      section('builds', 'Builds', builds, true),
      section('artifacts', 'Artifacts', artifacts, true),
      section('actions', 'Actions', actions, true),
      section('notes', 'Main Notes', notes, false),
    ],
    update(data) {
      artifacts.set(data.artifacts);
      tasks.set(data.task_list);
    },
    published(item) {
      builds.published(item);
      if (item?.role === 'assistant') void actions.refresh();
    },
    /** The open shelf repaints its headings through this when any section changes. */
    watch(fn) { changed = fn || (() => {}); },
    destroy() {
      changed = () => {};
      builds.disconnect();
      artifacts.disconnect();
      tasks.disconnect();
      actions.disconnect();
      notes.destroy();
    },
  };
}

let open = null;

function readOpen() {
  try { return new Set(JSON.parse(localStorage.getItem(OPEN_KEY) || '[]')); } catch { return new Set(); }
}

function saveOpen(ids) {
  try { localStorage.setItem(OPEN_KEY, JSON.stringify([...ids])); } catch { /* Expanded sections are a convenience. */ }
}

/** Closes the open details shelf, if any. */
export function closeDetails() {
  open?.();
}

/** Opens the details shelf for `details` (from mountDetails); `trigger` gets focus back on close. */
export function openDetails({ details, trigger }) {
  if (open || !details) return;
  for (const href of STYLES) {
    if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
  const backdrop = make('div', 'chat-shelf-backdrop');
  const shelf = make('aside', 'chat-shelf chat-details');
  shelf.setAttribute('role', 'dialog');
  shelf.setAttribute('aria-label', 'Session details');
  const head = make('div', 'chat-shelf-head');
  const close = make('button', 'chat-shelf-btn');
  close.type = 'button';
  close.title = 'Close';
  close.setAttribute('aria-label', 'Close');
  close.innerHTML = icon('chevron', 18);
  head.append(make('h2', '', 'Session details'), close);
  const list = make('div', 'chat-shelf-list');
  const expanded = readOpen();
  const metas = new Map();
  for (const section of details.sections) {
    const wrap = make('section', 'chat-details-section');
    const toggle = make('button', 'chat-details-head');
    toggle.type = 'button';
    toggle.innerHTML = `<span class="chat-details-chevron">${icon('caret', 16)}</span>`;
    const meta = make('span', 'chat-details-meta');
    toggle.append(make('span', 'chat-details-title', section.title), meta);
    metas.set(section, meta);
    const body = section.host;
    const show = (isOpen) => {
      toggle.setAttribute('aria-expanded', String(isOpen));
      body.hidden = !isOpen;
      if (!isOpen) return;
      const empty = () => body.replaceChildren(make('p', 'chat-details-empty', 'None yet.'));
      if (section.blank && !section.summary()) { empty(); return; }
      // A panel with nothing to show (Main Notes without access, say) draws nothing at all.
      void Promise.resolve(section.panel()).then(() => { if (!body.childElementCount) empty(); });
    };
    toggle.addEventListener('click', () => {
      const isOpen = toggle.getAttribute('aria-expanded') !== 'true';
      if (isOpen) expanded.add(section.id); else expanded.delete(section.id);
      saveOpen(expanded);
      show(isOpen);
    });
    wrap.append(toggle, body);
    list.append(wrap);
    show(expanded.has(section.id));
  }
  const paint = () => { for (const [section, meta] of metas) meta.textContent = section.summary() || ''; };
  paint();
  details.watch(paint);
  shelf.append(head, list);
  document.body.append(backdrop, shelf);
  // A forced layout gives the closed position a frame to slide from (as in shelf.js).
  shelf.getBoundingClientRect();
  shelf.classList.add('is-open');
  trigger?.setAttribute('aria-expanded', 'true');
  const onKey = (event) => { if (event.key === 'Escape') done(); };
  function done() {
    open = null;
    details.watch(null);
    document.removeEventListener('keydown', onKey);
    trigger?.setAttribute('aria-expanded', 'false');
    backdrop.remove();
    shelf.remove();
    trigger?.focus();
  }
  open = done;
  document.addEventListener('keydown', onKey);
  backdrop.addEventListener('click', done);
  close.addEventListener('click', done);
}
