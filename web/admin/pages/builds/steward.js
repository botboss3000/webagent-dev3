'use strict';
// The Steward lane: what the broker's steward found stuck, from the dashboard's steward key. Each open incident
// is a chip with a card that can clear it, those that wait on the user first; the ones closed in the last 24 hours fold below the page.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {cardStrip, clock, leaf} from './build-card.js';
import {cardButton} from './queue-order.js';
import {section} from './host-access.js';

export const RULE_LABELS = {
  wait_other: 'Waiting on another task',
  queued_idle: 'Queued but idle',
  revoked_not_terminal: 'Revoked, still running',
  needs_input: 'Needs input',
  approval_waiting: 'Awaiting approval',
  install_refused: 'Install refused',
  stage_stalled: 'Stage stalled',
  timer_missed: 'Timer missed',
  provider_error: 'Provider error',
  uncertain_hold: 'Release to settle',
  check_dropped: 'Check dropped by a restart',
  helper_outdated: 'Host helper out of date',
  app_offline: 'App cut off from the internet',
  container_down: 'Tool worker or browser down',
  install_uncommitted: 'Broker install not released',
  audit_paused: 'Build auditors paused',
  late_audit_fault: 'Fault found after release',
  audit_question: 'Audit needs your answer',
  test_by_chance: 'Broker test fails by chance',
  release_fault: 'Broker fault in a release',
  closeout_stuck: 'Release not closed',
};

// A rule's plain label; unknown rules show their own name.
export function ruleLabel(rule) {
  return RULE_LABELS[rule] || String(rule || 'Unknown');
}

// Seconds as a short human duration: 45s, 12m, 1h 5m, 2d 3h; absent shows a dash.
export function humanDuration(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) return '—';
  const s = Math.floor(seconds);
  if (s < 60) return s + 's';
  const m = Math.floor(s / 60);
  if (m < 60) return m + 'm';
  const h = Math.floor(m / 60);
  if (h < 24) return h + 'h' + (m % 60 ? ' ' + (m % 60) + 'm' : '');
  const d = Math.floor(h / 24);
  return d + 'd' + (h % 24 ? ' ' + (h % 24) + 'h' : '');
}

// The chat link for a steward or owning session id.
export function sessionHref(id) {
  return '/app?session=' + encodeURIComponent(id);
}

function incidentView(incident) {
  return {
    id: String(incident.id ?? ''),
    waiting_on_user: incident.waiting_on_user === true,
    task: incident.task || '—',
    session: incident.task_session || incident.task_session_id || '',
    rule: ruleLabel(incident.rule),
    title: incident.title || '',
    waited: humanDuration(incident.waited_seconds),
    seconds: Number.isFinite(incident.waited_seconds) ? incident.waited_seconds : 0,
    action: incident.steward_action || '',
    chat: typeof incident.steward_session_id === 'string' && incident.steward_session_id ? sessionHref(incident.steward_session_id) : null,
    cause: incident.cause || '—',
    fix_task: incident.fix_task || '—',
    fix_commit: typeof incident.fix_commit === 'string' && incident.fix_commit ? incident.fix_commit.slice(0, 8) : '—',
  };
}

// Waiting-on-user incidents first, then the longest wait first.
function byUrgency(a, b) {
  return (b.waiting_on_user === true) - (a.waiting_on_user === true) || (b.waited_seconds || 0) - (a.waited_seconds || 0);
}

// What the lane shows, from the dashboard reply, or null when the broker sends no steward key.
export function stewardModel(dashboard) {
  const steward = dashboard?.steward;
  if (!steward || typeof steward !== 'object') return null;
  const summary = steward.summary || {};
  const open = (Array.isArray(steward.open) ? steward.open : []).filter(Boolean).slice().sort(byUrgency);
  const closed = (Array.isArray(steward.recent_closed) ? steward.recent_closed : []).filter(Boolean).slice().sort(byUrgency);
  const repeats = Object.entries(steward.repeats || {})
    .filter(([, n]) => Number.isFinite(n) && n > 0)
    .sort((a, b) => b[1] - a[1])
    .map(([rule, count]) => ({rule, label: ruleLabel(rule), count}));
  return {
    summary: {
      open: Number.isFinite(summary.open) ? summary.open : open.length,
      longest_wait: humanDuration(summary.longest_wait_seconds),
      runs_active: Number.isFinite(summary.runs_active) ? summary.runs_active : 0,
      waiting_on_user: Number.isFinite(summary.waiting_on_user) ? summary.waiting_on_user : open.filter(i => i.waiting_on_user === true).length,
    },
    open: open.map(incidentView),
    closed: closed.map(incidentView),
    repeats,
  };
}

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};

// Clear or Clear all: the button and, after a refusal, why. `clear` is {busy, message, run}.
function clearControls(clear, label, about) {
  const button = cardButton(label, 'clear', clear.run), note = clear.message ? el('p', 'tp-queue-note', clear.message) : null;
  button.disabled = clear.busy;
  button.setAttribute('aria-label', about);
  if (note) { note.dataset.tone = 'danger'; note.setAttribute('role', 'status'); }
  return {button, note};
}

// The small card before a fully opened lane's cards: clears every problem shown.
export function clearAllCard(count, clear) {
  const root = el('article', 'build-card task-panel bq-steward-all'), queue = el('div', 'tp-queue'), bar = el('div', 'tp-queue-bar');
  const {button, note} = clearControls(clear, clear.busy ? 'Clearing…' : 'Clear all', 'Clear all ' + count + ' Steward problems');
  bar.append(el('p', '', count + (count === 1 ? ' problem' : ' problems')), button);
  queue.append(bar, ...(note ? [note] : []));
  root.append(queue);
  return root;
}

// The lane: {list(), more (the closed ones), update(dashboard), chip(view), card(view, options)}. `now()` is the broker's time.
export function stewardLane(now) {
  const past = section('Steward, Last 24 Hours');
  let model = null, readAt = 0;
  const id = view => 'steward:' + view.id;
  // Red waits on the user; yellow is the steward's to clear. Nothing fills: an incident has no usual length.
  const health = view => () => ({tone: view.waiting_on_user ? 'danger' : 'warning', word: view.waiting_on_user ? 'Waiting on you' : 'Blocked for',
    seconds: view.seconds + Math.max(0, now() - readAt), box: '', percent: 0});
  function update(dashboard) {
    model = stewardModel(dashboard);
    readAt = Number.isFinite(dashboard?.now) ? dashboard.now : now();
    const repeats = model?.repeats || [];
    past.draw([...(model?.closed || []), ...(repeats.length ? [{repeats}] : [])], row => {
      const item = el('article', 'build-retained-notice');
      if (row.repeats) {
        const list = el('ul', 'build-steward-repeats');
        list.setAttribute('aria-label', 'How often each kind came up');
        for (const kind of row.repeats) list.append(el('li', kind.count > 1 ? 'is-recurring' : '', kind.label + ' ×' + kind.count));
        item.append(el('p', '', 'How often each kind came up'), list);
      } else item.append(el('p', '', row.rule + ' · ' + row.task + ' · ' + row.waited + ' lost'),
        el('p', '', 'Cause: ' + row.cause + ' · Fix: ' + (row.fix_task === '—' ? 'none yet' : row.fix_task + (row.fix_commit === '—' ? '' : ' (' + row.fix_commit + ')'))));
      return item;
    }, (model?.closed || []).length);
  }
  // `name` is the blocked task's own name; `clear` takes it off the lane (clearControls); `onShow` opens its build or task card, null when the page has none.
  function card(view, {name, onShow, onClose, clear}) {
    const root = el('article', 'build-card task-panel bq-steward'), strip = cardStrip(health(view)), body = el('div', 'bc-body'), titles = el('div', 'tp-titles'), close = el('button', 'tp-close', '×');
    root.dataset.active = 'true';
    root.dataset.task = root.dataset.card = id(view);
    close.type = 'button';
    close.setAttribute('aria-label', 'Close ' + view.rule);
    close.addEventListener('click', event => { requestTouchVibration(event); onClose(); });
    strip.root.append(close);
    titles.append(el('h3', 'tp-name', view.rule), el('p', 'tp-meta', (name === view.task ? '' : name + ' · ') + view.task + (view.session ? ' by ' + view.session : '')));
    const caption = el('p', 'bc-row bc-caption'), did = leaf(view.action || 'Nothing yet', 'what Steward did');
    caption.append(el('span', '', 'Since ' + clock(readAt - view.seconds)));
    // The broker's own words, where they say more than the kind above.
    const same = text => text.toLowerCase().replace(/[^a-z]/g, '');
    did.text.textContent = view.title && same(view.title) !== same(view.rule) ? view.title + '.' : '';
    body.append(titles, caption, did.root);
    const queue = el('div', 'tp-queue'), bar = el('div', 'tp-queue-bar');
    queue.dataset.for = id(view);
    if (onShow) bar.append(cardButton('Show the ' + onShow.kind, 'show', onShow.open));
    if (view.chat) { const link = el('a', 'bq-link', 'Open Steward’s chat'); link.href = view.chat; bar.append(link); }
    const {button, note} = clearControls(clear, 'Clear', 'Clear ' + view.rule + ' of ' + name);
    bar.append(button);
    queue.append(bar, ...(note ? [note] : []));
    body.append(queue);
    root.append(strip.root, body);
    return {root, draw: strip.draw};
  }
  return {more: [past.root], update, id, health, card, list: () => model?.open || [], runs: () => model?.summary.runs_active || 0};
}
