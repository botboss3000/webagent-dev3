// Rows of a builder chat's build auditors: role, state or verdict word, and a link to the auditor chat.
import { auditorLink } from './auditor-link.js';

const VERDICTS = { pass: 'passed', revise: 'changes requested', ask: 'asked you', stop: 'stopped' };
const ROLES = { prebuild: 'Pre-build auditor', postbuild: 'Post-build auditor', second: 'Second auditor' };

// The words a row shows: running while the auditor works, then its verdict, or timed out.
export function launchState(row) {
  if (row?.verdict) return VERDICTS[row.verdict] || String(row.verdict);
  if (row?.status === 'timed_out' || row?.status === 'expired') return 'timed out';
  return row?.status === 'launched' ? 'running' : String(row?.status || 'waiting');
}

// Whether any auditor is still working, so the rows keep refreshing.
export function anyRunning(rows) {
  return Array.isArray(rows) && rows.some((row) => row?.status === 'launched' && !row.verdict);
}

// The owner's auditor rows of a chat; a refusal or a failed read is an empty list.
export async function readAuditLaunches(sessionId, fetchFn = fetch) {
  try {
    const response = await fetchFn('/api/v3/sessions/' + encodeURIComponent(sessionId) + '/audit-launches', { credentials: 'same-origin' });
    if (!response.ok) return [];
    const body = await response.json();
    return Array.isArray(body?.launches) ? body.launches : [];
  } catch {
    return [];
  }
}

// One auditor row: its role, state and the Open auditor chat link.
export function auditLaunchRow(row, doc = document) {
  const node = doc.createElement('div');
  node.className = 'v3-audit-launch';
  const label = doc.createElement('small');
  label.textContent = (ROLES[row.role] || 'Auditor') + ' · ' + launchState(row);
  node.append(label);
  const link = auditorLink({ auditor_session_id: row.session_id }, doc);
  if (link) node.append(link);
  return node;
}

// Draws the rows into `box` and rereads them every 30 seconds while an auditor runs; returns a stop function.
export function watchAuditLaunches({ box, sessionId, fetchFn = fetch, delay = 30000 }) {
  let timer = null;
  let stopped = false;
  const load = async () => {
    const rows = await readAuditLaunches(sessionId, fetchFn);
    if (stopped) return;
    box.replaceChildren(...rows.map((row) => auditLaunchRow(row)));
    if (anyRunning(rows)) timer = setTimeout(load, delay);
  };
  load();
  return () => { stopped = true; clearTimeout(timer); };
}
