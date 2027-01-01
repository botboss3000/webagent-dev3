// App → Performance Tracker: how the in-app builder agents and the build auditors perform
// (docs/build-audit.md, "Performance Tracker"). Every number is counted by the build broker
// from its audit store; the summary is written by an auditor agent from those numbers.
// Data: GET /admin/performance?window_days=N, POST /admin/performance/summary.
import { el, request, button } from '../users/support.js';
import { readAuditor } from '../builds/auditor-setting.js';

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
    for (const [label, value] of columns) {
      const shown = value(item);
      const cell = el('td', '', shown == null || shown === '' ? '—' : String(shown));
      // The phone layout of a stacked table (.dt-stack) shows the column name beside each value.
      cell.dataset.label = label;
      row.append(cell);
    }
    grid.append(row);
  }
  wrap.append(grid);
  return wrap;
}

/** A row of number tiles. */
function tiles(items) {
  const row = el('div', 'pt-tiles grid grid-narrow');
  for (const [label, value, hint] of items) {
    const tile = el('div', 'pt-tile card card-number');
    tile.append(el('span', 'pt-tile-value card-value', String(value ?? 0)), el('span', 'pt-tile-label card-label', label));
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
/** Seconds in words; null when nothing was measured. */
const spell = (value) => (value == null ? null : value < 90 ? Math.round(value) + ' s' : (value / 60).toFixed(1) + ' min');
/** In place of numbers the broker does not send: missing is never 0. */
const notMeasured = () => el('p', 'ac-hint', 'Not measured: the build broker sent no such numbers.');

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
    el('h2', '', 'Performance Tracker'),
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
      // The build-audit setting only adds a line under Blocking audits; without it the page still shows.
      const [data, setting] = await Promise.all([
        request('/admin/performance?window_days=' + days),
        request('/admin/configuration/build_audit').catch(() => null),
      ]);
      status.textContent = '';
      render(data, setting?.config ? readAuditor(setting.config).mode : null);
    } catch (error) {
      status.textContent = error.message;
    } finally {
      refresh.disabled = false;
    }
  }

  function render(data, auditMode) {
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
      ['Overruled by the user', totals.user_overrides, 'Questions about a finding answered with Proceed anyway'],
      ['Bugs after pass', totals.bugs_after_pass],
    ]));

    // Report only: the broker lists only outcomes that occurred, so a missing one inside it is a real 0.
    const reportBox = section('Report-only results', 'Verdicts of the report-only auditor, which never holds a release.');
    const report = data.report_only;
    if (report == null) reportBox.append(notMeasured());
    else {
      const judged = (report.pass || 0) + (report.revise || 0) + (report.ask || 0) + (report.stop || 0);
      const share = (value) => pct(value || 0, judged) + ' of those judged';
      reportBox.append(tiles([
        ['Audits', Object.values(report).reduce((sum, value) => sum + (Number(value) || 0), 0)],
        ['Passed', report.pass || 0, share(report.pass)],
        ['Would be sent back', report.revise || 0, share(report.revise)],
        ['Question for the user', report.ask || 0],
        ['Stop', report.stop || 0],
        ['No verdict', report['no verdict'] || 0, 'Every run failed or was too slow'],
        ['Never started', report['never started'] || 0],
        ['Judging now', report.judging || 0],
        ['Replaced', report.superseded || 0, 'A newer version was finished before the verdict'],
      ]));
    }

    // Blocking audits: here a missing field was not measured, never 0.
    const flowBox = section('Blocking audits', 'Releases the build audit can hold, their disputes and how long they waited.');
    // Off or Report only holds nothing, so its zeros are no result.
    const idle = {off: 'Build audits are Off, so nothing is being held now.',
      report: 'Build audits are on Report only, so nothing is being held now.'}[auditMode];
    if (idle) flowBox.append(el('p', 'ac-hint pt-audit-mode', idle));
    const flow = data.pipeline;
    if (flow == null) flowBox.append(notMeasured());
    else {
      const disputes = flow.disputes || {};
      const shown = (value) => value ?? 'not measured';
      flowBox.append(tiles([
        ['Released', shown(flow.released)],
        ['Went live not audited', shown(flow.not_audited), pct(flow.not_audited || 0, flow.released || 0) + ' of released'],
        ['Sent back', shown(flow.send_backs)],
        ['Findings that held', shown(flow.blocking_findings)],
        ['Automatic pauses', shown(flow.pauses)],
        ['Disputes', shown(disputes.opened)],
        ['Findings upheld', shown(disputes.stands)],
        ['Findings withdrawn', shown(disputes.withdrawn), pct(disputes.withdrawn || 0, flow.blocking_findings || 0) + ' of findings that held'],
        ['Findings unproven', shown(disputes.unproven)],
        ['Left to the user', shown(disputes['user decides'])],
        ['No answer in time', shown(disputes['no answer'])],
      ]));
      const waits = [
        ['Release ready, waiting only for its audit', flow.wait_seconds],
        ['Audit waiting for a free auditor', flow.slot_wait_seconds],
        ['Finish to verdict', flow.finish_to_verdict_seconds],
      ];
      flowBox.append(table([
        ['Waiting', (row) => row[0]],
        ['Times', (row) => (row[1] ? row[1].count : 'not measured')],
        ['Median', (row) => spell(row[1]?.median)],
        ['9 in 10 within', (row) => spell(row[1]?.p90)],
        ['Over 10 minutes', (row) => (row[1]?.over_600 == null ? null : row[1].over_600 + ' (' + pct(row[1].over_600, row[1].count) + ')')],
      ], waits, ''));
      flowBox.lastElementChild.classList.add('dt-stack', 'pt-waits');
      // Releases that went live without a pre-build verdict, by where their late audit stands.
      const late = flow.late;
      // A count the broker did not send reads "not measured", never 0.
      const count = (key, first) => (late ? late[key] ?? 'not measured' : first ? 'not measured' : null);
      flowBox.append(table([
        ['After release', () => 'Late audits'],
        ['Waiting', () => count('waiting', true)],
        ['Running', () => count('running')],
        ['No proven fault', () => count('passed')],
        ['Proven faults', () => count('faults')],
        ['Never audited', () => count('never')],
      ], [late], ''));
      flowBox.lastElementChild.classList.add('dt-stack', 'pt-waits', 'pt-late');
    }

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
    body.replaceChildren(overview, reportBox, flowBox, sorts, testBox, builders, auditors, recent, scoutBox, plusBox, summary);
    showSummary(summary, data.summary);
  }

  await load();
}
