'use strict';
// The Steward card: broker steward incidents from the dashboard's steward key (read-only). Absent key
// shows nothing. Open incidents list waiting-on-user first; closed ones are the last 24 hours.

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
  uncertain_hold: 'Uncertain release holds the queue',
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
    action: incident.steward_action || '—',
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

// The card's view model from the dashboard reply, or null when the broker sends no steward key.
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

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

// One table; at phone width the CSS stacks each row and shows the column name from data-label.
function table(caption, columns, rows) {
  const t = el('table', 'build-steward-table');
  t.append(el('caption', '', caption));
  const head = el('thead'); const hr = el('tr');
  for (const [, label] of columns) { const th = el('th', '', label); th.scope = 'col'; hr.append(th); }
  head.append(hr);
  const body = el('tbody');
  for (const row of rows) {
    const tr = el('tr', row.waiting_on_user ? 'is-waiting-user' : '');
    tr.dataset.incident = row.id;
    for (const [key, label] of columns) {
      const td = el('td'); td.dataset.label = label;
      const value = row[key];
      if (value instanceof Node) td.append(value); else td.textContent = value;
      tr.append(td);
    }
    body.append(tr);
  }
  t.append(head, body);
  return t;
}

function openRow(view) {
  const blocked = el('span');
  blocked.append(el('strong', '', view.task));
  if (view.session) blocked.append(el('span', 'build-steward-sub', view.session));
  if (view.waiting_on_user) blocked.append(el('span', 'build-steward-flag', 'Waiting on you'));
  const by = el('span');
  by.append(el('span', '', view.rule));
  if (view.title) by.append(el('span', 'build-steward-sub', view.title));
  const action = el('span', '', view.action);
  if (view.chat) {
    const link = el('a', '', 'Open chat');
    link.href = view.chat;
    action.append(' ', link);
  }
  return {...view, blocked, by, action};
}

// The card element and its update(dashboard); content is redrawn only when the model changes and
// never while focus is inside the card.
export function stewardCard() {
  const root = el('section', 'build-steward');
  root.hidden = true;
  root.setAttribute('aria-label', 'Steward');
  let last = '';
  // Which collapsible parts the user has opened; all start closed and survive redraws.
  const opened = {card: false, open: false, closed: false};
  // A collapsible section with a clickable heading whose open state is remembered under name.
  function fold(name, heading, ...content) {
    const d = el('details', 'build-steward-fold');
    d.dataset.fold = name;
    d.open = opened[name];
    d.addEventListener('toggle', () => { opened[name] = d.open; });
    d.append(heading, ...content);
    return d;
  }
  function update(dashboard) {
    const model = stewardModel(dashboard);
    if (!model) { root.hidden = true; root.replaceChildren(); last = ''; return; }
    const key = JSON.stringify(model);
    if (key === last || root.contains(document.activeElement)) { root.hidden = false; return; }
    last = key;
    const s = model.summary;
    const parts = [
      el('p', 'build-steward-summary', s.open + ' open · longest wait ' + s.longest_wait + ' · ' + s.runs_active + ' steward run' + (s.runs_active === 1 ? '' : 's') + ' active' +
        (s.waiting_on_user ? ' · ' + s.waiting_on_user + ' waiting on you' : ''))];
    parts.push(fold('open', el('summary', '', 'Open incidents (' + model.open.length + ')'),
      model.open.length ? table('Open incidents', [['blocked', 'Blocked'], ['by', 'By'], ['waited', 'For'], ['action', 'Steward did']], model.open.map(openRow))
        : el('p', 'build-steward-empty', 'No open incidents.')));
    if (model.closed.length) parts.push(fold('closed', el('summary', '', 'Closed in the last 24 h (' + model.closed.length + ')'),
      table('Closed in the last 24 h', [['rule', 'Kind'], ['cause', 'Cause'], ['waited', 'Time lost'], ['fix_task', 'Fix task'], ['fix_commit', 'Commit']], model.closed)));
    if (model.repeats.length) {
      const list = el('ul', 'build-steward-repeats');
      list.setAttribute('aria-label', 'Repeats by kind');
      for (const r of model.repeats) list.append(el('li', r.count > 1 ? 'is-recurring' : '', r.label + ' ×' + r.count));
      parts.push(list);
    }
    const title = el('summary');
    title.append(el('h3', '', 'Steward'));
    root.replaceChildren(fold('card', title, ...parts));
    root.hidden = false;
  }
  return {root, update};
}
