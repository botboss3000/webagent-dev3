// Improvements: the Chat options section for the session's improvement reports
// (docs/improvement-reports.md), the friction the app recorded from the agent's tool calls
// and how the agent drafted and settled each. Read-only: the agent settles reports with
// improvement_write. The list comes from GET /sessions/{id}/improvements, loaded when the
// chat opens and after each agent reply. Reports exist only for administrators' runs.
import {createExpandList} from '../../components/expand-list/expand-list.js';

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
const STATUS = {detected: 'pending', drafted: 'in-progress', settled: 'completed'};
const NOTE = {proposed: 'Spec', expected: 'Why', duplicate: 'Covered by'};

/** One report as an expand-list row: its draft as the description, outcome and evidence as steps. */
export function reportRow(report) {
  const subtasks = [];
  if (report.outcome) subtasks.push({id: 'outcome', title: (NOTE[report.outcome] || 'Note') + ': ' + (report.note || '—'), status: 'completed'});
  (report.evidence || []).forEach((line, i) => subtasks.push({id: 'e' + i, title: String(line), status: 'pending'}));
  return {
    id: report.id,
    title: report.id + ' ' + (report.tool ? report.tool + ': ' : '') + report.kind,
    status: STATUS[report.status] || 'pending',
    pill: report.outcome || report.status,
    badges: [report.count > 1 ? report.count + ' times' : '', report.section || ''].filter(Boolean),
    description: report.draft || (report.status === 'detected' ? 'No draft yet.' : ''),
    subtasks,
  };
}

/** The section's provider for details.js: `session()` names the open chat, `request` calls the API. */
export function createImprovementsChip({session = () => '', request, host, onChange = () => {}} = {}) {
  let data = {reports: [], settled: 0, total: 0}, loading = 0, shown = false;
  const list = createExpandList({label: 'Improvement reports'});
  function draw() {
    if (!shown) return;
    const box = el('div', 'task-panel improvements-panel');
    box.setAttribute('aria-label', 'Improvement reports');
    list.update(data.reports.map(reportRow));
    if (data.reports.length) box.append(list.element);
    else box.append(el('p', 'task-history-empty', 'No improvement reports in this chat.'));
    host.replaceChildren(box);
  }
  async function refresh() {
    const id = session(), ticket = ++loading;
    if (!id) return;
    try {
      const fresh = await request('/sessions/' + encodeURIComponent(id) + '/improvements');
      if (ticket !== loading || id !== session()) return;
      data = {reports: fresh.reports || [], settled: fresh.settled || 0, total: fresh.total || 0};
      draw(); onChange();
    } catch { /* Kept as it was; the next reply retries. */ }
  }
  return {
    refresh,
    disconnect() { loading++; shown = false; data = {reports: [], settled: 0, total: 0}; onChange(); },
    /** Draws the reports into `host`, then reloads them. */
    panel() { shown = true; draw(); void refresh(); },
    has: () => data.total > 0,
    /** The count a heading shows: settled of all reports. */
    summary: () => (data.total ? data.settled + '/' + data.total : ''),
  };
}
