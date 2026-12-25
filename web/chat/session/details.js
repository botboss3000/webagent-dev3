// Session details: what the open session has beyond its messages (its sub-agent sessions, task
// list, broker builds, artifacts, recorded actions and Main Notes), each a section that a Chat
// options row opens in its own popover, or on the phone in place on the Chat options sheet
// (web/chat/controls/details). A section's contents are the old chat's header panel for it
// (web/chat/controls/*-chip.js and web/chat/elements/main-notes).
//
//   mountDetails(...)   per attached session: keeps every section's data current
//   openSection(...)    one section's popover, opened from its Chat options row
//   pushSection(...)    the same section drilled in on the phone's Chat options sheet

import { createControlPanel } from '../../components/control-popover-panel/control-popover-panel.js';
import { openPopover } from '../../components/popover/popover.js';
import { backAnswered, pushBackHandler } from '../../shell/history-back.js';
import { launchState } from '../panels/audit-launch-rows.js';
import { createExpandList } from '../../components/expand-list/expand-list.js';
import { createTasksChip } from '../controls/tasks-chip.js';
import { createBrokerChip } from '../controls/broker-chip.js';
import { createArtifactsChip } from '../controls/artifacts-chip.js';
import { createActionsChip } from '../controls/actions-chip.js';
import { createIssuesChip } from '../controls/issues-chip.js';
import { createMainNotes } from '../elements/main-notes/index.js';

// The old chat's panel skins; details.css lays them flat inside the popover.
const STYLES = [
  '/web/chat/header.css',
  '/web/components/expand-list/expand-list.css',
  '/web/chat/controls/broker-chip.css',
  '/web/chat/controls/artifacts-chip.css',
  '/web/chat/controls/tasks-chip.css',
  '/web/chat/controls/actions-chip.css',
  '/web/components/actions/actions-list.css',
  new URL('./details.css', import.meta.url).href,
];

const make = (tag, className = '', text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
};

const AUDIT_ROLES = { prebuild: 'Pre-build audit', dispute: 'Dispute check', postbuild: 'Post-build audit', second: 'Second audit' };

/** The sub-agent sessions under the open session's root: Main first, then every sub-agent, then the root's build audit chats. */
function createSubagents({ request, sessionId, agentId, host, onChange, openSession }) {
  let items = [];
  let rootId = sessionId;
  let members = [];
  let audits = [];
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
      // Only this chat's family (its root and the root's sub-agents), not the whole session list.
      const listing = await request('/sessions/' + encodeURIComponent(sessionId) + '/tree');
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
    // The root's build audit chats; a refused or failed read lists none.
    try {
      const body = await request('/sessions/' + encodeURIComponent(rootId) + '/audit-launches');
      const seen = new Set([rootId, ...members.map((member) => member.id)]);
      audits = (Array.isArray(body?.launches) ? body.launches : []).filter((row) => row?.session_id && !seen.has(row.session_id) && seen.add(row.session_id));
    } catch { audits = []; }
    onChange();
  }
  function draw() {
    const box = make('div', 'sub-chip-menu family-spawn-menu spawn-panel');
    box.setAttribute('aria-label', 'Sub-agent sessions');
    if (!members.length && !audits.length) { host.replaceChildren(make('p', 'spawn-prompt-status', 'No sub-agent sessions.')); return; }
    const main = items.find((item) => item.id === rootId) || { id: rootId };
    const rows = [
      { id: main.id, title: 'Main session', icon: 'LayoutDashboard', badge: main.title || 'Main chat' },
      ...members.map((member, index) => ({ id: member.id, title: `Sub-agent ${index + 1}`, icon: 'GitBranch', badge: member.title || 'New Session' })),
      ...audits.map((row) => ({ id: row.session_id, title: AUDIT_ROLES[row.role] || 'Audit', icon: 'ShieldCheck', badge: launchState(row) })),
    ];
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
    list.update(rows.map((row) => ({
      id: row.id, title: row.title, lazy: true, status: 'pending', pill: row.id === sessionId ? 'Open' : false,
      icon: row.icon, badges: [row.badge].filter(Boolean),
    })));
    box.append(list.element);
    host.replaceChildren(box);
    window.lucide?.createIcons?.();
  }
  return {
    load,
    async panel() { await load(); draw(); },
    summary: () => (members.length + audits.length ? String(members.length + audits.length) : ''),
    // The broker list also reads the builds of the open session's own sub-agents.
    family: () => below(sessionId).map((member, index) => ({ id: member.id, label: 'Spawn ' + (index + 1) })),
  };
}

/**
 * Keeps the open session's details current. `update(data)` takes each snapshot, `published(item)`
 * each new message; `sections` is what the Chat options rows open.
 */
export function mountDetails({ sessionId, agentId, request, sendText, openSession, canEdit, canControl, note }) {
  let changed = () => {};
  const onChange = () => changed();
  // Each section draws into its own host, which its popover holds under the section's heading.
  const hosts = Object.fromEntries(['subagents', 'tasks', 'issues', 'builds', 'artifacts', 'actions', 'notes'].map((id) => [id, make('div', 'chat-details-body')]));
  const subagents = createSubagents({ request, sessionId, agentId, host: hosts.subagents, onChange, openSession });
  const tasks = createTasksChip({ session: () => sessionId, request, note, canEdit, host: hosts.tasks, onChange });
  const issues = createIssuesChip({ session: () => sessionId, request, host: hosts.issues, onChange });
  const builds = createBrokerChip({ request, note, family: () => subagents.family(), host: hosts.builds, onChange });
  const artifacts = createArtifactsChip({ session: () => sessionId, send: sendText, host: hosts.artifacts, onChange });
  const actions = createActionsChip({ session: () => sessionId, request, canResolve: canControl, host: hosts.actions, onChange });
  const notes = createMainNotes({ request, agentId, host: hosts.notes, onChange });
  // has: whether the section has items; Chat options shows rows only for the sections that do.
  const section = (id, title, provider, has = () => !!provider.summary()) => ({ id, title, has, host: hosts[id], panel: () => provider.panel(), summary: () => provider.summary() });
  builds.open(sessionId);
  actions.open();
  void issues.refresh();
  void subagents.load();
  return {
    sections: [
      section('subagents', 'Sub-agents', subagents),
      section('tasks', 'Tasks', tasks, () => tasks.has()),
      section('issues', 'Issues tracker', issues, () => issues.has()),
      section('builds', 'Builds', builds),
      section('artifacts', 'Artifacts', artifacts),
      section('actions', 'Actions', actions),
      section('notes', 'Main Notes', notes, () => notes.shown()),
    ],
    update(data) {
      artifacts.set(data.artifacts);
      tasks.set(data.task_list);
      tasks.setPlans(data.artifacts, data.runs);
    },
    published(item) {
      builds.published(item);
      // A reply may follow a new sub-agent, so the family list reloads with it.
      if (item?.role === 'assistant') { void actions.refresh(); void issues.refresh(); void subagents.load(); }
    },
    /** Called when any section changes. */
    watch(fn) { changed = fn || (() => {}); },
    destroy() {
      changed = () => {};
      builds.disconnect();
      artifacts.disconnect();
      tasks.disconnect();
      actions.disconnect();
      issues.disconnect();
      notes.destroy();
    },
  };
}

let open = null;

/** Closes the open section popover, if any. */
export function closeDetails() {
  open?.close();
}

/* The section's panel: the shared panel shell with the section scrolling in its body, and the
   title pinned on top unless the caller shows its own (the phone sheet's Back heading). */
function sectionPanel(section, { titled = true } = {}) {
  const styles = [];
  for (const href of STYLES) {
    if (document.querySelector(`link[href="${href}"]`)) continue;
    const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href });
    styles.push(new Promise((resolve) => { link.onload = resolve; link.onerror = resolve; }));
    document.head.append(link);
  }
  const panel = createControlPanel({ className: 'chat-details-panel' });
  if (titled) panel.head.append(make('h2', 'chat-details-title', section.title));
  panel.body.append(section.host);
  section.host.hidden = false;
  const filled = Promise.resolve().then(() => section.panel()).catch(() => {});
  return { element: panel.element, ready: Promise.all([...styles, filled]) };
}

/** Shows `section` as a view of the Chat options sheet (context, panel.js) under its Back heading,
 *  once its styles and first content are in (or after a short wait), so the sheet swipes to a
 *  filled view instead of an empty one that then grows. */
export async function pushSection(section, context) {
  const { element, ready } = sectionPanel(section, { titled: false });
  await Promise.race([ready, new Promise((resolve) => setTimeout(resolve, 350))]);
  context.push(section.title, element);
}

/** Opens `section` (one of mountDetails' sections) in its own popover beside `anchor`. */
export function openSection(section, anchor) {
  const content = sectionPanel(section).element;
  // The phone's back press closes the popover before it leaves the chat.
  let releaseBack = null;
  const popover = openPopover({
    anchor, content, label: section.title, role: 'dialog', width: 360,
    onClose: () => {
      if (open === popover) open = null;
      const back = releaseBack;
      releaseBack = null;
      back?.();
    },
  });
  open = popover;
  const claim = () => {
    if (open === popover && backAnswered()) releaseBack = pushBackHandler(() => { releaseBack = null; popover.close(); return true; });
  };
  // Closing Chat options drops its back entry with a queued history.back(); claim once that lands.
  if (history.state?.webagentBack) window.addEventListener('popstate', claim, { once: true });
  else claim();
}
