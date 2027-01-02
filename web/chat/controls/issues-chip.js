// Issues: the Chat options section for the issue tracker entries tied to this chat
// (docs/issue-reporting.md): entries the agent filed here and friction the app detected in
// its runs. Read-only; the full tracker is the Issues admin page. The list comes from
// GET /sessions/{id}/tracker (administrators only), loaded when the chat opens and after
// each agent reply.
import {createExpandList} from '../../components/expand-list/expand-list.js';
import {administratorRead} from '../core/administrator.js';

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
const STATUS = {open: 'pending', in_progress: 'in-progress', unverified: 'need-help', resolved: 'completed', wontfix: 'completed', duplicate: 'completed'};
const CLOSED = new Set(['resolved', 'wontfix', 'duplicate']);

/** One tracker entry as an expand-list row. */
export function entryRow(entry) {
  return {
    id: String(entry.entry),
    title: '#' + entry.entry + ' ' + entry.title,
    status: STATUS[entry.status] || 'pending',
    pill: entry.status.replace('_', ' '),
    badges: [entry.kind, entry.feature, entry.here > 1 ? entry.here + ' times here' : '',
      entry.occurrences > entry.here ? entry.occurrences + ' in all' : ''].filter(Boolean),
    description: '',
    subtasks: [],
  };
}

/** The section's provider for details.js: `session()` names the open chat, `request` calls the API, `allowed()` says whether this person may read the tracker. */
export function createIssuesChip({session = () => '', request, host, onChange = () => {}, allowed = administratorRead} = {}) {
  let entries = [], loading = 0, shown = false;
  const list = createExpandList({label: 'Issues'});
  function draw() {
    if (!shown) return;
    const box = el('div', 'task-panel issues-panel');
    box.setAttribute('aria-label', 'Issues');
    list.update(entries.map(entryRow));
    if (entries.length) box.append(list.element);
    else box.append(el('p', 'task-history-empty', 'No issues filed from this chat.'));
    const link = el('a', 'issues-panel-link', 'Open the issues tracker');
    link.href = '/app?tab=app&appView=issues';
    box.append(link);
    host.replaceChildren(box);
  }
  async function refresh() {
    const id = session(), ticket = ++loading;
    if (!id) return;
    try {
      if (!await allowed() || ticket !== loading) return;
      const fresh = await request('/sessions/' + encodeURIComponent(id) + '/tracker');
      if (ticket !== loading || id !== session()) return;
      entries = fresh.entries || [];
      draw(); onChange();
    } catch { /* Kept as it was; the next reply retries. */ }
  }
  return {
    refresh,
    disconnect() { loading++; shown = false; entries = []; onChange(); },
    /** Draws the entries into `host`, then reloads them. */
    panel() { shown = true; draw(); void refresh(); },
    has: () => entries.length > 0,
    /** The count a heading shows: closed of all entries. */
    summary: () => (entries.length ? entries.filter((entry) => CLOSED.has(entry.status)).length + '/' + entries.length : ''),
  };
}
