'use strict';
// Host access on the Builds page: the Host lane's name chip with its shield (green while locked, red while anything is
// open, with a bar for the time left), the window it opens for the host password and time limit, and the host actions that
// wait for a decision, each a chip and a card like a build's. The root host helper holds each request and runs an approved
// one itself; this page only sends a signed-in administrator's decisions. The password (the helper's "host approval
// passphrase") is typed once, is kept in this module until the page is reloaded and goes only into the requests that need
// it. A host can leave "app" out of its `window_openers` or `approvers`: those steps are then made over SSH, and the page
// shows the command.
import {cardStrip, filled, clock} from './build-card.js';
import {whole} from './card-stages.js';
import {cardButton} from './queue-order.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

export const LIMITS = [[900, '15 min'], [3600, '1 hour'], [14400, '4 hours'], [86400, '24 hours']];
const UNDO = {exact: 'Can be undone', best_effort: 'May not undo fully', none: 'Cannot be undone'};
const ACTIONS = {file_write: 'Write a server file', host_revert: 'Undo a host change', unit_restart: 'Restart a service', container_restart: 'Restart a container',
  packages_upgrade: 'Upgrade system packages', broker_install: 'Install the build broker', supervisor_update: 'Update the host helper',
  boot_launcher_update: 'Update the boot launcher',
  files_grant: 'Open files outside the checkout', terminal_grant: 'Open a server terminal', noop: 'Test action', host_status: 'Read the host status'};
const STATES = {done: 'Done', failed: 'Failed', denied: 'Denied', expired: 'Expired', cancelled: 'Cancelled', approved: 'Approved', running: 'Running'};
const BOOT_WORDS = {on: 'On', waiting: 'Waiting', guarded: 'Needs a manual Start', paused: 'Paused', off: 'Off', unknown: 'Unknown'};

const sentence = text => text[0].toUpperCase() + text.slice(1);
export const actionName = action => ACTIONS[action] || sentence(String(action || 'host action').replaceAll('_', ' '));
// "3 h 12 min left" until an epoch time.
export function left(until, now = Date.now() / 1000) {
  const value = Math.max(0, Math.ceil((until - now) / 60));
  return (value >= 60 ? Math.floor(value / 60) + ' h' + (value % 60 ? ' ' + value % 60 + ' min' : '') : value + ' min') + ' left';
}
export function who(requester = {}) {
  if (requester.channel === 'ssh') return 'SSH key ' + (requester.identity || '?');
  if (!requester.session && requester.user) return 'File manager, administrator ' + requester.user;
  return 'App session ' + String(requester.session || '?').slice(0, 8);
}
const windowName = key => (key.startsWith('ssh:') ? 'SSH key ' + key.slice(4) : 'App session ' + key.slice(0, 8));

// What a waiting request needs and offers on this host.
export function requestView(request, {opens, approves}) {
  const grant = ['files_grant', 'terminal_grant'].includes(request.action), needsPassword = Boolean(request.boot_disk || request.passphrase || request.root);
  return {needsPassword, grant, sshOnly: needsPassword && !approves,
    command: 'sudo buildctl host approve ' + request.id + (grant ? ' --hours 1' : ''),
    // A window for one requester never covers what cannot be undone, the boot or a disk, or file access.
    canWindow: Boolean(opens && request.allow_key && request.undo !== 'none' && !request.boot_disk && !request.passphrase)};
}
// What is open now: {on, all (open for every requester), until (the last to end), words}. The words are for the window.
export function accessState(page, now = Date.now() / 1000) {
  if (!page) return {on: false, all: false, until: null, words: 'The host helper does not answer'};
  const windows = Object.entries(page.windows || {}).filter(([, until]) => until > now), all = windows.find(([key]) => key === '*');
  const files = [...Object.values(page.file_grants || {}), ...Object.values(page.terminal_grants || {})].filter(until => until > now);
  const until = all ? all[1] : Math.max(0, ...windows.map(([, end]) => end), ...files) || null;
  const words = all ? 'Unlocked for everyone' : windows.length ? 'Unlocked for ' + windows.length + (windows.length === 1 ? ' requester' : ' requesters') : files.length ? 'File access is open' : 'Locked';
  return {on: until != null, all: Boolean(all), until, words};
}
// How much of an open time is left, in percent. `began` is when it was opened; a helper that does not say gets the shortest
// limit it still fits in.
export function shareLeft(until, began, now = Date.now() / 1000) {
  const rest = Math.max(0, until - now), whole = Number.isFinite(began) && began < until ? until - began : (LIMITS.find(([seconds]) => seconds >= rest - 5) || LIMITS[LIMITS.length - 1])[0];
  return Math.min(100, rest / whole * 100);
}

// One signed-in administrator request with its CSRF token; throws the server's own words when it is refused.
export async function postAdmin(path, body) {
  const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
  if (!identity.ok) throw Error('Sign in required');
  const me = await identity.json();
  const response = await fetch(path, {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token}, body: JSON.stringify(body)});
  if (response.ok) return response.json().catch(() => null);
  const text = await response.text();
  let said = text;
  try { const data = JSON.parse(text); said = data.error || data.message || text; } catch {}
  throw Error(String(said || 'The server refused it (' + response.status + ')').slice(0, 200));
}

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const button = (text, key, onPress) => {
  const node = el('button', 'btn', text);
  node.type = 'button';
  node.dataset.key = key;
  node.addEventListener('click', event => { requestTouchVibration(event); onPress(); });
  return node;
};
// A clock time, with its date when it is another day.
const when = seconds => { const date = new Date(seconds * 1000), today = date.toDateString() === new Date().toDateString(); return date.toLocaleString([], today ? {timeStyle: 'short'} : {month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit'}); };
// A row of the page's shared list of secondary sections.
export function section(title) {
  const root = el('details', 'build-retained'), summary = el('summary', 'build-retained-summary'), count = el('span', 'build-retained-count'), chevron = el('span', 'build-retained-chevron', '▸'), body = el('div', 'build-retained-list');
  chevron.setAttribute('aria-hidden', 'true');
  summary.append(el('h3', '', title), count, chevron);
  root.append(summary, body);
  root.hidden = true;
  let shown = '';
  return {root, draw(rows, make, total = rows.length) {
    root.hidden = !rows.length;
    count.textContent = String(total);
    const key = JSON.stringify(rows);
    if (key !== shown) { shown = key; body.replaceChildren(...rows.map(make)); }
  }};
}

// The shield: a tick while locked, an open slash while something is unlocked, so it does not lean on its color alone.
const SHIELD = 'M12 2.5l8.5 3.2v6.1c0 4.8-3.6 8.5-8.5 9.7-4.9-1.2-8.5-4.9-8.5-9.7V5.7z';
function shield(open) {
  const box = el('span', 'ha-shield');
  box.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path class="ha-shield-body" d="' + SHIELD + '"/><path class="ha-shield-mark" d="' + (open ? 'M8.5 8.5l7 7M15.5 8.5l-7 7' : 'M8 12l3 3 5-6') + '"/></svg>';
  box.dataset.open = String(open);
  return box;
}

// Everything the page needs: {dialog, more (the two history sections), load, destroy, label, waiting, find, chip, card, approval}. `redraw` draws the page again.
export function hostAccess({redraw}) {
  let page = null, good = null, goodAt = 0, limit = 86400, stopped = false, shownOpen = '', secret = '', before = '';
  // What each waiting request's card keeps across redraws: {seconds, allow, ask, busy, message, failed, sent}.
  const states = new Map(), stateOf = id => states.get(id) || states.set(id, {seconds: 3600, allow: 3600}).get(id);
  const recent = section('Recent host actions'), changes = section('File changes outside the checkout');
  // A helper from before the approvers setting took the page's approvals.
  const hostRules = () => ({opens: (page?.window_openers || []).includes('app'), approves: (page?.approvers || ['app', 'host']).includes('app')});

  function passwordInput(id) {
    const input = el('input', 'ac-input ac-input-lg');
    input.type = 'password';
    input.autocomplete = 'off';
    input.id = id;
    input.value = secret;
    input.addEventListener('input', () => { secret = input.value; });
    return input;
  }
  function choice(label, value, onChange) {
    const node = el('select', 'ac-input');
    node.setAttribute('aria-label', label);
    for (const [seconds, text] of LIMITS) node.append(new Option(text, String(seconds)));
    node.value = String(value);
    node.addEventListener('change', () => onChange(Number(node.value)));
    return node;
  }

  // ── The window behind the shield ──
  const dialog = el('dialog', 'ha-dialog'), state = {};
  dialog.setAttribute('aria-labelledby', 'ha-title');
  const head = el('div', 'ha-head'), title = el('h3', '', 'Host access'), close = el('button', 'btn btn-icon btn-quiet ha-close', '×');
  title.id = 'ha-title';
  close.type = 'button';
  close.setAttribute('aria-label', 'Close host access');
  let mark = shield(false);
  head.append(mark, title, close);
  const words = el('p', 'ha-words'), meter = el('div', 'ha-meter'), rest = el('i');
  meter.append(rest);
  meter.setAttribute('aria-hidden', 'true');
  const opener = el('div', 'ha-opener'), field = el('label', 'ha-field'), password = passwordInput('ha-password'), time = el('div', 'ha-field'), limits = el('div', 'ha-limits');
  field.append(el('span', '', 'Host password'), password);
  limits.setAttribute('role', 'group');
  limits.setAttribute('aria-label', 'Time limit');
  for (const [seconds, text] of LIMITS) {
    const node = button(text, 'limit-' + seconds, () => { limit = seconds; paint(); });
    node.classList.add('btn-quiet');
    node.dataset.seconds = seconds;
    limits.append(node);
  }
  time.append(el('span', '', 'Unlock for'), limits);
  const unlock = button('', 'unlock', () => { void send('/api/v3/admin/host/allow', {requester: '*', seconds: limit, passphrase: secret}, true); });
  unlock.className = 'btn btn-primary';
  opener.append(field, time, unlock);
  const lock = button('Lock now', 'lock', () => { void send('/api/v3/admin/host/allow', {requester: '*', seconds: 0}); });
  lock.className = 'btn btn-primary';
  const ssh = el('p', 'ha-help'), help = el('p', 'ha-help'), note = el('p', 'ha-note'), live = el('ul', 'ha-open');
  const boot = el('section', 'ha-boot');
  let shownBoot = '';
  ssh.append('On this host it is unlocked on the server: ', el('code', '', 'sudo buildctl host allow 4'));
  note.setAttribute('role', 'status');
  dialog.append(head, words, meter, opener, lock, note, live, ssh, help, boot);
  // The native close also covers Escape and the phone's Back; focus goes back to the shield, which a redraw may have replaced.
  dialog.addEventListener('close', () => { Object.assign(state, {message: '', failed: false}); label.focus?.(); });
  close.addEventListener('click', event => { requestTouchVibration(event); dialog.close(); });
  dialog.addEventListener('click', event => { if (event.target === dialog) dialog.close(); });
  password.addEventListener('keydown', event => { if (event.key === 'Enter' && !unlock.disabled) { event.preventDefault(); unlock.click(); } });
  password.addEventListener('input', () => { if (state.failed) { Object.assign(state, {message: '', failed: false}); paint(); } });
  function show() {
    password.value = secret;
    paint();
    if (!dialog.open) dialog.showModal();
    if (!opener.hidden && !secret) password.focus();
  }
  // Sends a change from the window. Without the password nothing is sent: the helper counts every wrong entry towards its lock.
  async function send(path, body, done = false) {
    if (state.busy) return;
    if ('passphrase' in body && !body.passphrase) { Object.assign(state, {message: 'Type the host password first.', failed: true}); paint(); password.focus(); return; }
    Object.assign(state, {busy: true, message: 'Sending…', failed: false});
    paint();
    let failed = '';
    try { await postAdmin(path, body); } catch (error) { failed = error.message; }
    Object.assign(state, {busy: false, message: failed, failed: Boolean(failed)});
    await load();
    paint();
    if (done && !failed && dialog.open) dialog.close();
  }
  function openNow(now) {
    const rows = [];
    for (const [key, until] of Object.entries(page?.windows || {})) if (key !== '*' && until > now) rows.push({key, name: windowName(key), kind: 'ordinary host actions', until, path: '/api/v3/admin/host/allow', body: {requester: key, seconds: 0}, end: 'End'});
    for (const kind of ['files', 'terminal']) for (const [admin, until] of Object.entries(page?.[kind === 'files' ? 'file_grants' : 'terminal_grants'] || {})) if (until > now) {
      rows.push({key: kind + ':' + admin, name: admin, kind: kind === 'files' ? 'files outside the checkout' : 'server terminal', until, path: '/api/v3/admin/host/files/revoke', body: {admin, kind}, end: 'Revoke'});
    }
    return rows;
  }
  // The boot host's automatic container recovery: on, waiting for a deploy, guarded, paused or off.
  // Text only (textContent); the helper already bounds the reasons.
  function paintBoot() {
    const value = page?.boot || {state: 'unknown', reason: 'Host helper too old to report it', services: {}};
    const key = JSON.stringify(value);
    if (key === shownBoot) return;
    shownBoot = key;
    boot.dataset.state = value.state in BOOT_WORDS ? value.state : 'unknown';
    const head = el('div', 'ha-boot-head');
    head.append(el('strong', '', 'Boot recovery'), el('span', 'ha-boot-pill', BOOT_WORDS[boot.dataset.state]));
    const rows = [head];
    if (value.reason) rows.push(el('span', 'ha-boot-line', value.reason));
    for (const [name, service] of Object.entries(value.services || {})) {
      if (service.state === value.state && service.reason === value.reason) continue;
      rows.push(el('span', 'ha-boot-line', name + ': ' + (BOOT_WORDS[service.state] || 'Unknown') + (service.reason ? ' (' + service.reason + ')' : '')));
    }
    boot.replaceChildren(...rows);
  }
  function paint() {
    const now = Date.now() / 1000, said = accessState(page, now), {opens} = hostRules();
    paintBoot();
    dialog.dataset.on = String(said.on);
    if (mark.dataset.open !== String(said.on)) { const next = shield(said.on); mark.replaceWith(next); mark = next; }
    words.textContent = said.words + (said.on ? ', ' + left(said.until, now) + '.' : '.');
    meter.hidden = !said.on;
    if (said.on) rest.style.width = shareLeft(said.until, beganAt(said), now) + '%';
    opener.hidden = !page || !opens || said.all;
    lock.hidden = !said.all;
    ssh.hidden = !page || opens || said.all;
    for (const node of limits.children) node.setAttribute('aria-pressed', String(Number(node.dataset.seconds) === limit));
    unlock.textContent = 'Unlock for ' + LIMITS.find(([seconds]) => seconds === limit)[1];
    lock.disabled = unlock.disabled = Boolean(state.busy);
    help.textContent = page ? (said.all ? 'New host actions run without asking.' : 'While it is unlocked, new host actions run without asking.') + ' Boot, disk and no-undo changes always ask, and so do the ones already waiting.' : 'Host actions and their history show here once it answers.';
    note.textContent = state.message || '';
    note.dataset.tone = state.failed ? 'danger' : '';
    const rows = openNow(now), key = JSON.stringify([rows, state.busy]);
    if (key !== shownOpen) {
      shownOpen = key;
      live.replaceChildren(...rows.map(row => {
        const item = el('li'), text = el('span');
        text.append(el('strong', '', row.name), ' ' + row.kind + ', ', el('span', 'ha-left'));
        const end = button(row.end, 'end-' + row.key, () => { void send(row.path, row.body); });
        end.setAttribute('aria-label', row.end + ' ' + row.kind + ' for ' + row.name);
        end.disabled = Boolean(state.busy);
        item.append(text, end);
        return item;
      }));
    }
    rows.forEach((row, index) => { live.children[index].querySelector('.ha-left').textContent = left(row.until, now); });
  }
  const beganAt = said => (said.all ? page?.window_starts?.['*'] : null);

  // ── The lane ──
  // The Host lane's name chip: {root, draw}. `count` is what is being built and what waits for approval.
  function label(count) {
    const said = accessState(page), root = el('button', 'qlane ha-label');
    root.type = 'button';
    root.setAttribute('aria-haspopup', 'dialog');
    root.dataset.open = String(said.on);
    const strip = filled('span', 'ha-face', face => { face.append(shield(said.on), el('span', '', 'Host' + (count ? ' (' + count + ')' : ''))); if (said.on) face.append(el('span', 'ha-rest')); });
    root.append(...strip.faces);
    const draw = () => {
      const now = Date.now() / 1000;
      strip.fill(said.on ? shareLeft(said.until, beganAt(said), now) : 0);
      strip.each('.ha-rest', node => { node.textContent = whole(Math.max(0, said.until - now)); });
      root.setAttribute('aria-label', 'Host, ' + count + (count === 1 ? ' item. ' : ' items. ') + said.words + (said.on ? ', ' + left(said.until, now) : '') + '. Open host access');
      // Its time ran out between two reads: the shield closes by itself.
      if (said.on && said.until <= now) redraw();
    };
    draw();
    root.addEventListener('click', event => { requestTouchVibration(event); show(); });
    label.focus = () => root.isConnected && root.focus({preventScroll: true});
    return {root, draw};
  }
  const waiting = () => page?.pending || [];
  const heardAt = () => (page || !good ? null : goodAt);
  // The helper lists its newest 50 requests: when the list begins, or null when nothing is cut off.
  const listedFrom = () => ((good?.recent || []).length < 50 ? null : Math.min(...good.recent.map(request => request.created_at)));
  // Requests that were approved and have not ended.
  const going = () => (page?.recent || []).filter(request => ['approved', 'running'].includes(request.state));
  // The broker updates the helper knows, for the cards of their tasks (release-state.js); null before
  // the first answer. One failed read keeps the last good answer; heardAt() says when that was, null while it answers.
  const installs = () => good && [...new Map([...(good.recent || []), ...good.pending].filter(request => request.action === 'broker_install').map(request => [request.id, request])).values()];
  // A request with a card: one that waits or runs, or one just decided here, so its card can say how it went.
  const find = id => [...waiting(), ...going()].find(request => request.id === id) || (states.get(id)?.sent && page?.recent?.find(request => request.id === id)) || null;
  // The strip of a request's chip and card: how long it has waited, against the time it has before it expires.
  function strip(request, now) {
    if (request.state !== 'pending') {
      const tone = {done: 'success', running: 'running', approved: 'warning', failed: 'danger', denied: 'danger', expired: 'danger'}[request.state] || 'idle';
      return {tone, word: STATES[request.state] || request.state, seconds: Math.max(0, (request.decided_at || now) - request.created_at), box: '', percent: 100};
    }
    const seconds = Math.max(0, now - request.created_at);
    return {tone: 'warning', word: 'Needs approval', seconds, box: '', percent: request.expires_at ? Math.max(8, seconds / (request.expires_at - request.created_at) * 100) : 8};
  }
  const chip = request => ({jobId: request.id, name: actionName(request.action), marker: request.state === 'running' ? 'building' : 'waiting', health: () => strip(request, Date.now() / 1000)});

  // Exactly what a request does, and whether it can be undone.
  const effect = request => [el('pre', 'ha-preview', request.preview),
    el('p', 'bc-text' + (request.undo === 'none' || request.boot_disk ? ' ha-danger' : ''), (UNDO[request.undo] || request.undo) + '.' + (request.boot_disk ? ' Boot or disk change: a mistake can stop the server booting.' : ''))];

  // The decision on a waiting request: what is approved, the password where it is needed, Approve and Deny. On the request's own card and on
  // the card of the task whose broker update asks.
  function approval(request, {focus}) {
    const kept = stateOf(request.id), view = requestView(request, hostRules());
    const redrawAt = key => { redraw(); focus(key, request.id); };
    // Nothing is sent without a password it needs: the field opens here instead.
    async function act(path, data, key) {
      if (kept.busy) return;
      if ('passphrase' in data && !data.passphrase) { Object.assign(kept, {ask: true, message: 'Type the host password first.', failed: true}); redraw(); document.getElementById('ha-password-' + request.id)?.focus(); return; }
      document.activeElement?.blur?.();
      Object.assign(kept, {busy: true, message: 'Sending…', failed: false});
      redraw();
      let failed = '';
      try { await postAdmin(path, data); } catch (error) { failed = error.message; }
      Object.assign(kept, {busy: false, message: failed, failed: Boolean(failed), sent: !failed || kept.sent, ask: Boolean(failed) && 'passphrase' in data});
      await load();
      if (!stopped) { if (failed) redrawAt(key); else redraw(); }
    }
    const path = '/api/v3/admin/host/requests/' + encodeURIComponent(request.id) + '/decision', actions = el('div', 'tp-queue ha-approval'), bar = el('div', 'tp-queue-bar');
    actions.dataset.for = request.id;
    actions.setAttribute('role', 'group');
    actions.setAttribute('aria-label', 'Approval');
    actions.append(...effect(request));
    if (request.expires_at) actions.append(el('p', 'bc-text', 'Expires ' + clock(request.expires_at) + '.'));
    const decide = () => { void act(path, {decision: 'approve', ...(view.needsPassword ? {passphrase: secret} : {}), ...(view.grant ? {seconds: kept.seconds} : {})}, 'approve'); };
    // The password once it is known on this page needs no field of its own.
    if (!view.sshOnly && ((view.needsPassword && !secret) || kept.ask)) {
      const own = el('label', 'ha-field'), input = passwordInput('ha-password-' + request.id);
      own.append(el('span', '', 'Host password'), input);
      input.addEventListener('keydown', event => { if (event.key === 'Enter' && view.needsPassword) { event.preventDefault(); decide(); } });
      actions.append(own);
      kept.ask = true;
    }
    if (view.sshOnly) { const command = el('p', '', 'Approve it on the server: '); command.append(el('code', '', view.command)); actions.append(command); }
    else {
      // File and terminal access last the time chosen here.
      if (view.grant) { const time = el('label', 'ha-for', 'Open for'); time.append(choice('Time limit', kept.seconds, value => { kept.seconds = value; })); bar.append(time); }
      const approve = cardButton('Approve', 'approve', decide);
      approve.classList.add('btn-primary');
      bar.append(approve);
    }
    const deny = cardButton('Deny', 'deny', () => { void act(path, {decision: 'deny'}, 'deny'); });
    deny.classList.add('btn-danger');
    bar.append(deny);
    actions.append(bar);
    if (view.canWindow) {
      const more = el('div', 'tp-queue-bar ha-window'), time = el('label', 'ha-for', 'Or allow this requester for');
      time.append(choice('Time limit for this requester', kept.allow, value => { kept.allow = value; }));
      more.append(time, cardButton('Allow', 'window', () => { void act('/api/v3/admin/host/allow', {requester: request.allow_key, seconds: kept.allow, passphrase: secret}, 'window'); }));
      actions.append(more);
    }
    if (kept.message) { const said = el('p', 'tp-queue-note', kept.message); said.setAttribute('role', 'status'); if (kept.failed) said.dataset.tone = 'danger'; actions.append(said); }
    for (const node of actions.querySelectorAll('button')) node.disabled = Boolean(kept.busy);
    return actions;
  }
  // A request's card, in the form of a build's: what it does, who asks, then the decision.
  function card(request, {onClose, focus}) {
    const pending = request.state === 'pending';
    const root = el('article', 'build-card task-panel ha-card'), head = cardStrip(() => strip(request, Date.now() / 1000)), body = el('div', 'bc-body'), titles = el('div', 'tp-titles'), close = el('button', 'tp-close', '×');
    root.dataset.active = String(['pending', 'approved', 'running'].includes(request.state));
    root.dataset.task = 'host:' + request.id;
    close.type = 'button';
    close.setAttribute('aria-label', 'Close ' + actionName(request.action));
    close.addEventListener('click', event => { requestTouchVibration(event); onClose(); });
    head.root.append(close);
    titles.append(el('h3', 'tp-name', actionName(request.action)), el('p', 'tp-meta', 'Host action by ' + who(request.requester).replace(/^[AF]/, letter => letter.toLowerCase())));
    const caption = el('p', 'bc-row bc-caption');
    caption.append(el('span', '', 'Asked ' + clock(request.created_at)), el('span', '', pending ? '' : 'Decided ' + clock(request.decided_at || request.created_at)));
    body.append(titles, caption, ...(pending ? [] : effect(request)));
    if (request.error) body.append(el('p', 'bc-text ha-danger', request.error));
    root.append(head.root, body);
    if (!pending) return {root, draw: null};

    body.append(approval(request, {focus}));
    return {root, draw: head.draw};
  }

  async function load() {
    if (stopped) return;
    try {
      const response = await fetch('/api/v3/admin/host/requests', {credentials: 'same-origin', cache: 'no-store'});
      const data = response.ok ? await response.json() : null;
      page = Array.isArray(data?.pending) ? data : null;
      if (page) { good = page; goodAt = Date.now() / 1000; }
    } catch { page = null; }
    if (stopped) return;
    const ids = new Set(waiting().map(request => request.id));
    for (const [id, kept] of states) if (!ids.has(id) && !kept.sent && !kept.busy) states.delete(id);
    recent.draw(page?.recent || [], request => {
      const item = el('article', 'build-retained-notice');
      item.append(el('strong', '', actionName(request.action) + ': ' + (STATES[request.state] || request.state).toLowerCase()),
        el('p', '', who(request.requester) + ' · ' + when(request.created_at) + (request.decided_by ? ' · decided by ' + request.decided_by : '')), el('pre', 'ha-preview', request.preview));
      if (request.error) item.append(el('p', 'ha-danger', request.error));
      return item;
    });
    changes.draw(page?.file_log || [], entry => el('p', '', when(entry.at) + ' · ' + entry.admin + ' · ' + entry.op + ' ' + entry.path + (entry.to ? ' to ' + entry.to : '') + (entry.bytes != null ? ' (' + entry.bytes + ' bytes)' : '')));
    paint();
    // The lanes are drawn again only for news; times count on by themselves.
    const now = JSON.stringify([page?.pending, page?.windows, page?.file_grants, page?.terminal_grants, page?.window_openers, page?.approvers, !page, going(), installs()?.map(request => [request.id, request.state, request.reverted_by])]);
    if (now !== before) { before = now; redraw(); }
  }
  const timer = setInterval(() => { if (!document.hidden) void load(); }, 15000), ticker = setInterval(() => { if (dialog.open) paint(); }, 1000);
  void load();
  return {dialog, more: [recent.root, changes.root], load, label, waiting, going, installs, heardAt, listedFrom, find, chip, card, approval,
    destroy() { stopped = true; secret = password.value = ''; if (dialog.open) dialog.close(); clearInterval(timer); clearInterval(ticker); }};
}
