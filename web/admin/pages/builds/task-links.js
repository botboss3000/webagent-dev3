'use strict';
// Task IDs on the Builds page. Wherever the page writes the ID of a broker task, in its own words or the broker's, the ID
// becomes a link that opens that task's card, with the session that owns the task in brackets after it. taskLinks() watches
// the page's section for new text, so whatever writes there only has to write the ID. The pure parts come first.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {openPopover} from '../../../components/popover/popover.js';
import {tipAnchor} from '../../../components/tooltip/tooltip.js';
import {icon} from '../../../components/icon/icon.js';

// Operator tasks carry their provenance in the summary, at its end or its start:
// "[origin=claude-code; session=<session name>; session_id=<id>; chat=<claude.ai session>]"; the last one is optional.
// Task IDs and session names come from task summaries; they are rendered as text only.
export function provenance(summary) {
  // A check's record may keep its test numbers under this name; only words are a description.
  const text = typeof summary === 'string' ? summary : '';
  const match = /\s*\[([^\]]*\borigin=[^\]]*)\]\s*/.exec(text);
  const fields = Object.fromEntries((match?.[1] || '').split(';')
    .map(part => part.split('=')).filter(part => part.length > 1)
    .map(([key, ...value]) => [key.trim(), value.join('=').trim()]));
  // Session names are not stored on the server; fall back to the short session ID.
  const session = fields.session || (fields.session_id ? fields.session_id.slice(0, 8) : '');
  return {text: match ? (text.slice(0, match.index) + ' ' + text.slice(match.index + match[0].length)).trim() : text, origin: fields.origin || '', session, sessionId: fields.session_id || '', chat: fields.chat || ''};
}

// The session behind a job or task row: {name, href, id, harness}. A chat of this app opens here. An operator's session (Claude
// Code, Codex, OpenCode) is not a chat of this app: it opens on claude.ai when its task says where, else it has no address.
// The broker sends a job's `provenance`, the bracketed part of its task's summary.
const OPERATOR = /^(t480|claude-code|codex|opencode|capy)\b/;
const HARNESS = {'claude-code': 'Claude Code', codex: 'Codex', opencode: 'OpenCode', capy: 'Capy'};
export function sessionOf(row) {
  const said = provenance(row?.provenance || row?.summary), operator = OPERATOR.test(row?.origin || said.origin);
  const id = String((operator ? said.sessionId || row?.session_id : row?.session_id || said.sessionId) || '');
  // What the task's session said of itself (`buildctl session-details`) comes before its summary.
  const told = operator && row?.session_details || {}, program = told.harness || said.origin, address = told.link ?? (/^session_\w+$/.test(said.chat) ? 'https://claude.ai/code/' + said.chat : '');
  const runs = HARNESS[program] || program || 'Outside the app';
  return {name: row?.session_name || row?.session || said.session || id.slice(0, 8),
    href: operator ? (/^https:\/\/[\w.-]+\/[^\s@]+$/.test(address) ? address : '') : id ? '/app?session_id=' + encodeURIComponent(id) : '', id: told.id || id,
    harness: operator ? (told.computer ? told.computer + ': ' : '') + runs : id ? 'This app' : ''};
}
// The builds inside a merged build or shared check, with the session of each: [{task, session}].
export const membersOf = row => (Array.isArray(row?.session_members) ? row.session_members : []).filter(Boolean)
  .map(member => ({task: member.task_id || String(member.job_id || '').slice(0, 8), session: sessionOf(member)}));

// Every task the page has read about, by ID, with its session (sessionOf), each part '' while unknown. `data` is the broker's
// list answer and `details` the step reads (builds.js).
export function taskOwners(data = {}, details = []) {
  const owners = new Map(), rows = value => (Array.isArray(value) ? value : []).filter(Boolean);
  const NOBODY = {name: '', href: '', id: '', harness: ''};
  const add = (task, session = {}) => {
    if (typeof task !== 'string' || !task) return;
    const known = owners.get(task) || {...NOBODY};
    // The first row that names the session wins; its other parts count only for the same session.
    if (!known.name) Object.assign(known, NOBODY, session);
    else if (known.name === session.name) for (const key of ['href', 'id', 'harness']) known[key] ||= session[key] || '';
    owners.set(task, known);
  };
  for (const job of [...rows(data.jobs), ...rows(data.older), ...rows(data.leftovers)]) add(job.task_id, sessionOf(job));
  for (const task of rows(data.scheduler?.tasks)) add(task.label, sessionOf(task));
  for (const task of rows(data.scheduler?.legacy)) add(task.task_id);
  for (const row of rows(data.archived_tasks)) { add(row.task, sessionOf(row)); add(row.restored_as); }
  for (const item of [...rows(data.steward?.open), ...rows(data.steward?.recent_closed)]) { add(item.task, {name: item.task_session || ''}); add(item.fix_task); }
  // A note's session is its author's, who writes from the first task.
  for (const note of rows(data.board?.notes)) { add(note.from_task, {name: note.session || ''}); add(note.to_task); }
  for (const detail of details) for (const job of rows(detail?.task?.jobs)) {
    const read = job.snapshot || {}, more = read.detail || {};
    for (const other of [read.queue?.blocker, more.waiting?.behind, ...rows(read.queued_behind), ...rows(more.merge?.members)]) add(other?.task_id, {name: other?.session || ''});
    add(more.totals?.resource_wait?.behind_task);
  }
  // Another task of the same session can fill in the rest, unless two sessions share the name.
  for (const key of ['href', 'id', 'harness']) {
    const said = new Map();
    for (const owner of owners.values()) if (owner.name && owner[key]) said.set(owner.name, said.has(owner.name) && said.get(owner.name) !== owner[key] ? '' : owner[key]);
    for (const owner of owners.values()) owner[key] ||= said.get(owner.name) || '';
  }
  return owners;
}

// A text cut at its task IDs: strings, {task} for an ID and {session, task} for the name of its owner. A session the text
// names itself is used where it stands, otherwise it is added in brackets; bare(id) leaves it out.
const WORD = /[A-Za-z0-9](?:[\w.-]*[A-Za-z0-9])?/g;
export function taskParts(text, owners, bare = () => false) {
  const parts = [];
  let from = 0;
  const put = value => { if (value) parts.push(value); };
  for (const match of text.matchAll(WORD)) {
    const id = match[0], at = match.index, end = at + id.length;
    // Part of a session name already used, or of a file path.
    if (at < from || text[at - 1] === '/' || text[end] === '/') continue;
    const named = /\btask:? $/i.test(text.slice(0, at)), plain = !/[\d_.-]/.test(id);
    // An ID that is an ordinary word counts only where the text calls it a task. One the page has not read about does too.
    if (owners.has(id) ? plain && !named && text.trim() !== id : !(named && /[a-z0-9]-[a-z0-9]/.test(id))) continue;
    const name = bare(id) ? '' : owners.get(id)?.name || '';
    let lead = text.slice(from, at);
    from = end;
    if (!name) { put(lead); put({task: id}); continue; }
    const near = text.slice(end, end + 60 + name.length), said = near.indexOf(name);
    const between = said < 0 ? '' : near.slice(0, said);
    if (said >= 0 && ![...between.matchAll(WORD)].some(([word]) => owners.has(word))) {
      put(lead); put({task: id}); put(between); put({session: name, task: id});
      from = end + said + name.length;
      continue;
    }
    // "(task x)" would put brackets inside brackets.
    if (lead.endsWith(' (task ') && text[end] === ')') { lead = lead.slice(0, -7) + ', task '; from++; }
    put(lead); put({task: id}); put(' ('); put({session: name, task: id}); put(')');
  }
  put(text.slice(from));
  return parts;
}

// ── On the page ──
const make = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
};
function openLink(node, href) {
  node.href = href;
  if (/^https:/.test(href)) { node.target = '_blank'; node.rel = 'noopener'; }
}
// What is known of a session: its name and full ID, both opening it, a copy button beside the ID, and where it runs.
// Without an address the name and the ID say so when pointed at or pressed.
const NO_LINK = 'No link to this session was recorded.';
export function sessionPanel({name, href, id, harness}) {
  const root = make('div', 'session-panel'), facts = make('dl');
  const way = (text, className) => {
    const node = make(href ? 'a' : 'span', className + (href ? ' session-panel-link' : ''), text);
    if (!href) return tipAnchor(node, NO_LINK);
    openLink(node, href);
    node.title = harness === 'This app' ? 'Open this chat' : 'Open this session';
    return node;
  };
  const fact = (term, ...parts) => { const said = make('dd'); said.append(...parts); facts.append(make('dt', '', term), said); };
  const heading = make('strong');
  heading.append(way(name, 'session-panel-name'));
  root.append(heading, facts);
  fact('Runs in', harness || 'Not known');
  if (!id) { fact('Session ID', 'Not known'); return root; }
  const copy = make('button', 'session-panel-copy'), done = make('span', 'session-panel-copied');
  copy.type = 'button';
  copy.title = 'Copy the session ID';
  copy.setAttribute('aria-label', copy.title);
  copy.innerHTML = icon('copy');
  done.setAttribute('role', 'status');
  copy.addEventListener('click', async event => {
    requestTouchVibration(event);
    try { await navigator.clipboard.writeText(id); done.textContent = 'Copied'; } catch { done.textContent = 'Not copied: select the ID'; }
  });
  fact('Session ID', way(id, 'session-panel-id'), copy, done);
  return root;
}
// A session's name: pressing it shows its details. With an address it is also a link, which a new tab can open directly.
export function sessionNode(session) {
  const {name, href} = session, node = make(href ? 'a' : 'span', href ? 'tp-session-link' : 'tp-session', name);
  if (href) openLink(node, href); else node.tabIndex = 0;
  node.setAttribute('role', 'button');
  node.setAttribute('aria-haspopup', 'dialog');
  node.title = 'Session details';
  const show = event => {
    if (event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    event.stopPropagation();
    requestTouchVibration(event);
    openPopover({anchor: node, content: sessionPanel(session), label: 'Session ' + name, placement: 'auto', width: 340});
  };
  node.addEventListener('click', show);
  node.addEventListener('keydown', event => { if (event.key === ' ' || event.key === 'Enter' && !href) show(event); });
  return node;
}

// No links inside another control, in a card's own strip, in a name that is one already, or in the words about a task without a card.
const SKIP = 'a,button,summary,select,textarea,.bc-strip,.tp-session,.build-missing';
// Text that is quoted or copied as it is: its IDs are links, and nothing is added to it.
const EXACT = 'pre,code,.build-archived-sentence';

// Turns the task IDs in `panel` into links, now and whenever text is added. `open(id)` opens a task's card. A card
// (`data-task-id`) does not link to itself. update() takes what the page has read; flush() does the waiting work at once.
export function taskLinks(panel, open) {
  let owners = new Map();
  function link(text) {
    const parent = text.parentElement;
    if (!parent || !panel.contains(parent) || parent.closest(SKIP)) return;
    const own = parent.closest('.task-panel')?.dataset.taskId, exact = parent.closest(EXACT);
    const parts = taskParts(text.data, owners, id => Boolean(exact) || id === own);
    if (!parts.some(part => part.task && part.task !== own)) return;
    text.replaceWith(...parts.map(part => {
      if (typeof part === 'string') return part;
      if (part.session) return sessionNode(owners.get(part.task));
      if (part.task === own) return part.task;
      const node = document.createElement('a');
      node.className = 'task-link';
      node.dataset.taskId = node.textContent = part.task;
      node.href = '/app?tab=builds&task_id=' + encodeURIComponent(part.task);
      node.title = 'Open this task’s card';
      return node;
    }));
  }
  function read(records) {
    for (const {addedNodes} of records) for (const node of addedNodes) {
      if (!node.isConnected) continue;
      if (node.nodeType === Node.TEXT_NODE) { link(node); continue; }
      const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT), texts = [];
      while (walker.nextNode()) texts.push(walker.currentNode);
      texts.forEach(link);
    }
    // The links just made are no news.
    observer.takeRecords();
  }
  const observer = new MutationObserver(read);
  observer.observe(panel, {childList: true, subtree: true});
  const press = event => {
    const node = event.target.closest?.('a.task-link');
    // A new tab or window is the browser's own; the address works there too.
    if (!node || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    requestTouchVibration(event);
    open(node.dataset.taskId);
  };
  panel.addEventListener('click', press);
  return {
    update(data, details) { owners = taskOwners(data, details); },
    owner: id => owners.get(id) || {name: '', href: '', id: '', harness: ''},
    flush() { read(observer.takeRecords()); },
    destroy() { observer.disconnect(); panel.removeEventListener('click', press); },
  };
}
