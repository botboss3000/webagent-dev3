'use strict';
// Task IDs on the Builds page. Wherever the page writes the ID of a broker task, in its own words or the broker's, the ID
// becomes a link that opens that task's card, with the session that owns the task in brackets after it. taskLinks() watches
// the page's section for new text, so whatever writes there only has to write the ID. The pure parts come first.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

// Operator tasks carry their provenance at the end of the summary:
// "[origin=claude-code; session=<session name>; session_id=<id>; chat=<claude.ai session>]"; the last one is optional.
// Task IDs and session names come from task summaries; they are rendered as text only.
export function provenance(summary) {
  // A check's record may keep its test numbers under this name; only words are a description.
  const text = typeof summary === 'string' ? summary : '';
  const match = /\s*\[([^\]]*\borigin=[^\]]*)\]\s*$/.exec(text);
  const fields = Object.fromEntries((match?.[1] || '').split(';')
    .map(part => part.split('=')).filter(part => part.length > 1)
    .map(([key, ...value]) => [key.trim(), value.join('=').trim()]));
  // Session names are not stored on the server; fall back to the short session ID.
  const session = fields.session || (fields.session_id ? fields.session_id.slice(0, 8) : '');
  return {text: match ? text.slice(0, match.index) : text, origin: fields.origin || '', session, sessionId: fields.session_id || '', chat: fields.chat || ''};
}

// The session behind a job or task row: {name, href}. A chat of this app opens here. An operator's session (Claude Code,
// Codex, OpenCode) is not a chat of this app: it opens on claude.ai when its task says where, else it has no address.
const OPERATOR = /^(t480|claude-code|codex|opencode)\b/;
export function sessionOf(row) {
  const said = provenance(row?.summary), operator = OPERATOR.test(row?.origin || said.origin);
  const id = row?.session_id || said.sessionId;
  return {name: row?.session_name || row?.session || said.session || String(id || '').slice(0, 8),
    href: operator ? (/^session_\w+$/.test(said.chat) ? 'https://claude.ai/code/' + said.chat : '') : id ? '/app?session_id=' + encodeURIComponent(id) : ''};
}

// Every task the page has read about, by ID, with its session: {name, href}, both '' while unknown. `data` is the broker's
// list answer and `details` the step reads (builds.js).
export function taskOwners(data = {}, details = []) {
  const owners = new Map(), rows = value => (Array.isArray(value) ? value : []).filter(Boolean);
  const add = (task, {name = '', href = ''} = {}) => {
    if (typeof task !== 'string' || !task) return;
    const known = owners.get(task) || {name: '', href: ''};
    // The first row that names the session wins; an address counts only for the same session.
    if (!known.name) Object.assign(known, {name, href}); else if (!known.href && known.name === name) known.href = href;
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
  // Another task of the same session can say where it opens, unless two sessions share the name.
  const places = new Map();
  for (const {name, href} of owners.values()) if (name && href) places.set(name, places.has(name) && places.get(name) !== href ? '' : href);
  for (const owner of owners.values()) if (!owner.href) owner.href = places.get(owner.name) || '';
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
// A session's name: a link where it has an address, else plain text.
export function sessionNode({name, href}) {
  const node = document.createElement(href ? 'a' : 'span');
  node.className = href ? 'tp-session-link' : 'tp-session';
  node.textContent = name;
  if (href) {
    node.href = href;
    node.title = 'Open session';
    if (/^https:/.test(href)) { node.target = '_blank'; node.rel = 'noopener'; }
  }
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
    owner: id => owners.get(id) || {name: '', href: ''},
    flush() { read(observer.takeRecords()); },
    destroy() { observer.disconnect(); panel.removeEventListener('click', press); },
  };
}
