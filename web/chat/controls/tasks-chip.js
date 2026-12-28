// The session task list the agent keeps as it works (sections of steps, a plan's checklist first),
// a section of Chat options (session/details.js). The list arrives with the session snapshot; its
// heading shows done/total steps, and in the panel the owner ticks, adds and removes steps (each edit
// reaches the agent with its next step) and reads the History of revisions. It also lists the user
// requests (u7) the list must account for: unfiled ones, and set-aside ones with their reasons, which
// those who can send can bring back. Everyone in the chat sees the list; those who can send in it edit.
import {requestTouchVibration} from '../../components/vibrate/vibrate.js';
import {createExpandList} from '../../components/expand-list/expand-list.js';
import {artifactCard} from './artifacts-chip.js';

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };

/** Requests neither cited by a section or step nor set aside, and the set-aside ones. */
export function requestStates(list, requests) {
  const cited = new Set();
  for (const section of list?.sections || []) {
    for (const id of section.requests || []) cited.add(id);
    for (const step of section.steps || []) for (const id of step.requests || []) cited.add(id);
  }
  const aside = new Map((list?.set_aside || []).map(a => [a.request, a.reason]));
  const unfiled = [], setAside = [];
  for (const item of requests || []) {
    if (cited.has(item.id)) continue;
    if (aside.has(item.id)) setAside.push({...item, reason: aside.get(item.id)});
    else unfiled.push(item);
  }
  return {unfiled, setAside};
}

/** Done and total steps over every section, cancelled steps left out. */
export function taskCounts(list) {
  let done = 0, total = 0;
  for (const section of list?.sections || []) {
    for (const step of section.steps || []) {
      if (step.status === 'cancelled') continue;
      total += 1; if (step.status === 'done') done += 1;
    }
  }
  return {done, total};
}

const planNumber = id => Number(/^plan-(\d+)$/.exec(id)?.[1] || 0);
/** The session's saved plans (artifacts of kind plan), newest first. */
export function planRows(artifacts) {
  return (Array.isArray(artifacts) ? artifacts : [])
    .filter(row => row?.kind === 'plan' && typeof row.id === 'string' && row.id)
    .sort((a, b) => planNumber(b.id) - planNumber(a.id) || (b.created_at || 0) - (a.created_at || 0));
}

/** The plan a set_execution_mode call waiting for approval proposes, as a plan card row, or null. */
export function draftPlan(runs) {
  for (const run of Array.isArray(runs) ? runs : []) {
    const plan = run?.pending?.arguments?.plan;
    if (run.status !== 'waiting_approval' || run.pending.name !== 'set_execution_mode' || !plan || typeof plan !== 'object') continue;
    const text = key => typeof plan[key] === 'string' ? plan[key] : '';
    const steps = (Array.isArray(plan.checklist) ? plan.checklist : []).filter(step => typeof step?.label === 'string');
    const sections = [['Goal', text('goal')], ['Done when', text('criteria')], ['Notes', text('notes')],
      ['Checklist', steps.map((step, i) => (i + 1) + '. [ ] ' + step.label).join('\n')]]
      .filter(([, value]) => value).map(([label, value]) => ({label, value}));
    return {id: 'draft', kind: 'plan', title: text('title') || 'Plan', sections};
  }
  return null;
}

/** Fills a plan row's lazy slot with its card when it opens; a close keeps the card, since the list loads a slot only once. */
export const fillPlanSlot = card => (item, open, slot) => { if (open) slot.replaceChildren(card(item.row)); };

/**
 * The task list's session lifecycle.
 * `session()` names the open chat, `request(path, method, body)` calls the API and
 * `note(text)` reports an error; `canEdit()` says whether the caller may send in the chat
 * (others see the list read-only). `host` and `onChange`: as in artifacts-chip.js.
 */
export function createTasksChip({session = () => '', request, note = () => {}, canEdit = () => true, host, onChange = () => {}} = {}) {
  let state = null, shown = null, view = 'tasks', busy = false, plans = [], draft = null, planKey = '';
  const hasPlans = () => plans.length > 0 || !!draft;
  const path = () => '/sessions/' + encodeURIComponent(session()) + '/tasks';

  function close() { shown?.remove(); shown = null; }

  const fromRead = fresh => ({revision: fresh.revision, list: fresh.list || {sections: []}, requests: fresh.requests || []});
  /** Sends one edit (a section's steps, or `restore` of set-aside requests); a stale revision reloads the list. */
  async function send(body) {
    if (busy || !state) return;
    busy = true;
    try {
      await request(path(), 'POST', {request_id: crypto.randomUUID(), expected_revision: state.revision, ...body});
      state = fromRead(await request(path())); render(); if (shown) open();
    } catch (error) {
      note(error.message);
      try { state = fromRead(await request(path())); render(); if (shown) open(); } catch {}
    } finally { busy = false; }
  }
  const edit = (id, steps) => send({section: {id}, steps});
  function button(cls, text, label, run) {
    const b = el('button', cls, text); b.type = 'button'; if (label) b.setAttribute('aria-label', label);
    b.onclick = e => { e.stopPropagation(); requestTouchVibration(e); run(e); };
    return b;
  }
  const SUB = {open: 'pending', in_progress: 'in-progress', blocked: 'need-help', done: 'completed', cancelled: 'cancelled'};
  /** A section as a expand-list row: its steps become subtasks, outcomes their details. */
  function planTask(section) {
    const steps = section.steps || [];
    const status = section.status === 'done' ? 'completed' : section.status === 'cancelled' ? 'cancelled'
      : steps.some(s => s.status === 'blocked') ? 'need-help'
      : steps.some(s => s.status === 'in_progress' || s.status === 'done') ? 'in-progress' : 'pending';
    const cites = ids => (ids || []).length ? ' (' + ids.join(', ') + ')' : '';
    return {id: section.id, title: section.title, status, section,
      badges: [section.origin === 'user' ? 'Your request' : 'Agent', ...(section.requests || [])],
      description: section.summary, notes: section.notes,
      subtasks: steps.map(step => ({id: step.id, title: step.label + cites(step.requests), status: SUB[step.status] || 'pending', description: step.outcome}))};
  }
  const plan = createExpandList({
    label: 'Session tasks',
    canEdit: task => task.section.status === 'open' && canEdit(),
    onToggle: (task, sub, done) => edit(task.id, [{id: sub.id, status: done ? 'done' : 'open'}]),
    onRemove: (task, sub) => edit(task.id, [{id: sub.id, status: 'cancelled'}]),
    onAdd: (task, label) => { if (label.length < 3) note('A step needs at least 3 characters'); else void edit(task.id, [{label}]); }
  });
  /** A History change line's status, read from its wording ("s2.3 done", "s2 added: …"). */
  const changeStatus = line => /\bdone\b/.test(line) ? 'completed' : /in_progress/.test(line) ? 'in-progress'
    : /\bblocked\b/.test(line) ? 'need-help' : /cancelled|removed/.test(line) ? 'cancelled' : 'pending';
  /** History: each revision a collapsible expand-list row (newest open), its changes as steps. */
  async function historyView(box) {
    try {
      const entries = (await request(path())).history || [];
      if (!entries.length) { box.append(el('p', 'task-history-empty', 'No revisions yet.')); return; }
      const log = createExpandList({label: 'Task list history', defaultOpen: task => task.id === 'r' + entries[0].revision});
      log.update(entries.map(entry => ({
        id: 'r' + entry.revision, title: 'Revision ' + entry.revision, status: 'pending', icon: 'History', pill: false,
        badges: [entry.by === 'user' ? 'You' : 'Agent', entry.updated_at ? new Date(entry.updated_at * 1000).toLocaleString([], {dateStyle: 'short', timeStyle: 'short'}) : ''].filter(Boolean),
        subtasks: (entry.changes || []).map((line, i) => ({id: String(i), title: String(line), status: changeStatus(String(line))}))
      })));
      box.append(log.element);
    } catch (error) { box.append(el('p', 'task-history-empty', error.message)); }
  }
  /** Plan: the draft waiting for approval first, then saved plans newest first; the top one opens. */
  function planView(box) {
    const rows = [...(draft ? [draft] : []), ...plans];
    const list = createExpandList({label: 'Session plans', defaultOpen: task => task.id === rows[0]?.id,
      onExpand: fillPlanSlot(row => artifactCard(row))});
    list.update(rows.map(row => ({id: row.id, title: row.title || 'Plan', row, lazy: true, icon: 'ClipboardList',
      status: row === draft ? 'in-progress' : 'pending', pill: row === draft ? 'Draft' : false,
      badges: row.created_at ? [new Date(row.created_at * 1000).toLocaleString([], {dateStyle: 'short', timeStyle: 'short'})] : []})));
    box.append(list.element);
  }
  /** The requests block: unfiled requests, then set-aside ones with their reasons and Undo. */
  function requestsView() {
    const {unfiled, setAside} = requestStates(state?.list, state?.requests);
    if (!unfiled.length && !setAside.length) return null;
    const block = el('section', 'task-requests'); block.setAttribute('aria-label', 'Your requests');
    const row = (item, detail, action) => {
      const line = el('div', 'task-request');
      const text = el('div', 'task-request-text');
      text.append(el('span', 'task-request-id', item.id), el('span', '', ' ' + item.text));
      if (detail) text.append(el('div', 'task-request-detail', detail));
      line.append(text); if (action) line.append(action);
      return line;
    };
    if (unfiled.length) {
      block.append(el('h3', 'task-requests-head', 'Not in the task list'));
      for (const item of unfiled) block.append(row(item, ''));
    }
    if (setAside.length) {
      block.append(el('h3', 'task-requests-head', 'Set aside'));
      for (const item of setAside) {
        const undo = canEdit() ? button('task-request-undo', 'Undo', 'Put ' + item.id + ' back in the task list', () => void send({restore: [item.id]})) : null;
        block.append(row(item, item.reason, undo));
      }
    }
    return block;
  }
  function open() {
    const box = el('div', 'task-panel'); box.setAttribute('aria-label', 'Session tasks');
    const switcher = el('div', 'task-tabs'); switcher.setAttribute('role', 'tablist');
    if (view === 'plan' && !hasPlans()) view = 'tasks';
    const tabsShown = [['tasks', 'Tasks'], ...(hasPlans() ? [['plan', 'Plan']] : []), ['history', 'History']];
    for (const [id, label] of tabsShown) {
      const tab = button('task-tab', label, '', () => { view = id; open(); });
      tab.setAttribute('role', 'tab'); tab.setAttribute('aria-selected', String(view === id));
      switcher.append(tab);
    }
    box.append(switcher);
    if (view === 'history') void historyView(box);
    else if (view === 'plan') planView(box);
    else {
      const sections = [...(state?.list?.sections || [])].sort((a, b) => (a.status === 'open' ? 0 : 1) - (b.status === 'open' ? 0 : 1));
      plan.update(sections.map(planTask)); if (sections.length) box.append(plan.element);
      const requests = requestsView(); if (requests) box.append(requests);
    }
    shown = box; host.replaceChildren(box);
  }
  function has() {
    const {unfiled, setAside} = requestStates(state?.list, state?.requests);
    return !!(state?.list?.sections?.length || unfiled.length || setAside.length || hasPlans());
  }
  function render() {
    onChange();
    if (!has()) close();
  }
  return {
    /** Takes the session snapshot's task list (`null` when there is none or it is not the caller's). */
    set(value) {
      const next = value && (value.list || value.requests?.length)
        ? {revision: value.revision || 0, list: value.list || {sections: []}, requests: value.requests || []} : null;
      const changed = next?.revision !== state?.revision || next?.requests?.length !== state?.requests?.length;
      state = next; render();
      if (changed && shown && !busy) open();
    },
    /** Takes the session snapshot's artifacts and runs: its saved plans and a draft waiting for approval. */
    setPlans(artifacts, runs) {
      plans = planRows(artifacts); draft = draftPlan(runs);
      const key = JSON.stringify([plans.map(row => [row.id, row.revision]), draft]);
      const changed = key !== planKey; planKey = key;
      render();
      if (changed && shown && !busy && view === 'plan') open();
    },
    disconnect() { state = null; plans = []; draft = null; planKey = ''; close(); render(); },
    /** Draws the task list into `host`. */
    panel() { view = state?.list?.sections?.length || !hasPlans() ? 'tasks' : 'plan'; open(); },
    /** Whether there is anything to list: sections, plans, or requests unfiled or set aside. */
    has,
    /** The count a heading shows: steps done of all steps. */
    summary() {
      if (!state?.list?.sections?.length) return '';
      const {done, total} = taskCounts(state.list);
      return done + '/' + total;
    }
  };
}
