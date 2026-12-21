'use strict';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
// The detail block of a Builds page task card: what the job is doing (working, waiting, possibly
// stuck), every step as its own row, totals and the failure. It reads the broker's progress
// snapshot (`v3_build_progress`) and, when the broker sends it, the finer `detail` block
// (recipe-level steps, structured waits, merge, check and failure facts); without `detail` it
// falls back to the coarse stages, so the card works against older brokers too.

// Minutes with one decimal, counted in whole tenths (0.1 every 6 s).
export function minutes(seconds) {
  return (Math.floor(Math.max(0, seconds || 0) / 6) / 10).toFixed(1);
}
// Short elapsed text: seconds under two minutes, minutes above.
export function ago(seconds) {
  const value = Math.max(0, Math.round(seconds || 0));
  return value < 120 ? value + ' s' : minutes(value) + ' min';
}
// No output for this long reads as possibly stuck (the broker monitor's stall threshold).
export const STUCK_SECONDS = 900;
const FAILED = new Set(['failed', 'stale', 'cancelled', 'uncertain', 'interrupted']);
const words = value => String(value || '').replaceAll('_', ' ');
// Plain words for the broker's job phases; anything unlisted falls back to its spaced name.
const PLAIN_PHASES = {building_api: 'building', building_loop: 'building the loop image', checking_source: 'running a check',
  queued_check: 'queued again', waiting: 'queued', admitted: 'starting', batched_waiting: 'in a merged build',
  rebuilding_after_merge: 'rebuilding after a merged build failed', preparing_plugins: 'building plugins',
  preparing_ui: 'building the UI', frontend_tests: 'UI tests', waiting_publication: 'waiting to publish',
  capturing_rollback: 'saving rollback', indexing_source: 'indexing source', switching_ui: 'switching the UI',
  checking_ui: 'checking the UI', checking_api: 'checking the API', checking_loop: 'checking the loop',
  promoting_checkout: 'promoting source', finished: 'finished', test: 'tests', compile_test: 'test build',
  compile_release: 'optimized compile', compile_linked: 'linked compile', dependency: 'dependency step'};
export const plainPhase = phase => PLAIN_PHASES[phase] || words(phase);

// A row's verdict at these seconds against its p50-p90 range.
export function verdict(normal, seconds) {
  const [p50, p90] = normal || [];
  if (p90 == null) return 'no baseline';
  return seconds > p90 ? 'slow' : seconds > p50 ? 'above median' : 'on track';
}

// The rows of the step table. Broker `detail.steps` when present; otherwise the coarse stages
// plus the early work (rollback save, early page tests) that runs beside them.
export function stepRows(snapshot, failed) {
  const steps = snapshot?.detail?.steps;
  if (Array.isArray(steps) && steps.length) {
    return steps.map(step => ({
      id: step.id || '', name: step.name || words(step.phase), stage: step.stage || '',
      state: failed && (step.state === 'running' || step.state === 'waiting') ? 'failed' : step.state || 'upcoming',
      seconds: step.seconds, normal: step.normal || null, samples: step.samples || 0,
      where: step.where || '', waited: step.waited_seconds || 0,
      idle: step.idle_seconds, line: step.last_line || '', tests: step.tests || null,
      reused: Boolean(step.reused)
    }));
  }
  const rows = [];
  const stage = (item, state) => ({
    id: item.id || '', name: item.stage, stage: item.stage, state, seconds: item.seconds,
    normal: item.normal || null, samples: item.samples ?? null, where: item.where || '',
    waited: item.waited_seconds || 0, idle: null, line: '', tests: null,
    reused: Boolean(item.reused_from?.length)
  });
  const resource = String(snapshot?.verdict || '').startsWith('waiting for');
  for (const item of snapshot?.finished_stages || []) rows.push(stage(item, 'done'));
  for (const item of snapshot?.running_stages || []) {
    rows.push(stage(item, failed ? 'failed' : resource ? 'waiting' : 'running'));
  }
  for (const item of snapshot?.upcoming_stages || []) rows.push(stage(item, 'upcoming'));
  for (const work of snapshot?.background || []) {
    const state = work.status === 'running' ? (failed ? 'failed' : 'running')
      : work.status === 'completed' ? 'done' : work.status === 'failed' || work.status === 'interrupted' ? 'failed' : 'done';
    rows.push({id: 'bg', name: work.name, stage: 'beside the stages', state, seconds: work.seconds, normal: null,
      samples: 0, where: '', waited: 0, idle: null, line: work.result || '', tests: null, reused: false, early: true});
  }
  return rows;
}

// The check kind from a check job's summary ("Isolated Cargo test") when the broker sends none.
const CHECK_KINDS = {dependencies: 'dependencies', check: 'compile check', test: 'full Rust test suite',
  python_test: 'Python tests', ui_test: 'UI tests', fmt: 'format check', clippy: 'lint check', crate: 'crate compile'};
function checkFacts(main, detail) {
  const check = detail?.check;
  if (check) {
    return [CHECK_KINDS[check.kind] || words(check.kind),
      check.profile ? check.profile + ' profile' : '',
      check.threads ? check.threads + ' threads' : '',
      check.where ? 'on ' + check.where : '',
      check.counts_as_evidence === true ? 'counts as release/merge evidence'
        : check.counts_as_evidence === false ? 'not release evidence' : ''].filter(Boolean);
  }
  if (main.operation !== 'check') return null;
  const kind = /Isolated Cargo (\w+)/.exec(main.summary || '')?.[1] || '';
  return [CHECK_KINDS[kind] || (kind ? words(kind) : 'check')];
}

// What the card says about a job: its mode, the headline, wait lines, totals, check, merge and
// failure facts. `jobs` is the admin job list (session names by task); `now` is server seconds.
// What a job paused for a decision waits for, in plain words.
export function decisionWhat(main) {
  if (main.phase === 'awaiting_ui_test_decision') {
    const files = /UI tests failed twice: ([^;]+)/.exec(main.reason || '')?.[1];
    return 'a decision on failed page tests' + (files ? ' (' + files.trim() + ')' : '');
  }
  return 'a decision on source synchronization';
}

export function cardModel({main, snapshot = {}, jobs = [], now = Date.now() / 1000, reason = ''}) {
  const detail = snapshot.detail || {};
  const failed = FAILED.has(main.status);
  const rows = stepRows(snapshot, failed);
  const sessionOf = taskId => jobs.find(job => job.task_id === taskId && job.session_name)?.session_name || '';
  const waits = [];
  let mode = 'working';
  let headline = '';
  const running = rows.filter(row => row.state === 'running');
  const waiting = rows.filter(row => row.state === 'waiting');
  // Unknown until the broker's progress read arrives; never shown as "0 s ago" before that.
  const idle = Number.isFinite(snapshot.idle_seconds) ? snapshot.idle_seconds : null;
  // Structured wait from the broker (release 2): kind, label, seconds and who holds it.
  if (detail.waiting) {
    const wait = detail.waiting;
    const behind = wait.behind;
    const who = behind ? ' · held by ' + [String(behind.job_id || '').slice(0, 8), behind.task_id,
      behind.session ? 'session “' + behind.session + '”' : '', behind.phase ? '(' + plainPhase(behind.phase) + ')' : ''].filter(Boolean).join(' ') : '';
    waits.push({text: (wait.label || words(wait.kind)) + who, seconds: wait.seconds});
  }
  if (main.status === 'queued') {
    mode = 'waiting';
    const queue = snapshot.queue || {};
    const blocker = queue.blocker || {};
    if (!detail.waiting) {
      const text = blocker.kind === 'drain' ? 'Held for a broker install: ' + (blocker.detail || 'maintenance drain')
        : blocker.kind === 'uncertain_release' ? 'Held by an uncertain release ' + String(blocker.job_id || '').slice(0, 8)
          + (blocker.task_id ? ' (task ' + blocker.task_id + ')' : '') + ' until it is reconciled'
        : blocker.kind === 'waiting_reason' ? 'Waiting: ' + blocker.detail
        : blocker.kind === 'running_job' ? 'Waiting behind job ' + blocker.job_id + ', ' + blocker.detail
        : blocker.detail ? 'Waiting: ' + blocker.detail : 'Queued';
      waits.push({text, since: Number.isFinite(main.created_at) ? main.created_at : null});
    }
    const ahead = new Map((queue.jobs_ahead || []).map(job => [job.job_id, job]));
    for (const other of snapshot.queued_behind || []) {
      const session = other.session || sessionOf(other.task_id);
      const live = ahead.get(String(other.job_id || '').slice(0, 8));
      waits.push({text: 'Behind ' + (other.name || other.task_id || String(other.job_id || '').slice(0, 8))
        + (session ? ' (session “' + session + '”)' : '') + ' · ' + words(other.status)
        + (other.phase && other.phase !== 'waiting' ? ' · ' + plainPhase(other.phase) : '')
        + (live?.running_seconds ? ' for ' + minutes(live.running_seconds) + ' min' : ''), seconds: null, fixed: true});
    }
    // A check re-queued by a broker restart says so; the broker's detail adds the time.
    if (/^broker restarted/.test(reason || '') && !(detail.requeued || []).length) {
      waits.push({text: 'Re-queued after a broker restart', seconds: null, fixed: true});
    }
    if (queue.position) waits.push({text: 'Position ' + queue.position + ' of ' + (queue.total_pending || queue.position), seconds: null, fixed: true});
    headline = 'not working';
  } else if (main.status === 'needs_decision') {
    mode = 'waiting';
    headline = 'for ' + decisionWhat(main);
  } else if (main.status === 'completed') {
    mode = 'done';
    headline = '';
  } else if (failed) {
    mode = 'failed';
    headline = words(main.status)[0].toUpperCase() + words(main.status).slice(1);
  } else if (detail.waiting || waiting.length) {
    mode = 'waiting';
    headline = 'not working';
    if (!detail.waiting) {
      const resource = String(snapshot.verdict || '').replace(/^waiting for /, '');
      waits.push({text: 'Waiting for ' + resource + ' (a shared build slot another job holds)',
        seconds: waiting[0]?.waited || null});
    }
  } else if (snapshot.merge_quiet) {
    headline = snapshot.progress_note || 'Building inside a merged build';
  } else if (idle != null && idle > STUCK_SECONDS) {
    mode = 'stuck';
    headline = 'Possibly stuck: no output for ' + minutes(idle) + ' min';
  } else {
    headline = running.length ? running.map(row => row.name).join(' + ') : snapshot.progress_note || '';
  }
  for (const item of detail.requeued || []) {
    waits.push({text: 'Re-queued after a broker restart at ' + new Date(item.at * 1000).toLocaleTimeString(), seconds: null, fixed: true});
  }
  const started = Number.isFinite(main.started_at) ? main.started_at : null;
  const totals = {
    queue: detail.totals?.queue_seconds ?? (Number.isFinite(main.created_at)
      ? (started ?? (main.status === 'queued' ? now : null)) - main.created_at : null),
    remaining: ['queued', 'running'].includes(main.status) ? snapshot.remaining_seconds : null,
    normal: snapshot.job_normal || null,
    slowest: (detail.totals?.slowest || rows.filter(row => row.seconds >= 30 && !['upcoming', 'waiting'].includes(row.state))
      .map(row => ({name: row.name, seconds: row.seconds})).sort((a, b) => b.seconds - a.seconds)).slice(0, 3)
  };
  const failure = !failed ? null : {
    step: detail.failure?.step || rows.find(row => row.state === 'failed')?.name || '',
    error: detail.failure?.first_error || String(reason || '').split('\n').map(line => line.trim()).find(Boolean) || '',
    tests: detail.failure?.failed_tests || snapshot.failed_tests || [],
    retried: detail.failure?.broker_fault_retried || null
  };
  const merge = detail.merge || (snapshot.merge_quiet || /^Merged with \d+ others/.test(main.summary || '')
    ? {note: (/^Merged with \d+ others/.exec(main.summary || '') || [snapshot.progress_note || 'merged build'])[0]} : null);
  // A finished wait for a shared resource (broker detail): time spent not working, and behind whom.
  const past = detail.totals?.resource_wait;
  const pastWait = past?.seconds ? 'Waited ' + minutes(past.seconds) + ' min for ' + (past.resource || 'a shared resource')
    + (past.behind_job ? ' behind job ' + String(past.behind_job).slice(0, 8) + (past.behind_task ? ' (' + past.behind_task
      + (sessionOf(past.behind_task) ? ', session “' + sessionOf(past.behind_task) + '”' : '') + ')' : '') : '')
    + (past.phase ? ' before ' + plainPhase(past.phase) : '') : '';
  // What the one verdict line needs (verdictLine): the wait (what, since or seconds, behind whom) or the working step.
  let wait = null;
  if (mode === 'waiting') {
    const queue = snapshot.queue || {};
    const blocker = queue.blocker || {};
    const ahead = (snapshot.queued_behind || [])[0];
    const aheadWho = ahead ? {task: ahead.name || ahead.task_id || String(ahead.job_id || '').slice(0, 8),
      session: ahead.session || sessionOf(ahead.task_id)} : null;
    if (main.status === 'needs_decision') {
      // Counted from when the job stopped for the decision (its last phase change).
      const since = [...(main.phase_history || [])].reverse().find(item => item.phase === main.phase)?.at;
      wait = {what: decisionWhat(main), since: Number.isFinite(since) ? since : null};
    } else if (detail.waiting) {
      const behind = detail.waiting.behind;
      wait = {what: String(detail.waiting.label || words(detail.waiting.kind)).replace(/^Waiting for /, ''),
        seconds: detail.waiting.seconds, behind: behind ? {task: behind.task_id || String(behind.job_id || '').slice(0, 8),
          session: behind.session || sessionOf(behind.task_id)} : aheadWho};
    } else if (main.status === 'queued') {
      const what = blocker.kind === 'drain'
        ? 'a broker install' + (blocker.task_id ? ' by task ' + blocker.task_id : '') + (blocker.session ? ' (session “' + blocker.session + '”)' : '')
        : blocker.kind === 'uncertain_release' ? 'an uncertain release ' + String(blocker.job_id || '').slice(0, 8) + ' to be reconciled'
        : blocker.kind === 'running_job' ? 'the build slot'
        : blocker.kind === 'waiting_reason' ? blocker.detail
        : 'its turn in the queue';
      wait = {what, since: Number.isFinite(main.created_at) ? main.created_at : null, behind: aheadWho};
    } else {
      wait = {what: String(snapshot.verdict || 'a shared build slot').replace(/^waiting for /, '') + ' (a shared build slot)',
        seconds: waiting[0]?.waited ?? null};
    }
  } else if (mode !== 'done' && mode !== 'failed' && main.phase === 'waiting_publication') {
    // The publication slot: one release publishes at a time; this job has finished its build.
    const at = (main.phase_history || []).filter(item => item.phase === 'waiting_publication').pop()?.at;
    mode = 'waiting';
    wait = {what: 'the publication slot (another release is publishing)', since: Number.isFinite(at) ? at : null};
  }
  // The working step: the running row with the freshest output.
  const step = [...running].sort((a, b) => (a.idle ?? Infinity) - (b.idle ?? Infinity))[0] || null;
  return {mode, headline, waits, totals, rows, failure, merge, pastWait, check: checkFacts(main, detail), idle,
    wait, step, more: Math.max(0, running.length - 1), live: !['done', 'failed'].includes(mode)};
}

// The time a step may stay silent before the card says so: its normal p90, or five minutes unknown.
const QUIET_DEFAULT_SECONDS = 300;
// A progress read older than this is shown as such.
export const STALE_READ_SECONDS = 30;

// The one plain verdict line of a running or queued card, in this order: waiting (what, for how long,
// behind whom); working (step, where, for how long, last output); silent past the step's p90 (amber) or
// past 15 min (red, possibly stuck); the broker not answering. `age` is seconds since the snapshot was
// read, `now` the server clock, `readAt` the server time of the last good read (null: none yet) and
// `askedAt` when the card first asked for it. Returns {tone, text} or null for finished jobs.
export function verdictLine(model, {age = 0, now = Date.now() / 1000, readAt = null, askedAt = null} = {}) {
  if (!model.live) return null;
  const silent = readAt != null ? now - readAt : askedAt != null ? now - askedAt : 0;
  // A read older than 30 s: the last known verdict exactly as it stood when read (nothing counts on),
  // greyed by the card, with the time it was read. A silent broker is never "possibly stuck".
  if (readAt != null && silent > STALE_READ_SECONDS) {
    const then = verdictLine(model, {age: 0, now: readAt});
    return {tone: 'old', text: (then ? then.text : 'Working') + ' · as of ' + new Date(readAt * 1000).toLocaleTimeString()
      + '; broker silent ' + ago(silent)};
  }
  const asOf = '';
  if (model.wait) {
    const w = model.wait;
    const time = w.since != null ? now - w.since : w.seconds != null ? w.seconds + age : null;
    const behind = w.behind?.task ? ', behind ' + w.behind.task + (w.behind.session ? ' (session “' + w.behind.session + '”)' : '') : '';
    return {tone: 'waiting', text: 'Waiting, not working: ' + w.what + (time != null ? ' for ' + ago(time) : '') + behind + asOf};
  }
  if (readAt == null && askedAt != null && silent > STALE_READ_SECONDS) {
    return {tone: 'silent', text: 'Broker did not answer for ' + ago(silent) + '; showing the state from the job list'};
  }
  const step = model.step;
  const idle = step?.idle ?? model.idle;
  const quiet = idle != null ? idle + age : null;
  const p90 = step?.normal?.[1];
  if (quiet != null && quiet > STUCK_SECONDS) {
    return {tone: 'stuck', text: 'Possibly stuck: no output for ' + ago(quiet)
      + (p90 ? ' (normal for this step is up to ' + ago(p90) + ')' : '') + asOf};
  }
  if (quiet != null && quiet > (p90 || QUIET_DEFAULT_SECONDS)) {
    return {tone: 'quiet', text: 'No output for ' + ago(quiet) + (p90 ? ' (normal for this step is up to ' + ago(p90) + ')' : '')
      + (step ? ' · ' + step.name : '') + asOf};
  }
  if (step) {
    const seconds = (step.seconds || 0) + age;
    return {tone: 'working', text: 'Working: ' + step.name + ' on ' + (step.where || 'server') + ' for ' + ago(seconds)
      + (model.more ? ' (+' + model.more + ' beside it)' : '')
      + (step.tests ? '; ' + step.tests.done + (step.tests.total ? ' of ' + step.tests.total : '') + ' tests done'
        + (step.tests.failed ? ', ' + step.tests.failed + ' failed' : '') : '')
      + (quiet != null ? '; last output ' + ago(quiet) + ' ago' + (step.line ? ': ' + step.line : '') : '') + asOf};
  }
  if (silent > STALE_READ_SECONDS) {
    return {tone: 'silent', text: 'Broker did not answer for ' + ago(silent) + '; showing the state from the job list'};
  }
  return {tone: 'working', text: 'Working' + (model.headline ? ': ' + model.headline : '')
    + (quiet != null ? '; last output ' + ago(quiet) + ' ago' : '')};
}

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const HOT = new Set(['running', 'waiting', 'failed']);
const STATE_TEXT = {done: 'done', upcoming: 'to come', running: 'running', waiting: 'waiting', failed: 'failed', skipped: 'skipped'};

// The step table: every row in DOM, the not-hot ones hidden until "All steps" is open.
function stepTable(rows, live) {
  const table = el('div', 'tp-stages');
  table.setAttribute('role', 'table');
  table.setAttribute('aria-label', 'Build steps');
  const head = el('div', 'tp-stage tp-stage-head');
  head.setAttribute('role', 'row');
  for (const [label, cls] of [['#', 'tp-sid'], ['Step', 'tp-sname'], ['Where', 'tp-where'], ['Time', 'tp-time'], ['Normal', 'tp-normal'], ['State', 'tp-state']]) {
    head.append(el('span', cls, label));
  }
  table.append(head);
  const tickers = [];
  for (const row of rows) {
    const line = el('div', 'tp-stage tp-stage-' + row.state + (HOT.has(row.state) ? ' tp-hot' : ' tp-rest'));
    line.setAttribute('role', 'row');
    const time = el('span', 'tp-time');
    const state = el('span', 'tp-state');
    // "no history" only when the broker counted zero earlier runs; unknown (still loading) stays blank.
    const normal = row.normal ? minutes(row.normal[0]) + '–' + minutes(row.normal[1]) : row.samples === 0 && !row.early ? 'no history' : '';
    line.append(el('span', 'tp-sid', row.id === 'bg' ? '·' : row.id),
      el('span', 'tp-sname', row.name),
      el('span', 'tp-where', row.where || (row.early ? 'server' : row.state === 'upcoming' ? '' : 'server')),
      time, el('span', 'tp-normal', normal), state);
    const sub = el('div', 'tp-sub');
    const subText = el('span', 'tp-sub-text');
    // Phones hide the Where and Normal columns; the second line carries them.
    const phone = el('span', 'tp-sub-phone', [row.where, normal ? 'normal ' + normal : ''].filter(Boolean).join(' · '));
    sub.append(phone, subText);
    line.append(sub);
    const paint = age => {
      const moving = live && (row.state === 'running' || row.state === 'waiting');
      const seconds = row.state === 'waiting' ? (row.waited || 0) + (moving ? age : 0)
        : (row.seconds || 0) + (moving ? age : 0);
      time.textContent = row.state === 'upcoming' || (row.seconds == null && row.state !== 'waiting') ? '—' : minutes(seconds) + ' min';
      const judged = row.state === 'running' && row.normal ? verdict(row.normal, seconds) : null;
      state.textContent = judged || (row.reused && row.state === 'done' ? 'reused' : STATE_TEXT[row.state] || row.state);
      line.classList.toggle('tp-slow', judged === 'slow');
      const notes = [];
      if (row.state === 'running' && row.idle != null) notes.push('last output ' + ago(row.idle + (moving ? age : 0)) + ' ago');
      if (row.tests) {
        notes.push(row.tests.done + (row.tests.total ? ' of ' + row.tests.total : '') + ' tests done'
          + (row.tests.failed ? ', ' + row.tests.failed + ' failed' : '') + (row.tests.current ? ' · now: ' + row.tests.current : ''));
      }
      if (row.line) notes.push(row.line);
      if (row.state === 'running' && row.waited) notes.push('waited ' + minutes(row.waited) + ' min for a shared slot first');
      subText.textContent = notes.join(' · ');
      sub.hidden = !subText.textContent && !phone.textContent;
      line.classList.toggle('tp-has-note', Boolean(subText.textContent));
    };
    paint(0);
    tickers.push(paint);
    table.append(line);
  }
  return {table, draw: age => tickers.forEach(paint => paint(age))};
}

// The whole detail block. `all` says whether every step shows; `onToggle(open)` remembers it.
// `age()` is seconds since the snapshot was read; `serverNow()` is the server clock now.
export function detailBlock(model, {all = false, onToggle = () => {}, age = () => 0, serverNow = () => Date.now() / 1000, job,
  readAt = null, askedAt = () => null}) {
  const box = el('section', 'tp-detail');
  box.dataset.mode = model.mode;
  box.setAttribute('aria-label', 'Build progress');
  const headline = el('p', 'tp-headline');
  const modeWord = el('strong', 'tp-mode', {working: 'Working', waiting: 'Waiting', stuck: 'Possibly stuck', done: 'Done', failed: 'Stopped'}[model.mode]);
  const headText = el('span', 'tp-head-text');
  headline.append(modeWord, headText);
  box.append(headline);
  const waitList = el('ul', 'tp-waits');
  const waitNodes = model.waits.map(wait => {
    const item = el('li', 'tp-wait');
    waitList.append(item);
    return [wait, item];
  });
  if (model.waits.length) box.append(waitList);
  if (model.check) box.append(el('p', 'tp-fact', 'Check: ' + model.check.join(' · ')));
  if (model.merge) {
    const members = (model.merge.members || []).map(member => String(member.job_id || '').slice(0, 8)
      + (member.task_id ? ' ' + member.task_id : '') + (member.route ? ' (' + member.route + ')' : ''));
    box.append(el('p', 'tp-fact', 'Merged build' + (model.merge.group ? ' ' + String(model.merge.group).slice(0, 8) : '')
      + (members.length ? ': ' + members.join(', ') : model.merge.note ? ': ' + model.merge.note : '')));
  }
  const totals = el('p', 'tp-totals');
  box.append(totals);
  if (model.pastWait) box.append(el('p', 'tp-fact', model.pastWait));
  if (model.failure) {
    const failure = el('div', 'tp-failure');
    failure.setAttribute('role', 'note');
    if (model.failure.step) failure.append(el('p', '', 'Failed at: ' + model.failure.step));
    if (model.failure.error) failure.append(el('p', 'tp-error', model.failure.error));
    if (model.failure.tests.length) {
      failure.append(el('p', '', 'Failing tests (' + model.failure.tests.length + '): ' + model.failure.tests.slice(0, 8).join(', ')
        + (model.failure.tests.length > 8 ? ' …' : '')));
    }
    if (model.failure.retried) failure.append(el('p', '', 'Broker fault, retried: ' + model.failure.retried));
    if (failure.childNodes.length) box.append(failure);
  }
  const {table, draw: drawRows} = stepTable(model.rows, model.live);
  table.classList.toggle('tp-compact', !all);
  const hot = model.rows.filter(row => HOT.has(row.state)).length;
  const counts = {};
  for (const row of model.rows) if (!HOT.has(row.state)) counts[row.state] = (counts[row.state] || 0) + 1;
  const foot = el('div', 'tp-steps-foot');
  const summary = el('span', 'tp-steps-count', [counts.done ? counts.done + ' done' : '', counts.upcoming ? counts.upcoming + ' to come' : '',
    counts.skipped ? counts.skipped + ' skipped' : ''].filter(Boolean).join(' · ') || (model.rows.length ? '' : 'No steps recorded yet'));
  const toggle = el('button', 'tp-allsteps');
  toggle.type = 'button';
  const label = open => { toggle.textContent = open ? 'Fewer steps ▴' : 'All ' + model.rows.length + ' steps ▾'; toggle.setAttribute('aria-expanded', String(open)); };
  label(all);
  toggle.addEventListener('click', event => {
    requestTouchVibration(event);
    const open = table.classList.contains('tp-compact');
    table.classList.toggle('tp-compact', !open);
    label(open);
    onToggle(open);
  });
  foot.append(summary);
  if (model.rows.length > hot) foot.append(toggle);
  // With nothing running, the compact table keeps only its foot line.
  table.classList.toggle('tp-none-hot', !hot);
  box.append(table, foot);
  const draw = () => {
    const now = serverNow();
    // A stale read freezes every count at the moment it was read; the block is greyed (tp-old).
    const old = model.live && readAt != null && now - readAt > STALE_READ_SECONDS;
    box.classList.toggle('tp-old', old);
    const seconds = model.live && !old ? age() : 0;
    // Running and queued cards: one plain verdict line (verdictLine); finished cards keep their word.
    const verdict = verdictLine(model, {age: seconds, now, readAt, askedAt: askedAt()});
    modeWord.hidden = Boolean(verdict);
    headline.dataset.tone = verdict ? verdict.tone : '';
    headText.textContent = verdict ? verdict.text : model.headline ? ' · ' + model.headline : '';
    // No step data has ever arrived and the broker is silent: the verdict says so instead of stand-in rows.
    const noData = verdict?.tone === 'silent' && readAt == null;
    table.hidden = noData;
    foot.hidden = noData;
    for (const [wait, item] of waitNodes) {
      // A wait with a start time counts on the server clock; one with seconds counts from the snapshot.
      const value = wait.since != null ? now - wait.since : wait.seconds != null && !wait.fixed ? wait.seconds + seconds : null;
      item.textContent = wait.text + (value != null ? ' · ' + minutes(value) + ' min' : '');
    }
    const t = model.totals;
    const parts = [];
    const clock = old ? readAt : now;
    if (t.queue != null) parts.push('Queue ' + minutes(job?.status === 'queued' ? clock - job.created_at : t.queue) + ' min');
    if (Number.isFinite(job?.started_at)) parts.push('build ' + minutes((Number.isFinite(job.finished_at) ? job.finished_at : clock) - job.started_at) + ' min');
    if (t.normal && model.live) parts.push('normal ' + minutes(t.normal[0]) + '–' + minutes(t.normal[1]));
    if (Array.isArray(t.remaining) && model.live) {
      const [low, high] = t.remaining.map(value => value - seconds);
      parts.push(high <= 0 ? 'past normal' : minutes(Math.max(0, low)) + '–' + minutes(high) + ' min left');
    }
    if (t.slowest.length) parts.push('slowest: ' + t.slowest.map(row => row.name + ' ' + minutes(row.seconds)).join(', '));
    totals.textContent = parts.join(' · ');
    drawRows(seconds);
  };
  draw();
  return {node: box, draw};
}
