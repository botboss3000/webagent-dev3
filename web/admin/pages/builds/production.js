'use strict';
// Production releases on the Builds page: a release an agent or the operator asked for waits here until an administrator
// approves it, then the broker builds the stable app beside the dev builds, makes the installers and publishes it to the
// public repository. A release is turned into the job row and step read a dev build has, so its chip and its card are the
// same as theirs. The first part is pure; productionReleases() reads the broker and draws.
import {cardModel} from './card-detail.js';
import {stagesOf, stripOf, middle} from './card-stages.js';
import {cardStrip, stagePart, timeList, clock} from './build-card.js';
import {cardButton} from './queue-order.js';
import {postAdmin} from './host-access.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

// The broker's stages (build-service/production.py) and the card's tab each one is in.
const STEPS = [['export', 'Export', 0], ['credential_guard', 'Credential guard', 0], ['build', 'Stable build and tests', 1], ['installers', 'Installers', 2],
  ['push', 'Push release', 3], ['dev_tag', 'Tag dev commit', 3], ['upload', 'Upload installers', 3]];
export const PLAN = {names: ['Prepare', 'Build', 'Installers', 'Publish'], indexOf: name => STEPS.find(step => step[1] === name)?.[2] ?? -1};
const STATUS = {awaiting_approval: 'awaiting_approval', approved: 'running', running: 'running', published: 'completed', denied: 'cancelled'};
export const isOpen = release => ['awaiting_approval', 'approved', 'running'].includes(release.status);
const SHOWN = 5;

// The shortest and longest time of a stage in earlier published releases, or null.
function normalOf(name, history) {
  const times = history.map(release => release.stages?.[name]).filter(stage => stage?.started_at && stage.finished_at).map(stage => stage.finished_at - stage.started_at);
  return times.length ? [Math.min(...times), Math.max(...times)] : null;
}
const beganAt = release => { const starts = Object.values(release.stages || {}).map(stage => stage.started_at).filter(Number.isFinite); return starts.length ? Math.min(...starts) : null; };

// The job row and the step read of a release. `history` holds the published releases.
export function asJob(release, history = [], now = Date.now() / 1000) {
  const past = history.filter(other => other.id !== release.id), stopped = ['failed', 'interrupted'].includes(release.status);
  const job = {job_id: release.id, operation: 'production', status: STATUS[release.status] || release.status, created_at: release.requested_at,
    started_at: beganAt(release) ?? (isOpen(release) && release.status !== 'awaiting_approval' ? release.decided_at : null) ?? null, finished_at: release.finished_at ?? null, reason: release.error || ''};
  const steps = STEPS.map(([key, name]) => {
    const stage = release.stages?.[key], state = !stage ? 'upcoming' : stage.finished_at ? 'done' : stopped ? 'failed' : 'running';
    // A stopped stage ran until the release ended.
    const end = stage?.finished_at || (stopped ? release.finished_at : null) || now;
    return {key, name, state, seconds: stage ? Math.max(0, end - stage.started_at) : null, started_at: stage?.started_at, normal: normalOf(key, past), samples: past.length, where: stage?.where || ''};
  // A published release without a stage never needed it.
  }).filter(step => step.state !== 'upcoming' || release.status !== 'published');
  const totals = past.map(other => (other.finished_at || 0) - (beganAt(other) ?? Infinity)).filter(value => value > 0 && Number.isFinite(value));
  const ahead = steps.filter(step => step.state === 'upcoming' || step.state === 'running');
  const remaining = job.status === 'running' && ahead.length && ahead.every(step => step.normal)
    ? ahead.reduce(([low, high], step) => [low + Math.max(0, step.normal[0] - (step.seconds || 0)), high + Math.max(0, step.normal[1] - (step.seconds || 0))], [0, 0]) : null;
  return {job, read: {detail: {steps}, job_normal: totals.length ? [Math.min(...totals), Math.max(...totals)] : null, remaining_seconds: remaining}};
}
// Its color strip, in a release's own words.
export function releaseStrip(release, {job, model}, now) {
  if (release.status === 'awaiting_approval') return {tone: 'warning', word: 'Needs approval', seconds: Math.max(0, now - release.requested_at), box: '', percent: 8, moving: true};
  const strip = stripOf({job, model, now, clock});
  return release.status === 'denied' ? {...strip, word: 'Denied after', box: ''} : release.status === 'published' ? {...strip, word: 'Released in'} : strip;
}

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const LABELS = {published: 'Published', failed: 'Failed', interrupted: 'Interrupted', denied: 'Denied'};

// The releases the page knows: {live, finished, load, card, chip, find, showAll, destroy}. `redraw` draws the page again, `isStopped` says it is gone.
export function productionReleases({redraw}) {
  let page = null, asked = false, stopped = false, all = false;
  // What each card keeps across redraws: its open tab and step, the question it asks and the last answer.
  const states = new Map();
  const stateOf = id => states.get(id) || states.set(id, {}).get(id);
  const releases = () => page?.releases || [];
  const facts = release => {
    const now = Date.now() / 1000, {job, read} = asJob(release, releases().filter(other => other.status === 'published'), now);
    return {job, model: cardModel({main: job, snapshot: read, jobs: [], now, reason: job.reason}), at: now};
  };
  async function load() {
    const before = JSON.stringify([page, asked]);
    try {
      const response = await fetch('/api/v3/admin/production', {credentials: 'same-origin', cache: 'no-store'});
      const data = response.ok ? await response.json() : null;
      page = Array.isArray(data?.releases) ? data : null;
    } catch { page = null; }
    asked = true;
    // The page is drawn again only for news; times count on by themselves.
    if (!stopped && JSON.stringify([page, asked]) !== before) redraw();
  }
  async function decide(release, decision) {
    const state = stateOf(release.id);
    if (state.busy) return;
    Object.assign(state, {busy: true, message: 'Sending…', failed: false});
    redraw();
    try { await postAdmin('/api/v3/admin/production/' + encodeURIComponent(release.id) + '/decision', {decision}); Object.assign(state, {asking: false, message: ''}); }
    catch (error) { Object.assign(state, {message: error.message, failed: true}); }
    state.busy = false;
    await load();
    if (!stopped) redraw();
  }

  // The approval of a waiting release: publishing is public, so Approve asks once more.
  function approval(release, focus) {
    const state = stateOf(release.id), root = el('div', 'tp-queue'), bar = el('div', 'tp-queue-bar');
    root.dataset.for = release.id;
    root.setAttribute('role', 'group');
    root.setAttribute('aria-label', 'Approval');
    const ask = value => { state.asking = value; state.message = ''; redraw(); focus(value ? 'publish' : 'approve', release.id); };
    if (state.asking) root.append(el('p', '', 'This builds v' + release.version + ' and publishes it to the public repository. Approve it?'));
    bar.append(...(state.asking ? [cardButton('Yes, build and publish', 'publish', () => { void decide(release, 'approve'); }), cardButton('Not yet', 'approve', () => ask(false))]
      : [cardButton('Approve release', 'approve', () => ask(true)), cardButton('Deny', 'deny', () => { void decide(release, 'deny'); })]));
    if (!state.asking) bar.lastChild.dataset.tone = 'danger';
    bar.firstChild.classList.add('is-main');
    for (const node of bar.children) node.disabled = Boolean(state.busy);
    root.append(bar);
    if (state.message) { const note = el('p', 'tp-queue-note', state.message); note.setAttribute('role', 'status'); if (state.failed) note.dataset.tone = 'danger'; root.append(note); }
    return root;
  }

  // The card, in the form of a build's. `dot` gives a live marker; the caller closes it, keeps its fold open and moves the focus.
  function card(release, {open, dot, onClose, focus, refocus}) {
    const {job, model, at} = facts(release), state = stateOf(release.id), waiting = release.status === 'awaiting_approval', live = isOpen(release);
    const now = () => (live ? Date.now() / 1000 : at), parts = [], line = (className, text) => el('p', className, text);
    const root = el('article', 'build-card task-panel');
    root.dataset.active = String(live);
    root.dataset.task = 'production:' + release.id;
    const strip = cardStrip(() => releaseStrip(release, {job, model}, now()));
    if (job.status === 'running') for (const word of strip.root.querySelectorAll('.bc-word')) word.before(dot());
    parts.push(strip);
    const close = el('button', 'tp-close', '×');
    close.type = 'button';
    close.setAttribute('aria-label', 'Close production release v' + release.version);
    close.addEventListener('click', event => { requestTouchVibration(event); onClose(); });
    strip.root.append(close);
    const body = el('div', 'bc-body'), titles = el('div', 'tp-titles');
    titles.append(el('h3', 'tp-name', 'Production release v' + release.version), line('tp-meta', (release.bump ? release.bump[0].toUpperCase() + release.bump.slice(1) + ' update by ' : 'By ') + (release.requested_by || 'an unknown session')));
    body.append(titles);
    const caption = line('bc-row bc-caption'), ends = el('span');
    caption.append(el('span', '', job.started_at ? 'Started ' + clock(job.started_at) : 'Asked for at ' + clock(release.requested_at)), ends);
    const drawEnd = () => {
      const remaining = model.totals.remaining?.map(value => Math.max(0, value - (now() - at)));
      ends.textContent = release.finished_at ? LABELS[release.status] + ' ' + clock(release.finished_at) : waiting ? (page?.published_version ? 'Public now: v' + page.published_version : 'Nothing public yet')
        : remaining ? (remaining[1] <= 0 ? 'Past its usual time' : 'Public about ' + clock(now() + middle(remaining))) : 'No end time yet';
    };
    drawEnd();
    parts.push({draw: drawEnd});
    body.append(caption);
    if (release.notes) body.append(line('bc-text', release.notes));
    const read = () => stagesOf(model.rows, {job, now: now(), age: live ? now() - at : 0, plan: PLAN});
    if (waiting) body.append(approval(release, focus));
    else if (Object.keys(release.stages || {}).length) {
      const part = stagePart({read, model, picked: state.tab, pickedStep: state.step, quiet: () => null, hold: () => '',
        onPick: index => { state.tab = index; state.step = undefined; redraw(); refocus('tab', index); }, onStep: index => { state.step = index; redraw(); refocus('step', index); }});
      if (part) { parts.push(part); body.append(part.root); }
    } else if (live) body.append(line('bc-text', 'Approved. The build starts in a moment.'));
    const installers = release.installers || {};
    for (const problem of [installers.error, installers.apk].filter(Boolean)) body.append(line('bc-text bc-error', problem));
    // The fold: every clock time, then the release's own facts.
    const fold = el('details', 'tp-advanced'), summary = el('summary', '', waiting ? 'Details' : 'Every time and details'), list = el('dl', 'build-facts');
    fold.dataset.advanced = '';
    fold.open = open;
    fold.append(summary);
    if (Object.keys(release.stages || {}).length) { const times = timeList({job, read}); parts.push(times); fold.append(times.root); }
    for (const [name, value] of [['Dev commit', release.commit], ['Public commit', release.pushed_commit], ['Decided by', release.decided_by], ['Installers', installers.files?.join(', ')], ['Release ID', release.id]]) {
      if (!value) continue;
      const item = el('div', 'build-fact');
      item.append(el('dt', '', name), el('dd', '', value));
      list.append(item);
    }
    fold.append(list);
    body.append(fold);
    root.append(strip.root, body);
    const draw = () => { for (const part of parts) part.draw(); };
    draw();
    return {root, draw: live ? draw : null};
  }

  // What its lane chip says; `offset` is the broker's clock against this one. A finished one says how long ago it ended, and which is public now.
  function chip(release, offset = 0) {
    if (!isOpen(release)) {
      const end = release.finished_at || release.requested_at;
      return {jobId: release.id, name: 'v' + release.version + (release.status === 'published' && release.version === page?.published_version ? ' public' : ''), marker: null, whole: true,
        health: () => ({tone: release.status === 'published' ? 'success' : 'danger', word: LABELS[release.status] || release.status, seconds: Math.max(0, Date.now() / 1000 + offset - end), percent: 0, ago: true})};
    }
    const {job, model} = facts(release), waiting = release.status === 'awaiting_approval';
    return {jobId: release.id, name: 'v' + release.version + (waiting ? ' needs approval' : ''), marker: waiting ? 'waiting' : 'building', health: () => releaseStrip(release, {job, model}, Date.now() / 1000)};
  }
  const timer = setInterval(() => { if (!document.hidden) void load(); }, 15000);
  void load();
  return {load, card, chip, live: () => releases().filter(isOpen), find: id => releases().find(release => release.id === id) || null,
    // The finished ones, newest first: {shown, more, unavailable (the broker did not say)}.
    finished() {
      const done = releases().filter(release => !isOpen(release)), shown = all ? done : done.slice(0, SHOWN);
      return {shown, more: done.length - shown.length, unavailable: asked && !page};
    },
    showAll() { all = true; redraw(); }, destroy() { stopped = true; clearInterval(timer); }};
}
