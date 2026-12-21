'use strict';
import { makeCarousel } from '../../../components/carousel/carousel.js';
import {schedulerPanel} from './scheduler.js';
import {queueHoldBanner} from './queue-hold.js';
import {parkedPanel} from './parked.js';
import {stewardCard} from './steward.js';
import {cardModel, detailBlock, plainPhase} from './card-detail.js';
import {splitSections, checkName, isCheck, combinedParts, age as shortAge, firstLine, receiptStages, OLDER_PAGE} from './sections.js';
import {newVersionNotice} from '../../../components/new-version/new-version.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {readLoops, paintLoopsStrip} from '../dashboard/loops.js';
import { createConfigForm, createConfigList, createSelectRow } from '../../../components/config-rows/config-rows.js';

// Operator tasks carry their provenance at the end of the summary:
// "[origin=claude-code; session=<session name>; session_id=<id>]". Only the session name is shown.
// Task IDs and session names come from task summaries; they are rendered as text only.
export function provenance(summary) {
  const text = String(summary || '');
  const match = /\s*\[([^\]]*\borigin=[^\]]*)\]\s*$/.exec(text);
  const fields = Object.fromEntries((match?.[1] || '').split(';')
    .map(part => part.split('=')).filter(part => part.length > 1)
    .map(([key, ...value]) => [key.trim(), value.join('=').trim()]));
  // Session names are not stored on the server; fall back to the short session ID.
  const session = fields.session || (fields.session_id ? fields.session_id.slice(0, 8) : '');
  return {text: match ? text.slice(0, match.index) : text, origin: fields.origin || '', session, sessionId: fields.session_id || ''};
}
// The broker reports local operators as "t480" or "t480/<harness>"; local owners also show their session name.
const owner = (origin, session) => String(origin || '').startsWith('t480')
  ? origin + (session ? ' session “' + session + '”' : '')
  : origin || '—';
// A phase or status name with underscores turned into spaces.
const phaseLabel = value => String(value || 'waiting').replaceAll('_', ' ');
// A Unix timestamp in seconds as the reader's local date and time.
const when = value => Number.isFinite(value) ? new Date(value * 1000).toLocaleString() : '—';
// A start and end time as a duration in minutes, or a dash when the start is unknown.
const duration = (start, end) => Number.isFinite(start)
  ? (Math.max(0, (Number.isFinite(end) ? end : Date.now() / 1000) - start) / 60).toFixed(1) + ' min'
  : '—';
const deploymentPhases = [
  'capturing_rollback', 'stopping_loop', 'stopping_api',
  'renaming_api', 'creating_api', 'starting_api',
  'renaming_loop', 'creating_loop', 'starting_loop',
  'checking_api', 'checking_loop'
];
// The ordered build phases a job of this operation passes through.
const phasesFor = job => [
  ...(job.operation === 'build' || job.operation === 'build_deploy'
    ? ['building_api', 'building_loop'] : []),
  ...(['deploy', 'build_deploy', 'ui_deploy'].includes(job.operation)
    ? ['indexing_source'] : []),
  ...(job.operation === 'deploy' || job.operation === 'build_deploy'
    ? deploymentPhases : []),
  ...(job.operation === 'ui_deploy' ? ['switching_ui', 'checking_ui'] : []),
  ...(job.isolated ? ['promoting_checkout'] : []),
  'finished'
];
const stoppedStatuses = new Set(['failed', 'cancelled', 'stale', 'uncertain', 'interrupted']);
// Whether a job is still running, queued or waiting for a decision.
const isActive = job => job.status !== 'completed' && !stoppedStatuses.has(job.status);
// The tone, glyph and words that describe a job's status.
const stateFor = job => job.status === 'needs_decision'
  ? {tone: 'danger', icon: '⚑', label: 'Decision required · source synchronization'}
  : job.status === 'completed'
  ? {tone: 'success', icon: '⚑', label: 'Complete'}
  : stoppedStatuses.has(job.status)
    ? {tone: 'danger', icon: '⚑', label: 'Incomplete · ' + phaseLabel(job.status)}
    : {tone: 'progress', icon: '●', label: 'In progress · ' + phaseLabel(job.status)};

const FAILED = ['failed', 'stale', 'cancelled', 'uncertain', 'interrupted', 'needs_decision'];
const STALE_SECONDS = 60;
const DETAIL_TTL_MS = 10000;
const LABELS = {queued:'Queued', running:'Running', needs_decision:'Needs a decision', completed:'Completed', failed:'Failed',
  stale:'Stale', cancelled:'Cancelled', uncertain:'Uncertain — needs reconciliation', interrupted:'Interrupted'};

// Minutes with one decimal, counted in whole tenths (0.1 every 6 s).
function minutes(seconds) {
  return (Math.floor(Math.max(0, seconds || 0) / 6) / 10).toFixed(1);
}

// Seconds a running counter shows now: the snapshot's value plus the time since it was read.
function liveSeconds(base, snapshotAt, serverOffset, nowMs = Date.now()) {
  // A browser clock behind the snapshot never counts backwards.
  return (base || 0) + Math.max(0, nowMs / 1000 + serverOffset - (snapshotAt || 0));
}

// Stage rows built from a job's build phases when the broker has no stage timings for it.
function phaseStages(job) {
  const phases = phasesFor(job).filter(phase => phase !== 'finished');
  const at = phases.indexOf(job.phase);
  const cut = job.status === 'completed' ? phases.length : at >= 0 ? at : isActive(job) ? 0 : phases.length;
  // Plain step names and no range: these rows only stand in until the broker's step data arrives.
  const stage = (phase, index) => ({id: String(index + 1), stage: plainPhase(phase), seconds: null, normal: null, samples: null});
  const rows = phases.map(stage);
  // The running stand-in row counts from when its phase began (phase history), never from zero.
  const began = [...(job.phase_history || [])].reverse().find(item => item.phase === job.phase)?.at ?? job.started_at;
  if (at >= 0 && Number.isFinite(began) && isActive(job)) rows[at].seconds = Math.max(0, Date.now() / 1000 - began);
  if (job.status === 'queued') return {finished_stages: [], upcoming_stages: rows};
  return isActive(job) || job.status !== 'completed' && at >= 0
    ? {finished_stages: rows.slice(0, cut), running_stages: rows.slice(cut, cut + 1), upcoming_stages: rows.slice(cut + 1)}
    : {finished_stages: rows.slice(0, cut), upcoming_stages: rows.slice(cut)};
}

// The tasks behind the admin job rows, with the newest job of each kept as its main job.
function groupTasks(jobs) {
  const groups = new Map();
  for (const job of jobs) {
    const key = job.task_id || job.job_id;
    if (!groups.has(key)) groups.set(key, {key, task_id: job.task_id || '', jobs: []});
    groups.get(key).jobs.push(job);
  }
  const list = [...groups.values()].map(group => {
    group.jobs.sort((a, b) => (b.created_at || 0) - (a.created_at || 0));
    group.main = group.jobs[0];
    group.others = group.jobs.slice(1);
    group.active = isActive(group.main);
    group.created = group.main.created_at || 0;
    return group;
  });
  return list.sort((a, b) => taskRank(a) - taskRank(b)
    || (taskRank(a) === 3 ? b.created - a.created : a.created - b.created));
}

// The queue order: running, then queued, then needs a decision, then finished newest first.
function taskRank(group) {
  const status = group.main.status;
  return status === 'running' ? 0 : status === 'queued' ? 1 : status === 'needs_decision' ? 2 : 3;
}

// A task's main job, its snapshot and the time counted since that snapshot was read.
function jobProgress(group, detail) {
  const main = group.main;
  // Server clock minus browser clock, measured when the answer arrived (clientAt); measuring it at each draw
  // would make every read look fresh and hide a silent broker.
  const offset = Number.isFinite(detail?.now) && Number.isFinite(detail?.clientAt) ? detail.now - detail.clientAt : 0;
  const job = (detail?.task?.jobs || []).find(item => item.job_id === main.job_id);
  const live = isActive(main);
  const age = live && job?.snapshot_at ? liveSeconds(0, job.snapshot_at, offset) : 0;
  return {job, snapshot: job?.snapshot || {}, live, age, offset, snapshotAt: job?.snapshot_at};
}

// How long a task has been building or finished in, from its start time or its snapshot.
function taskElapsed(group, detail) {
  const main = group.main;
  const progress = jobProgress(group, detail);
  const start = main.started_at || main.created_at;
  if (Number.isFinite(start)) {
    const end = Number.isFinite(main.finished_at) ? main.finished_at : Date.now() / 1000 + progress.offset;
    return Math.max(0, end - start);
  }
  return ((progress.snapshot.job_seconds || 0) + progress.age) || 0;
}

// How long one job of the task took, or a dash when it never started.
function jobSeconds(job) {
  const start = job.started_at || job.created_at;
  if (!Number.isFinite(start)) return null;
  return Math.max(0, (Number.isFinite(job.finished_at) ? job.finished_at : Date.now() / 1000) - start);
}

// The steps a task ran before release, oldest first, then its newest release (null until finish).
// A check is named by its kind (compile, full test, page test, broker Python) from the job row, or from
// the step detail of the task's progress read when the row does not carry it.
function preReleaseSteps(jobs, detail) {
  const ordered = [...jobs].sort((a, b) => (a.created_at || 0) - (b.created_at || 0));
  const release = ordered.filter(job => !isCheck(job)).pop() || null;
  const checkOf = job => (detail?.task?.jobs || []).find(item => item.job_id === job.job_id)?.snapshot?.detail?.check;
  return [...ordered.filter(isCheck).map(job => ({job, name: checkName(job, checkOf(job))})),
    {job: release, name: 'Release'}];
}

// The always-visible Before release list of a task card: each check, then the release.
function beforeRelease(jobs, detail) {
  const box = document.createElement('div');
  box.className = 'tp-steps';
  const title = document.createElement('h4');
  title.textContent = 'Before release';
  box.append(title);
  for (const {job, name} of preReleaseSteps(jobs, detail)) {
    const tone = job ? stateFor(job).tone : 'idle';
    const row = document.createElement('div');
    row.className = 'tp-step';
    row.dataset.tone = tone;
    const glyph = document.createElement('span');
    glyph.className = 'tp-step-glyph';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.textContent = tone === 'success' ? '✓' : tone === 'danger' ? '!' : tone === 'idle' ? '○' : '●';
    const label = document.createElement('span');
    label.className = 'tp-step-name';
    label.textContent = name;
    const id = document.createElement('span');
    id.className = 'tp-step-id';
    id.textContent = job ? String(job.job_id || '').slice(0, 8) : '';
    const state = document.createElement('span');
    state.className = 'tp-step-state';
    state.textContent = job ? LABELS[job.status] || job.status : 'Not started';
    const seconds = job ? jobSeconds(job) : null;
    const time = document.createElement('span');
    time.className = 'tp-step-time';
    time.textContent = seconds == null ? '—' : minutes(seconds) + ' min';
    row.append(glyph, label, id, state, time);
    box.append(row);
    // A combined check lists its parts under its row (sections.js combinedParts).
    const parts = job ? combinedParts(job) : [];
    if (parts.length) {
      const line = document.createElement('p');
      line.className = 'tp-step-parts';
      parts.forEach((part, index) => {
        const item = document.createElement('span');
        item.dataset.tone = part.tone;
        item.textContent = (index ? ' · ' : '') + part.text;
        line.append(item);
      });
      box.append(line);
    }
  }
  return box;
}

export function mountBuilds(panel, onStatus = () => {}) {
  let stopped = false;
  let loading = false;
  let snapshot = {jobs: [], containers: {}};
  // The last list answer this tab kept (sessionStorage), drawn at once on the next visit; null once a
  // fresh answer arrived. Older releases shown ("See older builds") and finished cards opened in full.
  const SAVED_KEY = 'v3-builds-last-answer';
  let savedAt = null;
  let olderShown = 0;
  const expanded = new Set();
  let olderJobs = [];
  const cancelRequests = new Map();
  const cancelMessages = new Map();
  const cancelling = new Set();
  const details = new Map();
  const detailAt = new Map();
  const detailPending = new Set();
  // When each task's progress was first asked for (client seconds), for "Broker did not answer for …".
  const detailAsked = new Map();
  // Task cards whose "All steps" list is open; kept across the five-second refresh.
  const allSteps = new Set();
  let tickers = [];
  let panelNodes = [];
  let stripSync = () => {};
  let flashTimer = null;
  panel.replaceChildren();
  const update = document.createElement('button');
  update.type = 'button';
  update.className = 'build-update';
  update.textContent = '↻';
  update.setAttribute('aria-label', 'Refresh builds');
  update.title = 'Refresh builds';
  const status = document.createElement('p');
  status.className = 'build-summary';
  status.setAttribute('role', 'status');
  const spinner = document.createElement('span');
  spinner.className = 'build-loading-spinner';
  spinner.setAttribute('aria-hidden', 'true');
  status.append(spinner, 'Loading builds…');
  const list = document.createElement('div');
  list.className = 'build-list';
  list.setAttribute('aria-label', 'Development builds');
  const leftovers = document.createElement('details');
  leftovers.className = 'build-retained';
  leftovers.setAttribute('aria-label', 'Retained tasks needing investigation');
  const leftoverSummary = document.createElement('summary');
  leftoverSummary.className = 'build-retained-summary';
  const leftoverTitle = document.createElement('h3');
  leftoverTitle.textContent = 'Retained tasks needing investigation';
  const leftoverCount = document.createElement('span');
  leftoverCount.className = 'build-retained-count';
  const leftoverChevron = document.createElement('span');
  leftoverChevron.className = 'build-retained-chevron';
  leftoverChevron.setAttribute('aria-hidden', 'true');
  leftoverChevron.textContent = '▸';
  const leftoverList = document.createElement('div');
  leftoverList.className = 'build-retained-list';
  leftoverSummary.append(leftoverTitle, leftoverCount, leftoverChevron);
  leftovers.append(leftoverSummary, leftoverList);
  leftovers.hidden = true;
  // Blocker-board notes sessions left on each other's tasks; hidden when there are none.
  const board = document.createElement('details');
  board.className = 'build-retained';
  board.setAttribute('aria-label', 'Board notes');
  const boardSummary = document.createElement('summary');
  boardSummary.className = 'build-retained-summary';
  const boardTitle = document.createElement('h3');
  boardTitle.textContent = 'Board notes';
  const boardCount = document.createElement('span');
  boardCount.className = 'build-retained-count';
  const boardChevron = leftoverChevron.cloneNode(true);
  const boardList = document.createElement('div');
  boardList.className = 'build-retained-list';
  boardSummary.append(boardTitle, boardCount, boardChevron);
  board.append(boardSummary, boardList);
  board.hidden = true;
  const reviewed = new Set();
  const reviewErrors = new Map();
  const synchronization = document.createElement('div');
  synchronization.setAttribute('role', 'status');
  const toolbar = document.createElement('div');
  toolbar.className = 'build-toolbar';
  toolbar.append(update);
  const scheduler = schedulerPanel();
  // The scheduler's own resource sentence is replaced by the tiles at the top of the page.
  scheduler.root.querySelector(':scope > p').hidden = true;
  const loopStrip = document.createElement('section');
  loopStrip.className = 'bq-loops';
  loopStrip.setAttribute('aria-label', 'Agent loops');
  loopStrip.hidden = true;
  const resources = document.createElement('section');
  resources.className = 'bq-resources';
  resources.setAttribute('aria-label', 'Build host resources');
  // The three secondary sections share one bordered list of identical disclosure rows.
  const more = document.createElement('div');
  more.className = 'bq-more';
  more.append(...scheduler.root.querySelectorAll(':scope > details.build-retained'), board, leftovers);
  const hold = queueHoldBanner(() => { void load(); });
  const parked = parkedPanel(() => { void load(); });
  const steward = stewardCard();
  // Auditors: the four auditor assignments live in config/system/build-audit.json.
  const auditorRoles = [
    ['prebuild', 'Pre-build auditor', 'Audits the request and intent before the build runs.', 'prebuild_audit'],
    ['postbuild', 'Post-build auditor', 'Audits the evidence and result after the build deploys.', 'postbuild_audit'],
    ['second', 'Second auditor (high tier)', 'Reviews high-tier builds after the post-build auditor.', 'postbuild_audit'],
    ['docs', 'Docs auditor', 'Judges whether the docs pages covering a build needed an edit (Haiku 5.5, low effort).', 'docs_audit']
  ];
  // A collapsed disclosure whose heading shows how many auditors are saved and whether edits are unsaved.
  const auditors = document.createElement('details');
  auditors.className = 'build-auditors';
  auditors.setAttribute('aria-label', 'Build auditors');
  const auditorsSummary = document.createElement('summary');
  auditorsSummary.className = 'build-auditors-summary';
  const auditorsChevron = document.createElement('span');
  auditorsChevron.className = 'build-auditors-chevron';
  auditorsChevron.setAttribute('aria-hidden', 'true');
  auditorsChevron.textContent = '▸';
  const auditorsTitle = document.createElement('h3');
  auditorsTitle.className = 'build-auditors-title';
  auditorsTitle.textContent = 'Auditors';
  const auditorsCount = document.createElement('span');
  auditorsCount.className = 'build-auditors-count';
  const auditorsUnsaved = document.createElement('span');
  auditorsUnsaved.className = 'build-auditors-unsaved';
  auditorsUnsaved.textContent = 'Unsaved changes';
  auditorsUnsaved.hidden = true;
  auditorsSummary.append(auditorsChevron, auditorsTitle, auditorsCount, auditorsUnsaved);
  const auditorsStatus = document.createElement('p');
  auditorsStatus.className = 'build-auditors-status';
  auditorsStatus.setAttribute('role', 'status');
  auditorsStatus.hidden = true;
  const auditorForm = createConfigForm(auditors, { saveLabel: 'Save auditors', showDirty: false, onSave: saveAuditors });
  auditors.append(auditorsSummary, auditorsStatus);
  const auditorsList = createConfigList(auditors, {label: 'Build auditors'});
  const auditorRows = new Map();
  const auditorWarnings = new Map();
  const auditorAbilities = new Map();
  const auditorModels = new Map();
  let auditorDigest = '';
  let auditorConfig = {prebuild: '', postbuild: '', second: '', docs: ''};
  let auditorRoster = [];
  let auditorBuilt = false;
  let auditorRefresh = 0;
  // The model family is the first word of the model id after any vendor prefix.
  function modelFamily(model) {
    const short = String(model || '').split('/').pop().split(':')[0];
    return short.split(/[._-]/)[0].toLowerCase();
  }
  // The heading counts saved auditors only; unsaved choices show as "Unsaved changes" until Save.
  function paintAuditorsHeading() {
    const values = auditorForm.values();
    const saved = auditorRoles.filter(([role]) => auditorConfig[role]).length;
    auditorsCount.textContent = '· ' + saved + '/' + auditorRoles.length + ' enabled';
    auditorsUnsaved.hidden = !auditorBuilt || auditorRoles.every(([role]) => (values[role] || '') === (auditorConfig[role] || ''));
  }
  async function saveAuditors(values) {
    auditorsStatus.hidden = true;
    const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!identity.ok) throw Error('Sign in required');
    const me = await identity.json();
    const config = {prebuild: values.prebuild || '', postbuild: values.postbuild || '', second: values.second || '', docs: values.docs || ''};
    if (typeof auditorConfig._instructions === 'string') config._instructions = auditorConfig._instructions;
    const response = await fetch('/api/v3/admin/configuration/build_audit', {
      method: 'PUT', credentials: 'same-origin', cache: 'no-store',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
      body: JSON.stringify({expected_digest: auditorDigest, config})
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) throw Error(data.error || data.message || 'Not saved (' + response.status + ')');
    auditorDigest = data.digest || auditorDigest;
    auditorConfig = config;
    paintAuditorsHeading();
    void refreshAuditorWarnings();
  }
  async function loadAuditors() {
    try {
      const [settingResponse, rosterResponse] = await Promise.all([
        fetch('/api/v3/admin/configuration/build_audit', {credentials: 'same-origin', cache: 'no-store'}),
        fetch('/api/v3/models/agents', {credentials: 'same-origin', cache: 'no-store'})
      ]);
      if (!settingResponse.ok) throw Error('Auditor settings unavailable (' + settingResponse.status + ')');
      const setting = await settingResponse.json();
      if (stopped) return;
      auditorConfig = setting.config && typeof setting.config === 'object' ? setting.config : {};
      auditorDigest = setting.digest || '';
      if (!rosterResponse.ok) throw Error('Agent list unavailable (' + rosterResponse.status + ')');
      const roster = await rosterResponse.json();
      if (!Array.isArray(roster.agents)) throw Error('Agent list response is invalid');
      if (stopped) return;
      auditorRoster = roster.agents;
      buildAuditorRows();
      void refreshAuditorWarnings();
    } catch (error) {
      if (!stopped) { auditorsStatus.hidden = false; auditorsStatus.textContent = error.message; }
    }
  }
  function buildAuditorRows() {
    if (auditorBuilt) return;
    auditorBuilt = true;
    const options = [['', 'None'], ...auditorRoster.map(agent => [agent.id, agent.name || agent.id])];
    for (const [role, title, hint] of auditorRoles) {
      const row = createSelectRow(auditorsList, {title, hint, options, value: '', key: role, form: auditorForm});
      const warning = document.createElement('p');
      warning.className = 'build-auditor-warning';
      warning.setAttribute('role', 'status');
      warning.hidden = true;
      row.row.append(warning);
      auditorWarnings.set(role, warning);
      auditorRows.set(role, row);
      const current = typeof auditorConfig[role] === 'string' ? auditorConfig[role] : '';
      row.setValue(current);
      auditorForm.set(role, current, true);
      row.control.addEventListener('change', () => { paintAuditorsHeading(); void refreshAuditorWarnings(); });
    }
    auditorForm.attach();
    paintAuditorsHeading();
  }
  function loadAuditorAbilities(id) {
    if (!id) return Promise.resolve(null);
    if (!auditorAbilities.has(id)) {
      auditorAbilities.set(id, fetch('/api/v3/agents/' + encodeURIComponent(id) + '/abilities', {credentials: 'same-origin', cache: 'no-store'})
        .then(response => response.ok ? response.json() : null).catch(() => null));
    }
    return auditorAbilities.get(id);
  }
  function loadAuditorModel(id) {
    if (!id) return Promise.resolve(null);
    if (!auditorModels.has(id)) {
      // The roster's model for the default (auto) chat mode, else its Default, as {model}.
      auditorModels.set(id, fetch('/api/v3/models/agents/' + encodeURIComponent(id) + '/model-draft', {credentials: 'same-origin', cache: 'no-store'})
        .then(response => response.ok ? response.json() : null)
        .then(data => {
          const roster = data?.draft?.roster || {};
          const entry = roster.mode_models?.auto || roster.roles?.standard?.entry_id;
          const name = entry && data?.models?.[entry]?.name;
          return typeof name === 'string' && name ? {model: name} : null;
        }).catch(() => null));
    }
    return auditorModels.get(id);
  }
  function setAuditorWarning(role, lines) {
    const warning = auditorWarnings.get(role);
    if (!warning) return;
    warning.textContent = lines.join(' ');
    warning.hidden = !lines.length;
  }
  async function refreshAuditorWarnings() {
    if (stopped || !auditorBuilt) return;
    const ticket = ++auditorRefresh;
    const selected = Object.fromEntries(auditorRoles.map(([role]) => [role, auditorRows.get(role)?.getValue() || '']));
    const [prebuild, postbuild, second, docs, postModel, secondModel] = await Promise.all([
      loadAuditorAbilities(selected.prebuild), loadAuditorAbilities(selected.postbuild),
      loadAuditorAbilities(selected.second), loadAuditorAbilities(selected.docs),
      loadAuditorModel(selected.postbuild), loadAuditorModel(selected.second)
    ]);
    if (stopped || ticket !== auditorRefresh) return;
    const lacks = (data, ability) => {
      if (!data) return false;
      const entry = (Array.isArray(data.abilities) ? data.abilities : []).find(item => item && item.id === ability);
      return !entry || entry.available !== true;
    };
    setAuditorWarning('prebuild', selected.prebuild && lacks(prebuild, 'prebuild_audit')
      ? ['This agent lacks the pre-build audit ability (prebuild_audit).'] : []);
    setAuditorWarning('postbuild', selected.postbuild && lacks(postbuild, 'postbuild_audit')
      ? ['This agent lacks the post-build audit ability (postbuild_audit).'] : []);
    setAuditorWarning('docs', selected.docs && lacks(docs, 'docs_audit')
      ? ['This agent lacks the docs audit ability (docs_audit).'] : []);
    const lines = [];
    if (selected.second && lacks(second, 'postbuild_audit')) lines.push('This agent lacks the post-build audit ability (postbuild_audit).');
    const postFamily = modelFamily(postModel?.model);
    const secondFamily = modelFamily(secondModel?.model);
    if (selected.postbuild && selected.second && postFamily && secondFamily && postFamily === secondFamily) {
      lines.push('Same model family as the post-build auditor (' + postFamily + '); the second auditor should use a different family where possible.');
    }
    setAuditorWarning('second', lines);
  }
  // A tab left open across a UI release offers a reload instead of showing the old card.
  const newVersion = newVersionNotice();
  panel.append(newVersion.root, toolbar, hold.root, parked.root, steward.root, resources, loopStrip, status, synchronization, auditors, list, scheduler.root, more);

  // Draws the scheduler mode, free memory, reserve, pressure and disk use as small tiles at the top.
  function renderResources() {
    const mib = bytes => Number.isFinite(bytes) ? (bytes / 1024 ** 3).toFixed(1) + ' GiB' : '—';
    const res = snapshot.resources || {};
    const host = res.host || {};
    const tone = value => !Number.isFinite(value) ? '' : value >= 80 ? 'danger' : value >= 40 ? 'warning' : 'success';
    const percent = value => Number.isFinite(value) ? value + '%' : '—';
    // The Docker guard starts deleting at 80% disk use.
    const diskTone = value => !Number.isFinite(value) ? '' : value >= 90 ? 'danger' : value >= 80 ? 'warning' : 'success';
    const tiles = [
      ['Scheduler', snapshot.scheduler?.mode || 'unavailable', ''],
      ['Available RAM', mib(host.available), ''],
      ['Host reserve', mib(res.reserve), ''],
      ['Memory pressure', percent(host.pressure?.memory), tone(host.pressure?.memory)],
      ['CPU pressure', percent(host.pressure?.cpu), tone(host.pressure?.cpu)],
      ['Disk used', percent(host.disk_percent), diskTone(host.disk_percent)]
    ];
    resources.replaceChildren();
    for (const [label, value, level] of tiles) {
      const tile = document.createElement('div');
      tile.className = 'bq-res';
      if (level) tile.dataset.tone = level;
      const term = document.createElement('span');
      term.className = 'bq-res-label';
      term.textContent = label;
      const amount = document.createElement('span');
      amount.className = 'bq-res-value';
      amount.textContent = value;
      tile.append(term, amount);
      resources.append(tile);
    }
  }

  const fact = (facts, label, value) => {
    const item = document.createElement('div');
    item.className = 'build-fact';
    const term = document.createElement('dt');
    term.textContent = label;
    const description = document.createElement('dd');
    description.textContent = String(value ?? '—');
    item.append(term, description);
    facts.append(item);
  };
  function showSynchronization(target, report) {
    target.replaceChildren();
    if (!report?.total && report?.status !== 'unavailable') return;
    const title = document.createElement('p');
    title.textContent = report.status === 'unavailable'
      ? 'Source synchronization could not be checked.'
      : report.total + ' source files differ from the deployed release; ' + report.affected + ' touched by this build, ' + report.promotion_conflicts + ' promotion conflicts.';
    const guidance = document.createElement('p');
    guidance.textContent = report.guidance || '';
    const files = document.createElement('ul');
    for (const file of report.files || []) {
      const row = document.createElement('li');
      row.textContent = file.path + ' · ' + file.kind + (file.promotion_conflict ? ' · promotion conflict' : '');
      files.append(row);
    }
    target.append(title, guidance, files);
    if (report.next_offset != null) {
      const more = document.createElement('p');
      more.textContent = 'More files are available in the agent preflight report.';
      target.append(more);
    }
  }
  // The task name: the broker task name once read, otherwise the job summary without its provenance.
  function groupName(group) {
    const detail = details.get(group.task_id);
    const origin = provenance(group.main.summary);
    return detail?.task?.name || origin.text || group.task_id || group.main.job_id.slice(0, 8);
  }
  // How many running or queued tasks sit before and after this one, naming the queue ahead for a queued task.
  function aheadText(group, index, total, jobSnapshot) {
    const ahead = index, behind = total - index - 1;
    if (group.main.status === 'queued' && (jobSnapshot.queued_behind || []).length) {
      const names = jobSnapshot.queued_behind
        .map(other => other.name || other.task_id || String(other.job_id || '').slice(0, 8)).join(', ');
      return ahead + ' ahead: ' + names + ' · ' + behind + ' behind';
    }
    return ahead + ' ahead · ' + behind + ' behind';
  }
  // One transparent chevron over a faded queue edge, present only while that side can scroll.
  function chevronButton(glyph, label, side) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'qchev qchev-' + side;
    button.textContent = glyph;
    button.setAttribute('aria-label', label);
    button.title = label;
    return button;
  }
  // One chip of the queue strip: its place, status dot, task name and elapsed time.
  function queueChip(group, index, total) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'qchip';
    chip.dataset.tone = stateFor(group.main).tone;
    const number = document.createElement('span');
    number.className = 'qchip-num';
    number.textContent = '#' + (index + 1);
    const dot = document.createElement('span');
    dot.className = 'qdot';
    dot.setAttribute('aria-hidden', 'true');
    const name = document.createElement('span');
    name.className = 'qchip-name';
    name.textContent = groupName(group);
    const time = document.createElement('span');
    time.className = 'qchip-time';
    time.textContent = minutes(taskElapsed(group, details.get(group.task_id))) + ' min';
    chip.append(number, dot, name, time);
    chip.setAttribute('aria-label', 'Task ' + (index + 1) + ' of ' + total + ': ' + groupName(group)
      + ', ' + (LABELS[group.main.status] || group.main.status));
    chip.addEventListener('click', () => revealPanel(group.key));
    return chip;
  }
  // The queue-compatibility check kept from the previous card, as one compact block.
  function preflightSection(report) {
    const section = document.createElement('section');
    section.className = 'tp-preflight';
    section.setAttribute('aria-label', 'Queue compatibility');
    const title = document.createElement('h4');
    title.textContent = 'Queue compatibility · ' + phaseLabel(report.status);
    const note = document.createElement('p');
    note.textContent = 'Checked before compilation. Shared builds are rechecked at admission, with up to eight tasks per build.';
    section.append(title, note);
    const peers = document.createElement('ul');
    for (const peer of report.peers || []) {
      const row = document.createElement('li');
      row.append(document.createTextNode(peer.job_id + ' · ' + peer.reason));
      if (peer.paths?.length) {
        const files = document.createElement('div');
        files.textContent = (peer.conflict_count ? 'Conflicting files: ' : 'Overlapping files: ')
          + peer.paths.join(', ') + (peer.paths_truncated ? ' (more files omitted)' : '');
        row.append(files);
      }
      peers.append(row);
    }
    section.append(peers);
    if (!(report.peers || []).length && report.status === 'checked') {
      const empty = document.createElement('p');
      empty.textContent = 'No other pending tasks to compare.';
      section.append(empty);
    }
    if (report.truncated || report.status === 'unavailable') {
      const partial = document.createElement('p');
      partial.textContent = report.status === 'unavailable'
        ? 'Source comparison unavailable; admission will check again.'
        : 'Partial queue preview; more comparisons are available on other job cards.';
      section.append(partial);
    }
    return section;
  }
  // The full build-phase list with each step's state and time.
  function phaseList(job) {
    const phases = document.createElement('ol');
    phases.className = 'build-phases';
    phases.setAttribute('aria-label', 'Build phases and current step');
    const sequence = phasesFor(job);
    const currentIndex = sequence.indexOf(job.phase);
    const history = new Map((job.phase_history || []).map(item => [item.phase, item.at]));
    for (const [index, phase] of sequence.entries()) {
      const row = document.createElement('li');
      const completed = history.has(phase) && (index < currentIndex || job.status === 'completed');
      const stoppedHere = phase === job.phase && stoppedStatuses.has(job.status);
      const current = phase === job.phase && !stoppedHere && job.status !== 'completed';
      row.className = stoppedHere ? 'stopped' : current ? 'current' : completed ? 'completed' : 'upcoming';
      if (current || stoppedHere) row.setAttribute('aria-current', 'step');
      const state = stoppedHere ? 'stopped here' : current ? 'current step' : completed ? 'complete' : 'upcoming';
      row.textContent = phaseLabel(phase) + ' · ' + state
        + (history.has(phase) ? ' · ' + when(history.get(phase)) : '');
      phases.append(row);
    }
    return phases;
  }
  // The task's older jobs, each with its kind, short ID, state and duration.
  function otherJobs(group) {
    const box = document.createElement('div');
    box.className = 'tp-jobs';
    const title = document.createElement('h4');
    title.textContent = 'Other jobs of this task';
    box.append(title);
    for (const job of group.others) {
      const row = document.createElement('div');
      row.className = 'tp-job';
      row.dataset.tone = stateFor(job).tone;
      const kind = document.createElement('span');
      kind.className = 'tp-job-kind';
      kind.textContent = phaseLabel(job.operation || (job.check ? 'check ' + job.check : 'job'));
      const id = document.createElement('span');
      id.className = 'tp-job-id';
      id.textContent = String(job.job_id || '').slice(0, 8);
      const state = document.createElement('span');
      state.className = 'tp-job-state';
      state.textContent = LABELS[job.status] || job.status;
      const seconds = jobSeconds(job);
      const time = document.createElement('span');
      time.className = 'tp-job-time';
      time.textContent = seconds == null ? '—' : minutes(seconds) + ' min';
      row.append(kind, id, state, time);
      box.append(row);
    }
    return box;
  }
  // Everything the old build card carried: facts, containers, sync, phases, log, stop and other jobs.
  function advancedSection(group, main, ownerText, open) {
    const advanced = document.createElement('details');
    advanced.className = 'tp-advanced';
    advanced.dataset.advanced = '';
    if (open) advanced.open = true;
    const summary = document.createElement('summary');
    summary.textContent = 'Advanced · job details';
    advanced.append(summary);
    const facts = document.createElement('dl');
    facts.className = 'build-facts';
    if (main.phase !== 'finished') fact(facts, 'Current phase', phaseLabel(main.phase));
    fact(facts, 'Rust tests', main.rust_tests?.status || 'not started');
    fact(facts, 'Test result', main.rust_tests?.summary || 'Awaiting a confirmed test result');
    fact(facts, 'Started', when(main.started_at || main.created_at));
    fact(facts, 'Elapsed', duration(main.created_at, main.finished_at));
    fact(facts, 'Job ID', main.job_id);
    fact(facts, 'Task ID', main.task_id || '—');
    fact(facts, 'Owner', ownerText);
    fact(facts, 'Input digest', main.inputs_sha256 || '—');
    for (const role of ['api', 'loop']) {
      const container = snapshot.containers?.[role] || {};
      fact(facts, 'Current ' + role.toUpperCase() + ' container',
        [container.state, container.health].filter(Boolean).join(' / ') || 'Unavailable');
    }
    advanced.append(facts);
    const sourceStatus = document.createElement('div');
    showSynchronization(sourceStatus, main.synchronization);
    advanced.append(sourceStatus);
    // A queued job has no failure reason; it shows why it waits instead.
    if (main.reason || main.waiting_reason) {
      const reason = document.createElement('p');
      reason.className = 'build-reason';
      reason.textContent = main.reason || 'Waiting: ' + main.waiting_reason;
      advanced.append(reason);
    }
    if (main.queue_preflight) advanced.append(preflightSection(main.queue_preflight));
    const phaseTitle = document.createElement('h4');
    phaseTitle.textContent = 'Build phases';
    advanced.append(phaseTitle, phaseList(main));
    if (main.log) {
      const logTitle = document.createElement('h4');
      logTitle.textContent = 'Sanitized build log excerpt';
      const log = document.createElement('pre');
      log.className = 'tp-log';
      log.textContent = main.log;
      advanced.append(logTitle, log);
    }
    // The whole report, with the long lists a compact status result only counts, is here for the user.
    const report = document.createElement('p');
    report.className = 'tp-report';
    const reportHref = '/api/v3/admin/builds/' + encodeURIComponent(main.job_id) + '/result';
    const openReport = document.createElement('a');
    openReport.href = reportHref;
    openReport.target = '_blank';
    openReport.rel = 'noopener';
    openReport.textContent = 'Open full report (JSON)';
    const downloadReport = document.createElement('a');
    downloadReport.href = reportHref;
    downloadReport.download = 'build-' + String(main.job_id).slice(0, 8) + '.json';
    downloadReport.textContent = 'Download full report';
    report.append(openReport, ' · ', downloadReport);
    advanced.append(report);
    const actions = document.createElement('div');
    actions.className = 'tp-actions';
    const cancellation = main.cancellation || {};
    if (cancellation.available
      || (cancellation.requested && !stoppedStatuses.has(main.status) && main.status !== 'completed')) {
      const cancel = document.createElement('button');
      cancel.type = 'button';
      cancel.textContent = cancellation.requested ? 'Stop requested'
        : cancellation.mode === 'queued' ? 'Cancel queued job'
        : cancellation.mode === 'deployment_stop' ? 'Request deployment stop' : 'Stop build';
      cancel.disabled = cancellation.requested || cancelling.has(main.job_id);
      cancel.addEventListener('click', async () => {
        const affected = cancellation.affected_job_ids || [main.job_id];
        const warning = (affected.length > 1 ? 'This stops all ' + affected.length + ' jobs in the shared build. ' : '')
          + (cancellation.mode === 'deployment_stop' ? 'Deployment effects have started. Stopping may leave an uncertain release requiring reconciliation. ' : '')
          + 'Request stop?';
        if (!window.confirm(warning)) return;
        const requestId = cancelRequests.get(main.job_id) || crypto.randomUUID();
        cancelRequests.set(main.job_id, requestId);
        cancelling.add(main.job_id);
        cancelMessages.set(main.job_id, 'Requesting stop…');
        render();
        try {
          const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
          if (!identity.ok) throw Error('Sign in required');
          const me = await identity.json();
          if (!me.is_admin || stopped) throw Error('Administrator access required');
          const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(main.job_id) + '/cancel', {
            method: 'POST', credentials: 'same-origin',
            headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
            body: JSON.stringify({request_id: requestId, expected_job_ids: affected})
          });
          const result = await response.json();
          if (!response.ok) throw Error(result.error || 'Stop request unavailable (' + response.status + ')');
          cancelMessages.set(main.job_id, 'Stop result: ' + phaseLabel(result.disposition));
        } catch (error) {
          cancelMessages.set(main.job_id, error.message + '. Update status before retrying the same request.');
        } finally {
          cancelling.delete(main.job_id);
          if (!stopped) { render(); void load(); }
        }
      });
      actions.append(cancel);
    }
    if (cancelMessages.has(main.job_id)) {
      const note = document.createElement('p');
      note.setAttribute('role', 'status');
      note.textContent = cancelMessages.get(main.job_id);
      actions.append(note);
    }
    if (actions.childNodes.length) advanced.append(actions);
    if (group.others.length) advanced.append(otherJobs(group));
    return advanced;
  }
  // One task's panel: live stages and counters, with every receipt detail inside Advanced.
  // `place` is the task's spot among running and queued jobs ({index, total}), or null: a finished card or one
  // waiting for a decision shows no position.
  function taskPanel(group, place, first, openKeys, linkedId) {
    const main = group.main;
    const detail = details.get(group.task_id);
    const progress = jobProgress(group, detail);
    const jobSnapshot = progress.snapshot;
    const live = progress.live;
    const ageNow = () => (progress.snapshotAt ? liveSeconds(0, progress.snapshotAt, progress.offset) : 0);
    const origin = provenance(main.summary);
    const ownerText = owner(main.origin || origin.origin, origin.session);
    const tone = stateFor(main).tone;
    const card = document.createElement('article');
    card.className = 'build-card task-panel';
    card.dataset.status = tone;
    card.dataset.active = String(live);
    card.dataset.task = group.key;
    if (group.jobs.some(job => job.job_id === linkedId)) card.classList.add('linked');
    if (first && live) card.classList.add('tp-accent');
    const head = document.createElement('header');
    head.className = 'tp-head';
    const glyph = document.createElement('span');
    glyph.className = 'tp-glyph' + (main.status === 'running' ? ' tp-spin' : '');
    glyph.textContent = tone === 'success' ? '✓' : tone === 'danger' ? '!' : '●';
    glyph.setAttribute('role', 'img');
    glyph.setAttribute('aria-label', stateFor(main).label);
    const titles = document.createElement('div');
    titles.className = 'tp-titles';
    const name = document.createElement('strong');
    name.className = 'tp-name';
    name.textContent = groupName(group);
    const meta = document.createElement('span');
    meta.className = 'tp-meta';
    meta.textContent = (group.task_id || main.job_id) + ' · ' + ownerText;
    titles.append(name, meta);
    const sessionName = main.session_name || origin.session || '';
    const sessionId = main.session_id || origin.sessionId || '';
    if (sessionName || sessionId) {
      const sessionLine = document.createElement('span');
      sessionLine.className = 'tp-meta tp-session';
      sessionLine.append(document.createTextNode('Session: '));
      if (sessionId) {
        const link = document.createElement('a');
        link.className = 'tp-session-link';
        link.href = '/app?session_id=' + encodeURIComponent(sessionId);
        link.textContent = sessionName || sessionId.slice(0, 8);
        link.title = 'Open session';
        sessionLine.append(link);
      } else {
        sessionLine.append(document.createTextNode(sessionName));
      }
      titles.append(sessionLine);
    }
    head.append(glyph, titles);
    if (place) {
      const side = document.createElement('div');
      side.className = 'tp-side';
      const position = document.createElement('span');
      position.className = 'tp-pos';
      position.textContent = (place.index + 1) + ' of ' + place.total + ' in line';
      const ahead = document.createElement('span');
      ahead.className = 'tp-ab';
      ahead.textContent = aheadText(group, place.index, place.total, jobSnapshot);
      side.append(position, ahead);
      head.append(side);
    }
    card.append(head);
    const sequence = document.createElement('div');
    sequence.className = 'tp-seq';
    if (first) {
      const flag = document.createElement('span');
      flag.className = 'tp-label';
      flag.textContent = main.status === 'running' ? 'Building now' : 'Next';
      sequence.append(flag);
    }
    const stateWord = document.createElement('span');
    stateWord.textContent = LABELS[main.status] || main.status;
    sequence.append(stateWord);
    if (live && main.phase && main.phase !== 'finished') {
      sequence.append(document.createTextNode(' · ' + plainPhase(main.phase)));
    }
    card.append(sequence);
    // A finished card without a progress read (an older release) draws its steps from its receipt instead.
    let fromReceipt = null;
    if (!live && !(jobSnapshot.finished_stages || jobSnapshot.running_stages || jobSnapshot.upcoming_stages)) {
      fromReceipt = receiptStages(main) || receiptStages(receiptFor(main.job_id));
    }
    // Working, waiting or stuck, every step, totals and the failure (card-detail.js).
    const fallback = !fromReceipt && !(jobSnapshot.finished_stages || jobSnapshot.running_stages || jobSnapshot.upcoming_stages);
    const serverNow = () => Date.now() / 1000 + progress.offset;
    const model = cardModel({main, snapshot: fromReceipt || (fallback ? {...jobSnapshot, ...phaseStages(main)} : jobSnapshot),
      jobs: snapshot.jobs, now: serverNow(), reason: main.reason});
    const asked = detailAsked.get(group.task_id);
    const block = detailBlock(model, {all: allSteps.has(group.key), age: ageNow, serverNow, job: main,
      readAt: progress.job?.snapshot && Number.isFinite(progress.snapshotAt) ? progress.snapshotAt : null,
      askedAt: () => (asked == null ? null : asked + progress.offset),
      onToggle: open => { if (open) allSteps.add(group.key); else allSteps.delete(group.key); }});
    card.append(block.node);
    if (fallback) {
      const pending = document.createElement('p');
      pending.className = 'tp-pending';
      pending.textContent = !live && receipts.get(main.job_id) === null ? 'Reading the step times from the job record…'
        : group.task_id && !detailAt.has(group.task_id) && live ? 'Step timings are loading from the broker…'
        : 'No step timings recorded; steps follow the build phases.';
      card.append(pending);
    }
    card.append(beforeRelease(group.jobs, detail));
    const stale = document.createElement('p');
    stale.className = 'tp-stale';
    card.append(stale);
    card.append(advancedSection(group, main, ownerText, openKeys.has(group.key)));
    const draw = () => {
      block.draw();
      const age = live ? ageNow() : 0;
      stale.textContent = age > STALE_SECONDS ? 'Updated ' + minutes(age) + ' min ago' : '';
    };
    draw();
    if (live) tickers.push(draw);
    return card;
  }
  // Brings a task panel into view and briefly outlines it after its queue chip is tapped.
  function revealPanel(key) {
    const entry = panelNodes.find(item => item.key === key);
    if (!entry) return;
    entry.node.scrollIntoView({block: 'start', behavior: 'smooth'});
    entry.node.classList.add('qflash');
    clearTimeout(flashTimer);
    flashTimer = setTimeout(() => entry.node.classList.remove('qflash'), 1500);
  }
  // Server clock minus browser clock, from the list answer.
  const serverOffset = () => Number.isFinite(snapshot.now) && Number.isFinite(snapshot.readAt) ? snapshot.now - snapshot.readAt : 0;
  // A part heading: "Now", "Coming", "Recent releases", with a short count line.
  function sectionHead(title, note) {
    const head = document.createElement('div');
    head.className = 'bq-head';
    const heading = document.createElement('h2');
    heading.textContent = title;
    const line = document.createElement('span');
    line.className = 'bq-counts';
    line.textContent = note;
    head.append(heading, line);
    return head;
  }
  // One COMING row: task, session, what it changes, where it stands, when opened and last active.
  function comingNode(row, nowSeconds) {
    const item = document.createElement('article');
    item.className = 'bq-row bq-coming-row';
    item.dataset.tone = row.state.tone;
    if (row.dim) item.classList.add('bq-dim');
    const top = document.createElement('div');
    top.className = 'bq-row-top';
    const name = document.createElement('strong');
    name.className = 'bq-row-name';
    name.textContent = provenance(row.summary).text || row.label;
    const when = document.createElement('span');
    when.className = 'bq-row-when';
    when.textContent = row.lastActivity ? 'active ' + shortAge(nowSeconds - row.lastActivity) + ' ago'
      : row.lastJob ? 'last job ' + shortAge(nowSeconds - row.lastJob) + ' ago' : 'no job yet';
    top.append(name, when);
    const meta = document.createElement('p');
    meta.className = 'bq-row-meta';
    meta.textContent = [row.label, row.session ? 'session “' + row.session + '”' : '',
      row.opened ? 'opened ' + shortAge(nowSeconds - row.opened) + ' ago' : ''].filter(Boolean).join(' · ');
    const scope = document.createElement('p');
    scope.className = 'bq-row-meta';
    scope.textContent = 'Changes: ' + ([...row.modules.slice(0, 4), row.modules.length > 4 ? '+' + (row.modules.length - 4) + ' more' : '']
      .filter(Boolean).join(', ') || 'no module claims yet') + (row.paths ? ' · ' + row.paths + ' file' + (row.paths === 1 ? '' : 's') : '');
    const state = document.createElement('p');
    state.className = 'bq-row-state';
    state.textContent = row.state.text;
    item.append(top, meta, scope, state);
    return item;
  }
  // One RECENT row: a finished release, compact; a failure in red with its first reason line. Tap opens the full card.
  function recentNode({group, release}, nowSeconds) {
    const item = document.createElement('button');
    item.type = 'button';
    item.className = 'bq-row bq-recent-row';
    const failed = release.status !== 'completed';
    item.dataset.tone = failed ? 'danger' : 'success';
    const top = document.createElement('span');
    top.className = 'bq-row-top';
    const glyph = document.createElement('span');
    glyph.className = 'bq-row-glyph';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.textContent = failed ? '!' : '✓';
    const name = document.createElement('strong');
    name.className = 'bq-row-name';
    name.textContent = groupName(group);
    const when = document.createElement('span');
    when.className = 'bq-row-when';
    const end = release.finished_at || release.created_at;
    when.textContent = (LABELS[release.status] || release.status) + ' ' + shortAge(nowSeconds - end) + ' ago';
    top.append(glyph, name, when);
    const meta = document.createElement('span');
    meta.className = 'bq-row-meta';
    const seconds = jobSeconds(release);
    meta.textContent = [group.task_id, release.session_name ? 'session “' + release.session_name + '”' : '',
      seconds == null ? '' : 'took ' + minutes(seconds) + ' min'].filter(Boolean).join(' · ');
    item.append(top, meta);
    if (failed && release.reason) {
      const reason = document.createElement('span');
      reason.className = 'bq-row-state';
      reason.textContent = firstLine(release.reason);
      item.append(reason);
    }
    item.setAttribute('aria-label', groupName(group) + ', ' + (LABELS[release.status] || release.status) + '. Open the full card.');
    item.addEventListener('click', event => { requestTouchVibration(event); expanded.add(group.key); render(); });
    return item;
  }
  // A linked job outside the parts above: its full card from the job list, or from its own receipt when older.
  function linkedCard(jobId, groups) {
    const group = groups.find(item => item.jobs.some(job => job.job_id === jobId));
    if (group) {
      const node = taskPanel(group, null, false, new Set(), jobId);
      panelNodes.push({key: group.key, node});
      return node;
    }
    const box = document.createElement('div');
    box.className = 'bq-linked';
    const cached = linkedJobs.get(jobId);
    if (cached === undefined) {
      linkedJobs.set(jobId, null);
      fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/result', {credentials: 'same-origin', cache: 'no-store'})
        .then(response => response.ok ? response.json() : null)
        .then(data => { linkedJobs.set(jobId, data?.job || false); if (!stopped) render(); })
        .catch(() => { linkedJobs.set(jobId, false); if (!stopped) render(); });
    }
    if (!cached) {
      const note = document.createElement('p');
      note.className = 'build-missing';
      note.textContent = cached === false ? 'The linked build ' + jobId.slice(0, 8) + ' could not be read.' : 'Loading the linked build ' + jobId.slice(0, 8) + '…';
      box.append(note);
      return box;
    }
    const job = {...cached, job_id: jobId};
    const node = taskPanel({key: 'linked:' + jobId, task_id: job.task_id || '', jobs: [job], main: job, others: [], active: isActive(job)},
      null, false, new Set(), jobId);
    box.append(node);
    return box;
  }
  const linkedJobs = new Map();
  // Finished jobs' receipts (…/result) for their step times, read once when their card is opened.
  const receipts = new Map();
  function receiptFor(jobId) {
    if (!receipts.has(jobId)) {
      receipts.set(jobId, null);
      fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/result', {credentials: 'same-origin', cache: 'no-store'})
        .then(response => response.ok ? response.json() : null)
        .then(data => { receipts.set(jobId, data?.job || false); if (!stopped) render(); })
        .catch(() => receipts.set(jobId, false));
    }
    return receipts.get(jobId) || null;
  }
  // "See older builds": the next ten finished releases, from the jobs already in the list or from the
  // broker's light index of older releases (`older`), so nothing older is requested at all.
  function showOlder(known) {
    if (olderShown < known) { olderShown = Math.min(known, olderShown + OLDER_PAGE); render(); return; }
    const have = new Set(olderJobs.map(job => job.job_id));
    const next = (snapshot.older || []).filter(row => !have.has(row.job_id)).slice(0, OLDER_PAGE);
    if (!next.length) return;
    olderJobs = [...olderJobs, ...next];
    olderShown = known + next.length;
    render();
  }
  // Keeps the last list answer and the live tasks' step detail for this tab (sessionStorage), so the next
  // visit draws at once instead of an empty page with a spinner. Best effort: storage may be unavailable.
  // No log text is kept: job logs, output lines and first error lines are dropped (the shell also clears
  // this copy on sign-out, shell.js boot).
  function keep(data) {
    try {
      const live = new Set(data.jobs.filter(isActive).map(job => job.task_id).filter(Boolean));
      const jobs = data.jobs.map(({log, log_bytes, log_truncated, ...job}) => job);
      const steps = snap => snap?.detail ? {...snap, detail: {...snap.detail, failure: undefined,
        steps: (snap.detail.steps || []).map(({last_line, ...step}) => step)}} : snap;
      const kept = [...details].filter(([id]) => live.has(id)).map(([id, item]) => [id, {...item, task: item.task
        ? {...item.task, jobs: (item.task.jobs || []).map(job => ({...job, snapshot: steps(job.snapshot)}))} : item.task}]);
      sessionStorage.setItem(SAVED_KEY, JSON.stringify({at: Date.now(), snapshot: {...data, jobs}, details: kept}));
    } catch {}
  }
  function restore() {
    try {
      const saved = JSON.parse(sessionStorage.getItem(SAVED_KEY) || 'null');
      if (!Array.isArray(saved?.snapshot?.jobs)) return;
      snapshot = saved.snapshot;
      for (const [id, data] of saved.details || []) { details.set(id, data); detailAt.set(id, 0); }
      savedAt = saved.at;
      render();
    } catch {}
  }
  // Reads each task's broker detail, keeping the last good copy for ten seconds per task.
  async function loadDetails(groups) {
    const now = Date.now();
    const stale = groups.map(group => group.task_id).filter(id => id
      && (!detailAt.has(id) || now - detailAt.get(id) > DETAIL_TTL_MS) && !detailPending.has(id));
    if (!stale.length) return;
    for (const id of stale) { detailPending.add(id); if (!detailAsked.has(id)) detailAsked.set(id, Date.now() / 1000); }
    let changed = false;
    await Promise.all(stale.map(async id => {
      try {
        const response = await fetch('/api/v3/builds/tasks/' + encodeURIComponent(id), {cache: 'no-store'});
        if (response.ok) {
          const data = await response.json();
          if (data?.task) {
            data.clientAt = Date.now() / 1000;
            // A job whose progress read failed this time keeps its last good snapshot (and its read time).
            const before = new Map((details.get(id)?.task?.jobs || []).map(job => [job.job_id, job]));
            data.task.jobs = (data.task.jobs || []).map(job => job.snapshot ? job : before.get(job.job_id)?.snapshot ? before.get(job.job_id) : job);
            details.set(id, data);
            changed = true;
            keep(snapshot);
          }
        }
      } catch {
        // A failed read keeps the panel working from the admin job row.
      } finally {
        detailAt.set(id, Date.now());
        detailPending.delete(id);
      }
    }));
    if (changed && !stopped) render();
  }
  function render() {
    scheduler.update(snapshot);
    hold.update(snapshot);
    parked.update(snapshot);
    steward.update(snapshot);
    renderResources();
    // Keep the disclosure node intact so polling never resets its open state.
    leftoverList.replaceChildren();
    const notices = Array.isArray(snapshot.leftovers) ? snapshot.leftovers : [];
    leftovers.hidden = !notices.length;
    leftoverCount.textContent = String(notices.length);
    for (const notice of notices) {
      const card = document.createElement('article');
      card.className = 'build-retained-notice';
      const text = document.createElement('p');
      text.textContent = notice.notification;
      const detail = document.createElement('p');
      detail.textContent = 'Source: ' + notice.origin + ' · Task: ' + notice.task_id +
        (Number.isSafeInteger(notice.retained_bytes) ? ' · Retained: ' + (notice.retained_bytes / 1024 ** 2).toFixed(1) + ' MiB' : '');
      card.append(text, detail);
      if (notice.session_id) {
        const link = document.createElement('a');
        link.href = '/app?session_id=' + encodeURIComponent(notice.session_id);
        link.textContent = 'Open originating conversation';
        card.append(link);
      }
      if (notice.job_id) {
        const link = document.createElement('a');
        link.href = '/app?tab=builds&job_id=' + encodeURIComponent(notice.job_id);
        link.textContent = 'Open build receipt';
        card.append(link);
      }
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = 'Mark reviewed';
      button.title = 'Clear this reminder after investigation. Retained work remains intact.';
      button.disabled = reviewed.has(notice.id);
      button.addEventListener('click', async () => {
        reviewed.add(notice.id); reviewErrors.delete(notice.id); render();
        try {
          const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
          if (!identity.ok) throw Error('Sign in required');
          const me = await identity.json();
          if (!me.is_admin || stopped) throw Error('Administrator access required');
          const response = await fetch('/api/v3/admin/builds/leftovers/' + encodeURIComponent(notice.id) + '/review', {
            method: 'POST', credentials: 'same-origin', headers: {'x-csrf-token': me.csrf_token}
          });
          if (!response.ok) throw Error('Review could not be saved; refresh before retrying.');
        } catch (error) { reviewErrors.set(notice.id, error.message); }
        finally { reviewed.delete(notice.id); if (!stopped) { render(); void load(); } }
      });
      card.append(button);
      if (reviewErrors.has(notice.id)) {
        const error = document.createElement('p'); error.setAttribute('role', 'status');
        error.textContent = reviewErrors.get(notice.id); card.append(error);
      }
      leftoverList.append(card);
    }
    renderBoard(snapshot.board);
    showSynchronization(synchronization, snapshot.synchronization);
    const listed = new Set(snapshot.jobs.map(job => job.job_id));
    const jobs = [...snapshot.jobs, ...olderJobs.filter(job => !listed.has(job.job_id))];
    const groups = groupTasks(jobs);
    const nowSeconds = Date.now() / 1000 + serverOffset();
    const parts = splitSections(groups, snapshot.scheduler?.tasks, nowSeconds);
    const linkedId = new URL(location.href).searchParams.get('job_id');
    status.hidden = true;
    // Keep each panel's Advanced state and the strip position across a poll.
    const openKeys = new Set();
    for (const node of list.querySelectorAll('.task-panel')) {
      if (node.querySelector('details[data-advanced]')?.open) openKeys.add(node.dataset.task);
    }
    const previousStrip = list.querySelector('.qstrip');
    const keepScroll = previousStrip ? previousStrip.scrollLeft : 0;
    list.replaceChildren();
    tickers = [];
    panelNodes = [];
    if (savedAt) {
      // Drawn from the last answer this tab kept; replaced in place when the broker answers.
      const old = document.createElement('p');
      old.className = 'bq-saved';
      old.setAttribute('role', 'status');
      old.textContent = 'Showing the list from ' + new Date(savedAt).toLocaleTimeString() + '; asking the broker for a fresh one…';
      list.append(old);
    }
    // A linked job that is neither running nor among the recent releases is fetched by its ID and shown first.
    const shownIds = new Set([...parts.now, ...parts.recent.map(item => item.group), ...parts.older.slice(0, olderShown).map(item => item.group)]
      .flatMap(group => group.jobs.map(job => job.job_id)));
    if (linkedId && !shownIds.has(linkedId)) list.append(linkedCard(linkedId, groups));

    // NOW: every running or waiting job, full cards, in queue order.
    const now = parts.now;
    const running = now.filter(group => group.main.status === 'running').length;
    const queued = now.filter(group => group.main.status === 'queued').length;
    const decisions = now.filter(group => group.main.status === 'needs_decision').length;
    list.append(sectionHead('Now', now.length ? [running ? running + ' running' : '', queued ? queued + ' waiting' : '',
      decisions ? decisions + (decisions === 1 ? ' needs a decision' : ' need a decision') : ''].filter(Boolean).join(' · ') : 'nothing running or waiting'));
    if (now.length) {
      const stripWrap = document.createElement('div');
      stripWrap.className = 'qstrip-wrap';
      const strip = document.createElement('div');
      strip.className = 'qstrip';
      makeCarousel(strip);
      strip.setAttribute('aria-label', 'Running and waiting builds');
      const leftChevron = chevronButton('‹', 'Scroll the queue left', 'left');
      const rightChevron = chevronButton('›', 'Scroll the queue right', 'right');
      leftChevron.addEventListener('click', () => strip.scrollBy({left: -160, behavior: 'smooth'}));
      rightChevron.addEventListener('click', () => strip.scrollBy({left: 160, behavior: 'smooth'}));
      now.forEach((group, index) => strip.append(queueChip(group, index, now.length)));
      stripWrap.append(leftChevron, strip, rightChevron);
      if (now.length > 1) list.append(stripWrap);
      stripSync = () => {
        const max = strip.scrollWidth - strip.clientWidth;
        const left = strip.scrollLeft > 1;
        const right = max > 1 && strip.scrollLeft < max - 1;
        leftChevron.classList.toggle('visible', left);
        rightChevron.classList.toggle('visible', right);
        strip.classList.toggle('fade-left', left);
        strip.classList.toggle('fade-right', right);
      };
      strip.addEventListener('scroll', stripSync, {passive: true});
      requestAnimationFrame(() => { strip.scrollLeft = keepScroll; stripSync(); });
      now.forEach((group, index) => {
        const node = taskPanel(group, parts.place.get(group.key) || null, index === 0, openKeys, linkedId);
        panelNodes.push({key: group.key, node});
        list.append(node);
      });
    }

    // COMING: open broker tasks with nothing running or queued, most recently active first.
    const total = snapshot.scheduler?.total;
    list.append(sectionHead('Coming', parts.coming.length
      ? parts.coming.length + ' open task' + (parts.coming.length === 1 ? '' : 's') + ' with nothing running'
        + (Number.isFinite(total) && total > (snapshot.scheduler?.tasks || []).length ? ' (first ' + (snapshot.scheduler.tasks || []).length + ' of ' + total + ' open tasks read)' : '')
      : 'no other open tasks'));
    if (parts.coming.length) {
      const box = document.createElement('div');
      box.className = 'bq-coming';
      for (const row of parts.coming) box.append(comingNode(row, nowSeconds));
      list.append(box);
    }

    // RECENT: the last three finished releases (a failure first, in red); older ones only on request.
    list.append(sectionHead('Recent releases', parts.recent.length ? 'last ' + parts.recent.length : 'none yet'));
    const recentBox = document.createElement('div');
    recentBox.className = 'bq-recent';
    for (const item of [...parts.recent, ...parts.older.slice(0, olderShown)]) {
      if (expanded.has(item.group.key) || item.group.jobs.some(job => job.job_id === linkedId)) {
        const node = taskPanel(item.group, null, false, openKeys, linkedId);
        panelNodes.push({key: item.group.key, node});
        recentBox.append(node);
      } else recentBox.append(recentNode(item, nowSeconds));
    }
    list.append(recentBox);
    const olderLeft = parts.older.length - olderShown;
    const indexLeft = (snapshot.older || []).filter(row => !olderJobs.some(job => job.job_id === row.job_id)).length;
    if (olderLeft > 0 || indexLeft > 0) {
      const more = document.createElement('button');
      more.type = 'button';
      more.className = 'bq-older';
      more.textContent = 'See older builds';
      more.addEventListener('click', event => { requestTouchVibration(event); showOlder(parts.older.length); });
      list.append(more);
    }
    // Step detail only for what is live, opened or linked; finished rows need no broker read.
    void loadDetails(groups.filter(group => group.active || expanded.has(group.key)
      || group.jobs.some(job => job.job_id === linkedId)));
  }
  // Each open note: its text, then which task it is on, who left it and when.
  function renderBoard(feed) {
    const notes = Array.isArray(feed?.notes) ? feed.notes : [];
    boardList.replaceChildren();
    board.hidden = !notes.length;
    boardCount.textContent = String(notes.length + (feed?.more || 0));
    for (const note of [...notes].reverse()) {
      const card = document.createElement('article');
      card.className = 'build-retained-notice';
      const text = document.createElement('p');
      text.textContent = note.text;
      const detail = document.createElement('p');
      // A session's note on its own task names the task once.
      const from = note.from_task && note.from_task !== note.to_task ? ' from ' + note.from_task : '';
      const who = note.author + (note.session ? ' (' + note.session + ')' : '');
      const when = Number.isFinite(note.at) ? new Date(note.at * 1000).toLocaleString() : '';
      detail.textContent = 'On ' + note.to_task + from + ' · ' + who + (note.verified ? '' : ' · unverified') +
        (when ? ' · ' + when : '');
      card.append(text, detail);
      boardList.append(card);
    }
    if (feed?.more) {
      const rest = document.createElement('p');
      rest.textContent = feed.more + ' older notes not shown.';
      boardList.append(rest);
    }
  }
  async function load() {
    if (loading || stopped || document.hidden) return;
    loading = true;
    update.disabled = true;
    try {
      const response = await fetch('/api/v3/admin/builds', {credentials: 'same-origin', cache: 'no-store'});
      if (!response.ok) throw Error('Build status unavailable (' + response.status + ')');
      const data = await response.json();
      if (!Array.isArray(data.jobs)) throw Error('Build status response is invalid');
      data.readAt = Date.now() / 1000;
      savedAt = null;
      keep(data);
      readLoops().then(view => { if (!stopped) { loopStrip.hidden = false; paintLoopsStrip(view, loopStrip); } }).catch(() => {});
      if (!stopped) { snapshot = data; onStatus(data.jobs.filter(isActive).length); render(); }
      void newVersion.check();
    } catch (error) {
      if (!stopped) { leftovers.hidden = true; onStatus(0); status.hidden = false; status.textContent = error.message; }
    } finally {
      loading = false;
      update.disabled = false;
    }
  }
  update.addEventListener('click', () => { void load(); });
  restore();
  void load();
  void loadAuditors();
  // Every 10 s: the broker rebuilds its answer only when something changed, so a faster poll adds load, not news.
  const timer = setInterval(load, 10000);
  const ticker = setInterval(() => { for (const draw of tickers) draw(); }, 1000);
  const onResize = () => stripSync();
  window.addEventListener('resize', onResize);
  return () => {
    stopped = true;
    scheduler.destroy();
    clearInterval(timer);
    clearInterval(ticker);
    clearTimeout(flashTimer);
    window.removeEventListener('resize', onResize);
    onStatus(0);
  };
}
