// App → Performance tracker: how the in-app builder agents and the build auditors perform
// (docs/build-audit.md, "Performance tracker"). Every number is counted by the build broker
// from its audit store; the summary is written by an auditor agent from those numbers.
// Data: GET /admin/performance?window_days=N, POST /admin/performance/summary.
import { el, request, button } from '../users/support.js';

const WINDOWS = [7, 30, 90, 365];
const STORAGE_KEY = 'webagent.performance.windowDays';
const date = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString(undefined, {dateStyle: 'medium', timeStyle: 'short'}) : '');
const short = (id) => (id ? String(id).slice(0, 8) : '—');

/** One table in a horizontally scrolling frame; cells are text. */
function table(columns, rows, empty) {
  const wrap = el('div', 'dt-wrap');
  const grid = el('table', 'dt-table');
  const head = el('tr');
  for (const [label] of columns) head.append(el('th', 'pt-th', label));
  grid.append(head);
  if (!rows.length) {
    const row = el('tr');
    const cell = el('td', 'dt-empty', empty);
    cell.colSpan = columns.length;
    row.append(cell);
    grid.append(row);
  }
  for (const item of rows) {
    const row = el('tr');
    for (const [, value] of columns) {
      const shown = value(item);
      row.append(el('td', '', shown == null || shown === '' ? '—' : String(shown)));
    }
    grid.append(row);
  }
  wrap.append(grid);
  return wrap;
}

/** A row of number tiles. */
function tiles(items) {
  const row = el('div', 'pt-tiles');
  for (const [label, value, hint] of items) {
    const tile = el('div', 'pt-tile');
    tile.append(el('span', 'pt-tile-value', String(value ?? 0)), el('span', 'pt-tile-label', label));
    if (hint) tile.title = hint;
    row.append(tile);
  }
  return row;
}

function section(title, hint) {
  const box = el('section', 'pt-section');
  box.append(el('h3', 'pt-title', title));
  if (hint) box.append(el('p', 'ac-hint', hint));
  return box;
}

const pct = (part, whole) => (whole ? Math.round((part / whole) * 100) + '%' : '—');

/** The latest summary chat's last reply, or null while it is still being written. */
async function summaryText(sessionId) {
  const response = await fetch('/api/v3/sessions/' + encodeURIComponent(sessionId), {credentials: 'same-origin', cache: 'no-store'});
  if (!response.ok) return null;
  const snapshot = await response.json();
  const replies = (snapshot.messages || []).filter((message) => message.role === 'assistant' && message.content);
  return replies.length ? replies[replies.length - 1].content : null;
}

/** Mount the page in `host`. */
export async function mountPerformance(host) {
  let days = 30;
  try {
    const stored = Number(localStorage.getItem(STORAGE_KEY));
    if (WINDOWS.includes(stored)) days = stored;
  } catch { /* storage may be blocked */ }
  let timer = null;
  host.replaceChildren(
    el('h2', '', 'Performance tracker'),
    el('p', 'ac-hint', 'How the builder agents and the build auditors perform. Every number is counted from the build audit records; the summary is written by an auditor agent from those numbers.'));
  const controls = el('div', 'pt-controls');
  const choose = el('select', 'ac-input pt-window');
  choose.setAttribute('aria-label', 'Time window');
  for (const value of WINDOWS) {
    const option = el('option', '', 'Last ' + value + ' days');
    option.value = String(value);
    choose.append(option);
  }
  choose.value = String(days);
  const refresh = button('Refresh', () => load());
  controls.append(choose, refresh);
  const status = el('p', 'members-loading', 'Loading…');
  status.setAttribute('role', 'status');
  const body = el('div', 'pt-body');
  host.append(controls, status, body);
  choose.onchange = () => { days = Number(choose.value); try { localStorage.setItem(STORAGE_KEY, String(days)); } catch { /* storage may be blocked */ } load(); };

  async function showSummary(box, summary) {
    clearTimeout(timer);
    const text = el('div', 'pt-summary-text');
    box.append(text);
    if (!summary) {
      text.textContent = 'No summary for this window yet.';
      return;
    }
    const link = el('a', 'pt-link', 'Open the summary chat');
    link.href = '/app?session_id=' + encodeURIComponent(summary.session_id);
    box.append(el('p', 'ac-hint', 'Written ' + date(summary.created_at) + '.'), link);
    const poll = async () => {
      const written = await summaryText(summary.session_id).catch(() => null);
      if (written) { text.textContent = written; return; }
      text.textContent = 'The summary is being written…';
      if (host.isConnected) timer = setTimeout(poll, 4000);
    };
    await poll();
  }

  async function load() {
    clearTimeout(timer);
    status.textContent = 'Loading…';
    refresh.disabled = true;
    try {
      const data = await request('/admin/performance?window_days=' + days);
      status.textContent = '';
      render(data);
    } catch (error) {
      status.textContent = error.message;
    } finally {
      refresh.disabled = false;
    }
  }

  function render(data) {
    const totals = data.totals || {};
    const problems = data.problems || {};
    const tests = data.tests || {};
    const reviewed = (tests.adequate || 0) + (tests.weak || 0) + (tests.missing || 0) + (tests['not needed'] || 0);
    const overview = section('Overview', 'Counted over the last ' + data.window_days + ' days.');
    overview.append(tiles([
      ['Audits', totals.audits],
      ['Complete', (totals.states || {}).complete || 0],
      ['Problems found', problems.total, 'Criteria an auditor found not met or partly met'],
      ['Fixed by builder', totals.resolved_by_builder, 'Criteria found not met that a later verdict found met'],
      ['Open audit cards', totals.cards_open],
      ['User overrides', totals.user_overrides],
      ['Bugs after pass', totals.bugs_after_pass],
    ]));

    const sorts = section('Problems', 'Each not-met finding by its root cause: fixable with better guidance or tools, a model limitation, or the auditor being wrong.');
    sorts.append(tiles([
      ['Fixable', problems.fixable],
      ['Model limitation', problems.model_limitation],
      ['Auditor false positive', problems.auditor_false_positive],
      ['No cause given', problems.unclassified],
    ]));
    const areas = Object.entries(problems.by_area || {}).sort((a, b) => b[1] - a[1]);
    sorts.append(table([['Area', (row) => row[0]], ['Problems', (row) => row[1]]], areas, 'No problem areas recorded.'));

    const testBox = section('Tests', 'The auditors review the tests behind every criterion.');
    testBox.append(tiles([
      ['Adequate', tests.adequate, pct(tests.adequate || 0, reviewed) + ' of reviewed'],
      ['Weak', tests.weak],
      ['Missing', tests.missing],
      ['Not needed', tests['not needed']],
      ['Not reviewed', tests.unreviewed, 'Findings from before test reviews began'],
      ['Test cases asked for', tests.missing_cases],
    ]));

    const builders = section('Builders', 'One row per builder chat, with its agent and model.');
    builders.append(table([
      ['Chat', (row) => short(row.session_id)],
      ['Agent', (row) => row.agent_id],
      ['Model', (row) => row.model],
      ['Audits', (row) => row.audits],
      ['Complete', (row) => row.complete],
      ['Stopped', (row) => row.stopped],
      ['Problems', (row) => row.not_met],
      ['Fix rounds', (row) => row.fix_rounds],
      ['Tests missing', (row) => row.tests_missing],
      ['Cards', (row) => row.cards],
      ['Evidence', (row) => row.evidence_given],
    ], data.builders || [], 'No builder audits in this window.'));

    const auditors = section('Auditors', 'One row per auditor role and model. Missed: criteria it called met that a later stage found not met.');
    auditors.append(table([
      ['Role', (row) => row.role],
      ['Model', (row) => row.model],
      ['Verdicts', (row) => row.verdict_count],
      ['Pass', (row) => row.verdicts?.pass],
      ['Revise', (row) => row.verdicts?.revise],
      ['Ask', (row) => row.verdicts?.ask],
      ['Stop', (row) => row.verdicts?.stop],
      ['Timeouts', (row) => row.timeouts],
      ['Median seconds', (row) => row.median_seconds],
      ['Missed', (row) => row.missed_by_later_stage],
      ['Tests weak or missing', (row) => (row.tests?.weak || 0) + (row.tests?.missing || 0)],
    ], data.auditors || [], 'No auditor verdicts in this window.'));

    const recent = section('Recent audits');
    recent.append(table([
      ['Started', (row) => date(row.created_at)],
      ['Task', (row) => row.task_id],
      ['Tier', (row) => row.tier],
      ['State', (row) => row.state.replace('_', ' ')],
      ['Verdicts', (row) => row.verdicts.join(', ')],
      ['Problems', (row) => row.problems],
      ['Tests missing', (row) => row.tests_missing],
      ['Fix rounds', (row) => row.fix_rounds],
    ], data.audits || [], 'No audits in this window.'));

    const scout = data.scout || {};
    const scoutBox = section('Scout', 'Focused reads, logs and locate calls narrowed by Scout (counted by the app, not the build broker).');
    scoutBox.append(tiles([
      ['Calls', scout.calls],
      ['Narrowed', scout.narrowed, pct(scout.narrowed || 0, scout.calls) + ' of calls'],
      ['KB read', Math.round((scout.source_bytes || 0) / 1024), 'Whole text Scout read'],
      ['KB to agent', Math.round((scout.kept_bytes || 0) / 1024), 'What reached the agent'],
    ]));
    scoutBox.append(table([
      ['Tool', (row) => row.tool],
      ['Picked by', (row) => row.picked_by],
      ['Calls', (row) => row.calls],
      ['Average ms', (row) => row.average_ms],
      ['Lines kept', (row) => row.kept_lines + ' of ' + row.total_lines],
      ['Bytes kept', (row) => pct(row.kept_bytes, row.source_bytes)],
    ], scout.rows || [], 'No Scout calls in this window.'));

    const plus = data.auto_plus || {};
    const plusBox = section('Auto-plus', 'When chats would have moved up to the stronger Auto-plus model after repeated failures, and how those moves would have ended. Measured without moving (docs/auto-plus.md); counted by the app.');
    plusBox.append(tiles([
      ['Would move up', plus.would_move_up],
      ['Near repeats', plus.near_repeats, pct(plus.near_repeats || 0, plus.error_triggers) + ' of error triggers: the repeated error differed in detail'],
      ['Ended early', plus.ended_early, pct(plus.ended_early || 0, plus.would_move_up) + ' of moves: the step succeeded within one model call'],
      ['Ended by success', plus.ended_by_success],
      ['Ended by call limit', plus.ended_by_call_limit],
      ['Step not tried again', plus.ended_untried, pct(plus.ended_untried || 0, plus.would_move_up) + ' of moves: the calls went to other work'],
      ['Would stop', plus.would_stop, 'The task used its moves, or the chat its moves this hour'],
    ]));
    plusBox.append(table([
      ['Measured', (row) => row.kind.replaceAll('_', ' ')],
      ['Trigger', (row) => row.trigger],
      ['Outcome', (row) => row.outcome.replaceAll('_', ' ')],
      ['Count', (row) => row.count],
      ['Average calls', (row) => (row.kind === 'would_end' ? row.average_calls : '')],
    ], plus.rows || [], 'No Auto-plus measurements in this window.'));
    plusBox.append(table([
      ['Triggering tool', (row) => row.name],
      ['Moves', (row) => row.count],
    ], plus.tools || [], 'No moves in this window.'));
    plusBox.append(table([
      ['Error class', (row) => row.name],
      ['Moves', (row) => row.count],
    ], (plus.classes || []).filter((row) => row.name), 'No repeated error classes in this window.'));

    const summary = section('Summary', 'Written by an auditor agent from the numbers above. Writing a new one starts a chat with that agent.');
    const write = button('Write summary', async () => {
      write.disabled = true;
      status.textContent = 'Starting the summary chat…';
      try {
        const started = await request('/admin/performance/summary', 'POST', {window_days: days});
        status.textContent = '';
        summary.querySelectorAll('.pt-summary-text, .pt-link, .ac-hint + .ac-hint').forEach((node) => node.remove());
        await showSummary(summary, {...started.summary, session_id: started.session_id});
      } catch (error) {
        status.textContent = error.message;
      } finally {
        write.disabled = false;
      }
    });
    summary.append(write);
    body.replaceChildren(overview, sorts, testBox, builders, auditors, recent, scoutBox, plusBox, summary);
    showSummary(summary, data.summary);
  }

  await load();
}
