'use strict';
import { destroyCarousels, makeCarousel } from '../../../components/carousel/carousel.js';
import {schedulerPanel} from './scheduler.js';
import {holdView, settleHold} from './queue-hold.js';
import {parkedView, extendPark, auditNow} from './parked.js';
import {clearAllCard, stewardLane} from './steward.js';
import {resourceCards} from './resources.js';
import {readAudits, switchAudit, handOver, auditsPart, auditActions, isGoing} from './build-audits.js';
import {laneRows, laneCard, laneOf, markerOf, asideOf, withAside, mergeLead, mergedFirst} from './lanes.js';
import {queueLine, queueControls, sendQueue, cardButton} from './queue-order.js';
import {cardActions, controlsArea, jobPhases} from './card-controls.js';
import {createChipMenu} from './chip-menu.js';
import {createChipDrag, moveEffect, moveQuestion} from './chip-drag.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {hostAccess} from './host-access.js';
import {archivedSection} from './archived.js';
import {productionReleases} from './production.js';
import {cardModel, stepTable, verdictLine, plainPhase, STUCK_SECONDS} from './card-detail.js';
import {stagesOf, stripOf, waitLine, expectedStart, middle, whole} from './card-stages.js';
import {filled, cardStrip, toneIcon, stagePart, queuePart, timeList, clock, asidePart} from './build-card.js';
import {splitSections, checkName, isCheck, combinedParts, age as shortAge, receiptStages, RECENT_PAGE} from './sections.js';
import {restState, closeoutOf, installState, heldBy, kindOf, plannedKind, fileGroups, filesLine, goesLive, installOf, isInstalling, updateOpen, newestChecks, lateAudit, ICONS} from './release-state.js';
import {taskLinks, provenance, sessionOf, sessionNode, membersOf} from './task-links.js';
import {newVersionNotice} from '../../../components/new-version/new-version.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import { createChoiceRow, createConfigForm, createConfigList } from '../../../components/config-rows/config-rows.js';
import {limitsSection} from './limits.js';
import {AUDIT_MODES, readAuditSetting, writeAuditor} from './auditor-setting.js';
import {lessonsSection} from './lessons.js';
import {livePreview, LANE as PREVIEW} from './live-preview.js';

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
  ? (Math.max(0, (Number.isFinite(end) ? end : pageClock() / 1000) - start) / 60).toFixed(1) + ' min'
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
// Whether a job still runs or waits for something: its turn, a decision, its audit, or someone to settle it.
const isActive = job => Boolean(job.hold) || job.status !== 'completed' && !stoppedStatuses.has(job.status);
// The tone, glyph and words that describe a job's status.
const stateFor = job => job.status === 'needs_decision'
  ? {tone: 'danger', icon: '⚑', label: 'Decision required · source synchronization'}
  : job.status === 'completed'
  ? {tone: goesLive(job) ? 'success' : 'passed', icon: '⚑', label: 'Complete'}
  : stoppedStatuses.has(job.status)
    ? {tone: 'danger', icon: '⚑', label: 'Incomplete · ' + phaseLabel(job.status)}
    : {tone: 'progress', icon: '●', label: 'In progress · ' + phaseLabel(job.status)};

const FAILED = ['failed', 'stale', 'cancelled', 'uncertain', 'interrupted', 'needs_decision'];
const DETAIL_TTL_MS = 10000;
const LABELS = {queued:'Queued', running:'Running', needs_decision:'Needs a decision', completed:'Completed', failed:'Failed',
  stale:'Stale', cancelled:'Cancelled', uncertain:'Uncertain — needs reconciliation', interrupted:'Interrupted'};

// Minutes with one decimal, counted in whole tenths (0.1 every 6 s).
function minutes(seconds) {
  return (Math.floor(Math.max(0, seconds || 0) / 6) / 10).toFixed(1);
}

// Seconds a running counter shows now: the snapshot's value plus the time since it was read.
function liveSeconds(base, snapshotAt, serverOffset, nowMs = pageClock()) {
  // A browser clock behind the snapshot never counts backwards.
  return (base || 0) + Math.max(0, nowMs / 1000 + serverOffset - (snapshotAt || 0));
}

// The time every count on the page runs by, in ms: the browser's clock, or when an old copy was read (mountBuilds sets it).
let pageClock = () => Date.now();

// Stage rows built from a job's build phases when the broker has no stage timings for it.
function phaseStages(job) {
  const phases = phasesFor(job).filter(phase => phase !== 'finished');
  const at = phases.indexOf(job.phase);
  const works = isActive(job) && !asideOf(job);
  // A release that waits for its audit has done everything before it goes live.
  const cut = job.status === 'completed' ? phases.length : job.status === 'parked' ? phases.findIndex(phase => phase === 'indexing_source' || deploymentPhases.includes(phase)) : at >= 0 ? at : works ? 0 : phases.length;
  // Plain step names and no range: these rows only stand in until the broker's step data arrives.
  const stage = (phase, index) => ({id: String(index + 1), stage: plainPhase(phase), seconds: null, normal: null, samples: null});
  const rows = phases.map(stage);
  // The running stand-in row counts from when its phase began (phase history), never from zero.
  const began = [...(job.phase_history || [])].reverse().find(item => item.phase === job.phase)?.at ?? job.started_at;
  if (at >= 0 && Number.isFinite(began) && works) rows[at].seconds = Math.max(0, pageClock() / 1000 - began);
  if (job.status === 'queued') return {finished_stages: [], upcoming_stages: rows};
  return works || job.status !== 'completed' && at >= 0
    ? {finished_stages: rows.slice(0, cut), running_stages: rows.slice(cut, cut + 1), upcoming_stages: rows.slice(cut + 1)}
    : {finished_stages: rows.slice(0, cut), upcoming_stages: rows.slice(cut)};
}

// The round marker of a live job (lanes.js markerOf). All flash in step, and a redraw does not restart them.
const FLASH_MS = 1200;
function liveDot(marker) {
  const dot = document.createElement('span');
  dot.className = 'qdot';
  dot.setAttribute('aria-hidden', 'true');
  if (marker) dot.dataset.marker = marker;
  if (marker === 'building' || marker === 'checking') dot.style.animationDelay = -Math.round(performance.now() % FLASH_MS) + 'ms';
  return dot;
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
    // A job at work or in line stands for its task, also when a later check has ended already.
    group.main = group.jobs.find(asideOf) || group.jobs.find(isActive) || group.jobs[0];
    group.others = group.jobs.filter(job => job !== group.main);
    group.active = isActive(group.main);
    group.created = group.main.created_at || 0;
    return group;
  });
  return list.sort((a, b) => taskRank(a) - taskRank(b)
    || (taskRank(a) === 3 ? b.created - a.created : queuePlace(a) - queuePlace(b) || a.created - b.created));
}

// A waiting task's place in the broker's queue; 0 when the broker sends none, so the age decides as before.
const queuePlace = group => group.main.status === 'queued' && group.main.queue_place || 0;

// The order of the chips: a release to settle, running, waiting for its audit, queued, needs a decision, then finished newest first.
function taskRank(group) {
  const aside = asideOf(group.main);
  if (aside) return aside === 'settle' ? -1 : .5;
  const status = group.main.status;
  return status === 'running' ? 0 : status === 'queued' ? 1 : status === 'needs_decision' ? 2 : 3;
}

// What a job's step detail is read and kept under: its task, or the job itself for a merged build, which has none.
const detailKey = job => job.task_id || job.job_id;

// A task's main job, its snapshot and the time counted since that snapshot was read.
function jobProgress(group, detail) {
  const main = group.main;
  // Server clock minus browser clock, measured when the answer arrived (clientAt); measuring it at each draw
  // would make every read look fresh and hide a silent broker.
  const offset = Number.isFinite(detail?.now) && Number.isFinite(detail?.clientAt) ? detail.now - detail.clientAt : 0;
  const job = (detail?.task?.jobs || []).find(item => item.job_id === main.job_id);
  const live = isActive(main) && !asideOf(main);
  const age = live && job?.snapshot_at ? liveSeconds(0, job.snapshot_at, offset) : 0;
  // A kind of build with no earlier run to compare with has no usual time: the broker then sends {} instead of a range.
  const known = job?.snapshot || {}, snapshot = {...known, job_normal: Array.isArray(known.job_normal) ? known.job_normal : null};
  return {job, snapshot, live, age, offset, snapshotAt: job?.snapshot_at};
}

// How long one job of the task took, or a dash when it never started.
function jobSeconds(job) {
  const start = job.started_at || job.created_at;
  if (!Number.isFinite(start)) return null;
  return Math.max(0, (Number.isFinite(job.finished_at) ? job.finished_at : pageClock() / 1000) - start);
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
    const snapshotOf = () => (detail?.task?.jobs || []).find(item => item.job_id === job.job_id)?.snapshot;
    glyph.append(tone === 'success' || tone === 'passed' ? '✓' : tone === 'danger' ? '!' : tone === 'idle' ? '○' : liveDot(markerOf(job, snapshotOf())));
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

// `update(tag)` puts a newer release's copy of this page in its place (builds-page.js), which hands it `view`: what the
// old copy had open (viewNow below).
export function mountBuilds(panel, onStatus = () => {}, {view = null, update = null} = {}) {
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  let stopped = false;
  let loading = false;
  let snapshot = {jobs: [], containers: {}};
  // The last list answer this tab kept (sessionStorage), drawn at once on the next visit; null once a
  // fresh answer arrived. How many finished releases the Recent lane shows.
  const SAVED_KEY = 'v3-builds-last-answer';
  let savedAt = null;
  // A read that hangs must not freeze the page: it gives up after READ_LIMIT_MS. A shown answer older than
  // STALE_SECONDS says so with its time, and the actions that act on it are off until a fresh one arrives.
  const READ_LIMIT_MS = 15000;
  const STALE_SECONDS = 30;
  const isStale = () => !savedAt && Number.isFinite(snapshot.readAt) && Date.now() / 1000 - snapshot.readAt > STALE_SECONDS;
  const frozen = () => Boolean(savedAt) || isStale();
  const copyFrom = () => (savedAt ? savedAt / 1000 : snapshot.readAt);
  pageClock = () => (frozen() ? copyFrom() * 1000 : Date.now());
  let wasStale = false;
  // The read in flight, so a return to the page or the network can drop a hung one and read again at once.
  let reading = null;
  let recentShown = RECENT_PAGE;
  // What is open: one card, {jobId, from}, or every card of a lane, {lane, ids, closed}; null while all are closed. `from`
  // says where the card was opened: a lane chip ('lane') or the page address's job_id ('link').
  // `ids` are the lane's jobs seen while it is open, so one that finishes keeps its card; `closed` the ones shut by hand.
  let openCard = null;
  let lastLink = null;
  // What the page address's task_id asked for last, the tasks as last drawn, and what is said of a linked task that has no card.
  let lastTask = null;
  let drawn = {now: [], coming: [], groups: [], asking: []};
  let missing = '';
  // The cards under the lanes, whose chips are marked open.
  let openIds = new Set();
  let olderJobs = [];
  const cancelRequests = new Map();
  // What each job's queue controls show across redraws (queue-order.js): {busy, asking, message, failed}.
  const queueStates = new Map();
  // The one open Controls area, of the open card or of a Coming task (card-controls.js): {jobId, asking, reason, busy, message, failed}, or null when shut;
  // `measured` is the last read of the compile and test steps, `taskRows` tasks past the page's own list.
  let controls = null;
  // The card of a chip's ID as the last redraw found it (the chip popover reads it); set in render().
  let cardLookup = () => null;
  // The last Controls result, kept at the top of the list until dismissed: Release claims and Abandon take the card
  // away, so its own result line would never be seen (#405). {task, message, failed}, or null.
  let lastResult = null;
  let measured = null;
  const taskRows = new Map();
  const details = new Map();
  const detailAt = new Map();
  const detailPending = new Set();
  // When each task's progress was first asked for (client seconds), for "Broker did not answer for …".
  const detailAsked = new Map();
  // The tab a card shows, by job; without one it follows the stage the build is in.
  const openTabs = new Map();
  // The step it shows inside that tab, by job; without one it follows the step at work.
  const openSteps = new Map();
  let tickers = [];
  panel.replaceChildren();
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
  const scheduler = schedulerPanel();
  // The scheduler's own resource sentence is replaced by the tiles at the top of the page.
  scheduler.root.querySelector(':scope > p').hidden = true;
  const resources = resourceCards();
  // The Host lane: the lock with its password window, waiting host actions, and production releases beside the dev builds.
  const news = {redraw: () => { if (!stopped && (snapshot.readAt || savedAt)) redraw(); }};
  const host = hostAccess(news);
  // Archived stale tasks with Restore (#398); the broker answers a repeated press with the same task.
  const archived = archivedSection({refresh: () => { void load(); }, restore: async id => {
    const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!identity.ok) throw Error('Sign in required');
    const me = await identity.json();
    if (!me.is_admin) throw Error('Administrator access required');
    const response = await fetch('/api/v3/admin/builds/archived/' + encodeURIComponent(id) + '/restore', {
      method: 'POST', credentials: 'same-origin', headers: {'x-csrf-token': me.csrf_token}});
    const body = await response.json().catch(() => ({}));
    if (!response.ok) throw Error(body.error || 'Restore failed (' + response.status + '); refresh and try again.');
    return body;
  }});
  const production = productionReleases(news);
  const lessons = lessonsSection();
  // The Live preview lane (live-preview.js); its panel stands under the lanes while its name or a chip of it is open.
  const preview = livePreview({redraw: news.redraw, open: at => { show(at && {lane: PREVIEW, ids: new Set(), closed: new Set(), at}); preview.reveal(at); }, named: id => Boolean(links.owner(id).name)});
  // The secondary sections share one bordered list of identical disclosure rows.
  const more = document.createElement('div');
  more.className = 'bq-more';
  more.append(...scheduler.root.querySelectorAll(':scope > details.build-retained'), board, leftovers, archived.root, ...host.more);
  const steward = stewardLane(() => pageClock() / 1000 + serverOffset());
  more.append(...steward.more, lessons.root);
  // Auditors: how builds are audited (Off, Report only or Blocking), saved in config/system/build-audit.json
  // (auditor-setting.js). The Build Auditor and the Broker Steward are fixed agents, so no agent is chosen here.
  // A collapsed disclosure whose heading shows the saved mode and whether the choice is unsaved.
  const auditors = document.createElement('details');
  auditors.className = 'build-retained build-auditors';
  auditors.setAttribute('aria-label', 'Build auditors');
  const auditorsSummary = document.createElement('summary');
  auditorsSummary.className = 'build-retained-summary build-auditors-summary';
  const auditorsChevron = document.createElement('span');
  auditorsChevron.className = 'build-retained-chevron';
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
  auditorsSummary.append(auditorsTitle, auditorsCount, auditorsUnsaved, auditorsChevron);
  const auditorsStatus = document.createElement('p');
  auditorsStatus.className = 'build-auditors-status';
  auditorsStatus.setAttribute('role', 'status');
  auditorsStatus.hidden = true;
  const auditorsBody = document.createElement('div');
  auditorsBody.className = 'build-settings-body';
  auditors.append(auditorsSummary, auditorsBody);
  auditorsBody.append(auditorsStatus);
  const auditorForm = createConfigForm(auditorsBody, { saveLabel: 'Save auditors', showDirty: false, onSave: saveAuditors });
  const auditorsList = createConfigList(auditorsBody, {label: 'Build auditors'});
  let auditorDigest = '';
  let auditorConfig = {};
  let auditorBuilt = false;
  // The heading tells the saved mode only; an unsaved choice shows as "Unsaved changes" until Save.
  function paintAuditorsHeading() {
    const saved = readAuditSetting(auditorConfig);
    auditorsCount.textContent = AUDIT_MODES.find(([value]) => value === saved.mode)[1];
    auditorsUnsaved.hidden = !auditorBuilt || (auditorForm.values().mode || '') === saved.mode;
  }
  // A save changes the mode only: the agent ids already in the saved setting are written back as they are.
  async function saveAuditors(values) {
    auditorsStatus.hidden = true;
    const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!identity.ok) throw Error('Sign in required');
    const me = await identity.json();
    const config = writeAuditor(auditorConfig, {...readAuditSetting(auditorConfig), mode: values.mode});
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
  }
  async function loadAuditors() {
    try {
      const settingResponse = await fetch('/api/v3/admin/configuration/build_audit', {credentials: 'same-origin', cache: 'no-store'});
      if (!settingResponse.ok) throw Error('Auditor settings unavailable (' + settingResponse.status + ')');
      const setting = await settingResponse.json();
      if (stopped) return;
      auditorConfig = setting.config && typeof setting.config === 'object' ? setting.config : {};
      auditorDigest = setting.digest || '';
      buildAuditorRows();
    } catch (error) {
      if (!stopped) { auditorsStatus.hidden = false; auditorsStatus.textContent = error.message; }
    }
  }
  function buildAuditorRows() {
    if (auditorBuilt) return;
    auditorBuilt = true;
    const row = createChoiceRow(auditorsList, {title: 'Build audits', hint: 'Whether each release is judged before it goes live.',
      options: AUDIT_MODES.map(([value, title, hint]) => ({value, title, hint})), value: readAuditSetting(auditorConfig).mode, key: 'mode', form: auditorForm});
    row.control.addEventListener('change', paintAuditorsHeading);
    auditorForm.attach();
    paintAuditorsHeading();
  }
  // A tab left open across a UI release loads the new page by itself, or offers a reload when it cannot.
  more.append(auditors, limitsSection());
  const newVersion = newVersionNotice({update});
  panel.append(newVersion.root, resources.root, status, synchronization, list, scheduler.root, more, host.dialog);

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
    const detail = details.get(detailKey(group.main));
    const origin = provenance(group.main.summary);
    const row = (snapshot.scheduler?.tasks || []).find(task => task.label === group.task_id);
    // A check's own summary says only which check it is; the task's words come from its release or its open row.
    const words = [provenance(row?.summary).text, detail?.task?.name, origin.text, ...group.jobs.map(job => provenance(job.summary).text)].find(text => text && !/^Isolated (Cargo |source work: )/.test(text));
    // The broker puts how a job was built before its summary; the lane says that already.
    return words?.replace(/^(Fast release|Shared build|Merged with \d+ others) · /, '') || group.task_id || (isCheck(group.main) ? checkName(group.main) : group.main.job_id.slice(0, 8));
  }
  // One lane's carousel: the lane's name and count first, then a chip per running or waiting job (lanes.js).
  // The Host lane has its shield as `label` and the chips of its own (`chips`).
  function laneCarousel({lane, items, label = null, chips = null}, total) {
    const wrap = document.createElement('div');
    wrap.className = 'qstrip-wrap';
    const strip = document.createElement('div');
    strip.className = 'qstrip';
    strip.dataset.lane = lane.id;
    strip.setAttribute('role', 'group');
    strip.setAttribute('aria-label', lane.name + ' lane: ' + items.length + (label ? (items.length === 1 ? ' item' : ' items') : lane.unit ? ' ' + lane.unit + (items.length === 1 ? '' : 's') : chips ? (items.length === 1 ? ' task' : ' tasks') : items.length === 1 ? ' build' : ' builds'));
    let name = label?.root;
    if (label) tickers.push(label.draw);
    else {
      // The lane's name opens every card of the lane, and shuts them again.
      const isOpen = openCard?.lane === lane.id;
      name = document.createElement('button');
      name.type = 'button';
      name.className = 'qlane';
      name.dataset.all = lane.id;
      name.textContent = lane.name + ' (' + items.length + ')';
      name.title = lane.about;
      name.setAttribute('aria-expanded', String(isOpen));
      name.setAttribute('aria-label', lane.name + ', ' + items.length + '. ' + (lane.panel ? (isOpen ? 'Close' : 'Open') + ' its panel' : isOpen ? 'Close all cards' : 'Open all cards'));
      name.addEventListener('click', event => { requestTouchVibration(event); show(isOpen ? null : {lane: lane.id, ids: new Set(), closed: new Set()}); });
    }
    strip.append(name, ...(chips || items.map(item => item.row ? idleChip(item.row) : queueChip({...item.group, main: item.job}, item.index, total))));
    wrap.append(strip);
    makeCarousel(strip);
    return wrap;
  }
  const snapshotOf = job => jobProgress({main: job}, details.get(detailKey(job))).snapshot;
  // The merged build a release is built in (lanes.js), and the job whose progress a release shows: that build while it runs.
  const buildOf = job => mergeLead(job, [...snapshot.jobs, ...olderJobs], snapshotOf(job).detail?.merge?.group);
  const shownBy = job => { const lead = isActive(job) ? buildOf(job) : null; return lead && (isActive(lead) || lead.status === 'completed') ? lead : job; };
  // What a job's color strip says now (card-stages.js), on its chip and on its card.
  // `asOf` is when an old copy was read: nothing is said as if it were now (`now` stands still by itself, pageClock).
  function healthOf(job, model, now, asOf = frozen() && (isActive(job) || asideOf(job)) ? copyFrom() : null) {
    const shown = shownBy(job);
    if (shown !== job) return healthOf(shown, modelOf(shown), now, asOf);
    const strip = stripOf({job, model, now, clock, start: job.status === 'queued' ? expectedStart(lineOf(job), now) : null});
    return asOf == null ? strip : {...strip, tone: 'idle', word: 'Last known at ' + clock(asOf), moving: false};
  }
  // Whether something other than the line itself keeps a waiting job back.
  const held = steps => ['drain', 'uncertain_release', 'waiting_reason'].includes(steps.queue?.blocker?.kind);
  // A broker update of another task that holds a waiting job, in words: '' when none does.
  const heldWords = job => { const hold = heldBy(job, host.installs()); return hold ? hold.what + (hold.since ? ', since ' + clock(hold.since) : '') : ''; };
  // The builds a waiting job lets through first, and itself.
  function lineOf(job) {
    const read = other => {
      const {snapshot: steps, age} = jobProgress({main: other}, details.get(detailKey(other)));
      // Nobody can say when a build that went silent ends.
      return {...steps, remaining_seconds: Array.isArray(steps.remaining_seconds) && !(steps.idle_seconds > STUCK_SECONDS) ? steps.remaining_seconds.map(value => Math.max(0, value - age)) : null};
    };
    return waitLine(job, {held: held(read(job)) || Boolean(heldWords(job)), line: queueLine(snapshot.jobs), running: snapshot.jobs.filter(other => other.status === 'running'), read});
  }
  const modelOf = job => cardModel({main: job, snapshot: snapshotOf(job), jobs: snapshot.jobs, now: pageClock() / 1000 + serverOffset(), reason: job.reason});
  // One chip of a lane: status dot, task ID and time, filled like its card's strip.
  function queueChip(group, index, total) {
    const main = group.main, model = modelOf(main), shown = shownBy(main);
    const aside = asideOf(main);
    return laneChip({jobId: main.job_id, whole: false, ...chipName(group), marker: markerOf(shown, snapshotOf(shown)),
      health: () => healthOf(main, model, pageClock() / 1000 + serverOffset())}, (aside === 'settle' ? 'To settle: ' : aside ? 'Waits for its audit: ' : shown !== main ? 'In the merged build beside it: ' : 'Task ' + (index + 1) + ' of ' + total + ': ') + spoken(group));
  }
  // A task's chip shows its ID; its name is the tooltip, and a screen reader hears both.
  const chipName = group => ({name: group.task_id || groupName(group), title: groupName(group)});
  const spoken = group => (group.task_id && group.task_id !== groupName(group) ? group.task_id + ', ' : '') + groupName(group);
  // The chip itself: `health()` gives its color strip now, `label` opens what a screen reader says.
  function laneChip({jobId, name: text, title = '', marker, health, dim = false, whole: full = true}, label) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'qchip';
    chip.dataset.job = jobId;
    if (title) chip.title = title;
    if (dim) chip.classList.add('is-dim');
    const strip = filled('span', 'qchip-face', face => {
      const name = document.createElement('span');
      name.className = full ? 'qchip-name qchip-whole' : 'qchip-name';
      name.textContent = text;
      const time = document.createElement('span');
      time.className = 'qchip-time';
      face.append(toneIcon(marker === 'building' || marker === 'checking'), name, time);
    });
    chip.append(...strip.faces);
    const draw = () => {
      const now = health();
      chip.dataset.tone = now.tone;
      strip.each('.tone-icon', node => { node.textContent = ICONS[now.tone] || ''; });
      strip.each('.qchip-time', node => { node.textContent = now.ago ? shortAge(now.seconds) + ' ago' : whole(now.seconds) + (now.left ? ' left' : ''); });
      strip.fill(now.percent);
      return now;
    };
    chip.setAttribute('aria-label', label + ', ' + draw().word.toLowerCase());
    tickers.push(draw);
    const isOpen = openIds.has(jobId), alone = isOpen && !openCard?.lane;
    chip.setAttribute('aria-expanded', String(isOpen));
    chip.addEventListener('click', event => { requestTouchVibration(event); show(alone ? null : {jobId, from: 'lane'}); });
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
  // Everything else about a job, folded: `first` (its times and steps), then facts, containers, sync, phases, log and other jobs.
  function advancedSection(group, main, ownerText, open, first) {
    const advanced = document.createElement('details');
    advanced.className = 'tp-advanced';
    advanced.dataset.advanced = '';
    if (open) advanced.open = true;
    const summary = document.createElement('summary');
    summary.textContent = ['queued', 'none'].includes(main.status) ? 'Details' : 'Every time and details';
    advanced.append(summary, ...first);
    if (main.status === 'none') return advanced;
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
    if (group.others.length) advanced.append(otherJobs(group));
    return advanced;
  }
  // One task's card (build-card.js): the color strip, when it started and when it should be live, its stages or its
  // place in line, the queue buttons, and everything else in one fold.
  function taskPanel(group, openKeys, linkedId) {
    // An open task without a live job has its card under its own ID (`cardId`), and a stand-in job while it has none.
    const main = group.main, id = group.cardId || main.job_id, row = group.row || null, known = main.status !== 'none';
    const detail = details.get(detailKey(group.main));
    const progress = jobProgress(group, detail);
    const live = progress.live, aside = asideOf(main);
    // The last read of a job from while it still ran says nothing about how it ended: its record does.
    const jobSnapshot = !live && !aside && ['queued', 'running'].includes(progress.snapshot.status) ? {} : progress.snapshot;
    const ageNow = () => (progress.snapshotAt ? liveSeconds(0, progress.snapshotAt, progress.offset) : 0);
    const serverNow = () => pageClock() / 1000 + progress.offset;
    const origin = provenance(main.summary);
    const ownerText = owner(main.origin || origin.origin, origin.session);
    // A finished card without a progress read (an older release) draws its steps from its receipt instead.
    const noStages = !(jobSnapshot.finished_stages || jobSnapshot.running_stages || jobSnapshot.upcoming_stages);
    const fromReceipt = !live && noStages ? receiptStages(main) || receiptStages(receiptFor(main.job_id)) : null;
    const fallback = !fromReceipt && noStages && known;
    const model = cardModel({main, snapshot: fromReceipt || (fallback ? {...jobSnapshot, ...phaseStages(main)} : jobSnapshot),
      jobs: snapshot.jobs, now: serverNow(), reason: main.reason});
    // It stands still on purpose: no step is silent or held.
    // Why it was cut off stands above its stages.
    if (aside) Object.assign(model, {mode: aside === 'settle' ? 'failed' : 'done', failure: null});
    const readAt = progress.job?.snapshot && Number.isFinite(progress.snapshotAt) ? progress.snapshotAt : null;
    const asked = detailAsked.get(detailKey(main));
    // A read that is too old stops the counts at the moment it was read, and a line below says so.
    const verdict = () => verdictLine(model, {age: live ? ageNow() : 0, now: serverNow(), readAt, askedAt: asked == null ? null : asked + progress.offset});
    const silent = () => ['old', 'silent'].includes(verdict()?.tone);
    const old = () => live && !frozen() && readAt != null && silent();
    const at = () => (old() ? readAt : serverNow());
    // Where it stands: for a task at rest its last part, for a live one a broker update of its own that waits or goes in.
    const task = row?.task || openTaskOf(group.task_id), receipt = !live && known ? receiptFor(main.job_id) : null;
    const update = task && installOf(host.installs(), group.task_id);
    const inside = mergedInside(main, model);
    const rest = row ? restingState(row) : !live && !aside ? restState({jobs: [main], closeout: closeoutRecord(main), clock}) : null;
    // Each release of a merged build has a commit of its own; the build has none.
    if (inside?.length && rest && main.status === 'completed') {
      const open = inside.filter(item => !item.committed).length;
      Object.assign(rest, {word: open ? 'live' : 'live and committed', title: open ? 'Live' : 'Live and committed',
        text: 'It went live at ' + clock(main.finished_at) + '. ' + (open ? 'The commit of ' + open + ' of its ' + inside.length + ' releases is not known here.' : inside.every(item => item.commit) ? 'Each release has its own commit, named below.' : 'Each release is committed.')});
    }
    const state = rest || (!aside && isInstalling(update) ? installState(update, {jobs: snapshot.jobs, installs: host.installs(), clock}) : null);
    const health = () => (rest ? {...rest, seconds: 0, percent: rest.tone === 'success' ? 100 : 0} : healthOf(main, model, at(), old() ? readAt : undefined));
    const parts = [];

    const card = document.createElement('article');
    card.className = 'build-card task-panel';
    card.dataset.active = String(live || Boolean(aside) || Boolean(row));
    card.dataset.task = group.key;
    card.dataset.taskId = group.task_id;
    card.dataset.card = id;
    if (group.jobs.some(job => job.job_id === linkedId)) card.classList.add('linked');
    const shown = shownBy(main);
    const strip = cardStrip(health, group.task_id || (inside ? 'Merged build' : ''), rest ? rest.tone === 'running' : ['building', 'checking'].includes(markerOf(shown, shown === main ? jobSnapshot : snapshotOf(shown))) && modelOf(shown).mode !== 'stuck');
    parts.push(strip);
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'tp-close';
    close.textContent = '×';
    close.setAttribute('aria-label', 'Close ' + groupName(group));
    close.addEventListener('click', event => {
      requestTouchVibration(event);
      closeCard(id);
    });
    strip.root.append(close);
    const body = document.createElement('div');
    body.className = 'bc-body';
    card.append(strip.root, body);

    const line = (className, text) => {
      const node = document.createElement('p');
      node.className = className;
      node.textContent = text;
      return node;
    };
    const titles = document.createElement('div');
    titles.className = 'tp-titles';
    const name = document.createElement('h3');
    name.className = 'tp-name';
    name.textContent = groupName(group);
    const session = sessionOf(main), holder = links.owner(group.task_id);
    if (!session.href && (!session.name || session.name === holder.name)) Object.assign(session, holder);
    // An open task that only ran checks has no kind of build yet: its files say which one to expect.
    const planned = plannedKind(task?.scopes), checking = !known || isCheck(main);
    const kind = !task || !checking ? kindOf(main) : (update ? 'Broker update' : planned ? planned + ' (expected)' : 'Kind of build not known yet');
    const meta = line('tp-meta', inside ? kind + (inside.length ? ', shared by ' + inside.length + ' releases' : '') : kind + (session.name ? ' by ' : ', no session known'));
    if (session.name) meta.append(sessionNode(session));
    if (task && isCheck(main)) meta.append((live ? '. Now: ' : '. Last job: ') + checkName(main));
    titles.append(name, meta);
    if (group.task_id && name.textContent === group.task_id) titles.append(line('tp-meta', 'The broker sent no description of this change.'));
    body.append(titles);

    const waiting = main.status === 'queued' ? lineOf(main) : null;
    const queue = queueControls({job: row ? {job_id: id, status: 'completed'} : main, line: queueLine(snapshot.jobs), state: queueStates.get(id), more: controlsFor(row ? {...group, main: {job_id: id, status: 'completed', summary: row.summary}} : group),
      disabled: frozen(), minutes: minutes(jobSeconds(main)),
      nameOf: job => groupName({key: job.task_id || job.job_id, task_id: job.task_id || '', jobs: [job], main: job}),
      onMove: (move, to) => { void changeQueue(group, 'queue_move', to, move.id, move.done); },
      onReturn: to => { void changeQueue(group, 'queue_bump', to, 'ask', ''); },
      lead: row ? null : leadOf(group, model),
      onAsk: asking => { controls = null; queueStates.set(main.job_id, {asking}); render(); focusQueue(asking ? 'next' : 'ask', main.job_id);
        // The question opens below its button, which can be the last thing on the screen.
        bringIntoView('.tp-returns'); }});
    if (queue) queue.dataset.for = id;
    const needs = aside === 'settle' ? asidePart(() => holdView(main.hold)) : aside ? asidePart(() => parkedView(main.parking || {}, serverNow(), clock)) : state ? asidePart(() => state) : null;
    if (queue && !needs && model.mode === 'stuck') body.append(queue);

    // When it started, and when it should be live.
    const caption = document.createElement('p');
    caption.className = 'bc-row bc-caption';
    const began = document.createElement('span'), ends = document.createElement('span');
    caption.append(began, ends);
    const release = laneOf(main).id !== 'checks';
    began.textContent = row ? (row.opened ? 'Opened ' + clock(row.opened) : '') : main.status === 'queued' ? 'In the queue since ' + clock(main.created_at) : 'Started ' + clock(shown.started_at ?? shown.created_at);
    const drawEnd = () => {
      const left = waiting ? waiting[waiting.length - 1].to : Array.isArray(model.totals.remaining) && !['stuck', 'waiting'].includes(model.mode)
        ? model.totals.remaining.map(value => Math.max(0, value - ageNow())) : null;
      ends.textContent = row ? (row.lastActivity ? 'Last change ' + clock(row.lastActivity) : row.lastJob ? 'Last job ' + clock(row.lastJob) : 'No job yet') : aside === 'audit' ? 'Built ' + clock(main.parking?.parked_at ?? serverNow()) : aside ? 'Cut off ' + clock(main.finished_at ?? serverNow()) : Number.isFinite(main.finished_at) ? (main.status === 'completed' ? (goesLive(main) ? 'Live ' : 'Done ') : (LABELS[main.status] || main.status).split(' ')[0] + ' ') + clock(main.finished_at)
        : left ? (left[1] <= 0 ? 'Past its usual time' : (release ? 'Live' : 'Done') + ' about ' + clock((waiting ? serverNow() : at()) + middle(left)))
        : live && !fallback ? 'No end time yet' : '';
    };
    drawEnd();
    parts.push({draw: drawEnd});
    body.append(caption);
    if (needs) { parts.push(needs); body.append(needs.root, ...(state && update?.state === 'pending' ? [host.approval(update, {focus: focusQueue})] : []), ...(queue ? [queue] : [])); }

    // The stages, or for a waiting build the line it is in.
    const onStep = index => {
      openSteps.set(main.job_id, index);
      render();
      inCard(id, '.bc-step[data-step="' + index + '"]')?.focus({preventScroll: true});
    };
    const onPick = index => {
      openSteps.delete(main.job_id);
      if (index == null) openTabs.delete(main.job_id); else openTabs.set(main.job_id, index);
      const from = Number(document.activeElement?.dataset?.tab);
      render();
      inCard(id, '.bc-tab[data-tab="' + (index ?? from) + '"]')?.focus({preventScroll: true});
    };
    const read = () => stagesOf(model.rows, {job: main, now: at(), age: live ? Math.max(0, at() - (readAt ?? at())) : 0});
    const quiet = () => { const idle = model.step?.idle ?? model.idle; return idle == null ? null : idle + Math.max(0, at() - (readAt ?? at())); };
    const wait = model.wait;
    const hold = () => {
      if (!wait) return '';
      const seconds = wait.since != null ? at() - wait.since : wait.seconds != null ? wait.seconds + ageNow() : null;
      return 'Waits for ' + wait.what + (seconds != null ? ', for ' + whole(seconds) : '')
        + (wait.behind?.task ? ', behind ' + wait.behind.task + (wait.behind.session ? ' (session “' + wait.behind.session + '”)' : '') : '') + '.';
    };
    const middlePart = waiting ? queuePart({rows: waiting, picked: openTabs.get(main.job_id), onPick, serverNow, health: row => (row.me ? health() : healthOf(row.job, modelOf(row.job), serverNow())), why: heldWords(main) || (held(jobSnapshot) || laneOf(main).id === 'checks' ? wait?.what : ''),
      nameOf: job => groupName({key: job.task_id || job.job_id, task_id: job.task_id || '', jobs: [job], main: job})})
      : stagePart({read, model, picked: openTabs.get(main.job_id), onPick, pickedStep: openSteps.get(main.job_id), onStep, quiet, hold});
    if (middlePart) { parts.push(middlePart); body.append(middlePart.root); }
    if (fallback && !waiting && (live || middlePart || receipts.get(main.job_id) === null)) body.append(line('tp-pending', !live && receipts.get(main.job_id) === null ? 'Reading the step times from the job record…'
      : !detailAt.has(detailKey(main)) && live ? 'Step timings are loading from the broker…'
      : 'No step timings recorded; the stages follow the build phases.'));
    const stale = line('tp-stale', '');
    body.append(stale);
    parts.push({draw: () => {
      const said = live ? verdict() : null;
      stale.textContent = savedAt ? 'This is how it stood at ' + clock(copyFrom()) + '. The broker is being asked for a fresh answer.' : frozen() ? 'The broker has not answered since. This is how it stood at ' + clock(copyFrom()) + '.' : said?.tone === 'old' ? 'The broker has not answered for ' + whole(serverNow() - readAt) + '. This is how it stood at ' + clock(readAt) + '.'
        : said?.tone === 'silent' ? said.text + '.' : '';
      card.classList.toggle('is-old', Boolean(stale.textContent));
    }});
    if (queue && model.mode !== 'stuck' && !needs) body.append(queue);
    const checks = newestChecks(group.jobs);
    if (task && checks.length) body.append(line('bc-text', 'Checks: ' + checks.map(({name, job}) => name + ' ' + (job.status === 'completed' ? 'passed ✓' : (LABELS[job.status] || job.status).toLowerCase()) + (job.finished_at ? ' ' + clock(job.finished_at) : '')).join(', ') + '.'));
    if (inside) body.append(insidePart(inside));
    const paths = receipt?.changed_paths || main.changed_paths || (task?.scopes || []).filter(scope => scope.startsWith('path:')), files = fileGroups(paths);
    // The late audit of the release this card shows (the newest release job), never of an older one.
    const late = lateAudit(group.jobs.find(job => !isCheck(job)));
    if (!inside) body.append(line('bc-text', files.length ? 'Changes: ' + filesLine(files) + '.' : task ? 'Changes: no file claimed yet.' : !live && known && receipts.get(main.job_id) === null ? 'Reading which files it changed…' : 'Its files are not listed here.'));
    const audited = auditsOf(main);
    if (audited) body.append(auditsPart(audited, clock));
    else if (late) body.append(line('bc-text', late.text));

    // The fold: every clock time, every step, the checks before release, then the job's own facts.
    const first = [];
    if (!waiting && model.rows.length) { const times = timeList({job: main, read}); parts.push(times); first.push(times.root); }
    const facts = [];
    if (model.check) facts.push('Check: ' + model.check.join(' · '));
    if (model.merge) {
      const members = (model.merge.members || []).map(member => String(member.job_id || '').slice(0, 8)
        + (member.task_id ? ' ' + member.task_id : '') + (member.route ? ' (' + member.route + ')' : ''));
      facts.push('Merged build' + (model.merge.group ? ' ' + String(model.merge.group).slice(0, 8) : '')
        + (members.length ? ': ' + members.join(', ') : model.merge.note ? ': ' + model.merge.note : ''));
    }
    if (commitOf(main)) facts.push('Commit: ' + commitOf(main).slice(0, 12));
    if (task && !audited) facts.push('Auditor: ' + (task.audit ? auditWords(task.audit) : 'this page is not told where the audit stands.'));
    if (model.pastWait) facts.push(model.pastWait);
    if (waiting) for (const item of model.waits) facts.push(item.text);
    first.push(...facts.map(text => line('tp-fact', text)));
    if (model.rows.length) {
      const steps = stepTable(model.rows, model.live);
      parts.push({draw: () => steps.draw(live ? Math.max(0, at() - (readAt ?? at())) : 0)});
      first.push(steps.table);
    }
    if (group.jobs.length) first.push(beforeRelease(group.jobs, detail));
    const past = task ? historyOf(group.task_id) : null;
    if (past?.failed || past?.unread) first.push(line('tp-fact', past.failed ? 'Its earlier jobs could not be read.' : past.unread + ' earlier job' + (past.unread === 1 ? ' is' : 's are') + ' not shown here.'));
    for (const {name, files: list} of files) first.push(line('tp-fact', name + ': ' + list.join(', ')));
    body.append(advancedSection(group, main, ownerText, openKeys.has(group.key), first));
    const draw = () => { for (const part of parts) part.draw(); };
    draw();
    if (live || aside || row) tickers.push(draw);
    return card;
  }
  // The releases a merged build carries: {jobId, task, title, session, files, reading, commit, committed}; null for any other job. The step detail names
  // them while it is read, the job record afterwards.
  function mergedInside(job, model) {
    if (job.task_id || !/^Merged build of /.test(job.summary || '')) return null;
    const ids = model.merge?.members?.map(member => member.job_id) || receiptFor(job.job_id)?.merge_members || [];
    return ids.map(jobId => {
      const listed = [...snapshot.jobs, ...olderJobs].find(other => other.job_id === jobId), named = model.merge?.members?.find(member => member.job_id === jobId);
      // Which files a release changes no longer moves once it is in a build: one read is enough.
      const read = receipts.get(jobId);
      if (read === undefined || read === false && Date.now() - receiptAt.get(jobId) > RECEIPT_AGAIN_MS) void readReceipt(jobId);
      // Its commit comes after the build went live, so then the record is read again until it is there.
      const record = job.status === 'completed' ? receiptFor(jobId) : receipts.get(jobId), text = provenance(listed?.summary).text.replace(/^Merged with \d+ others · /, '');
      return {jobId, task: named?.task_id || listed?.task_id || record?.task_id || '', title: text === jobId ? '' : text, session: sessionOf(listed || record || {}),
        files: fileGroups(record?.changed_paths || []), reading: receipts.get(jobId) === null, ...(job.status === 'completed' ? closeoutOf(record?.rebuild_closeout) : {})};
    });
  }
  function insidePart(inside) {
    const part = document.createElement('div'), title = document.createElement('p'), rows = document.createElement('ul');
    part.className = 'bc-inside';
    title.className = 'bc-text';
    title.textContent = inside.length ? 'Releases in this build:' : 'Which releases are in this build is not known yet.';
    for (const {jobId, task, title: about, session, files, reading, commit, committed} of inside) {
      const row = document.createElement('li');
      row.append(task || 'Release ' + jobId.slice(0, 8));
      // The page adds the session to a task it knows (task-links.js); this one names it where that has none.
      if (session.name && !links.owner(task).name) row.append(' (', sessionNode(session), ')');
      row.append((about ? ': ' + about.replace(/\.$/, '') : '') + '. ' + (files.length ? 'Changes: ' + filesLine(files) + '.' : reading ? 'Reading which files it changes…' : 'Its files are not listed here.') + (commit ? ' Commit ' + commit.slice(0, 8) + '.' : committed ? ' Committed.' : ''));
      rows.append(row);
    }
    part.append(title, rows);
    return part;
  }
  const inCard = (id, selector) => list.querySelector('.task-panel[data-card="' + CSS.escape(id) + '"] ' + selector);
  function bringIntoView(selector) {
    list.querySelector(selector)?.scrollIntoView({block: 'nearest', behavior: reducedMotion.matches ? 'auto' : 'smooth'});
  }
  // The one thing a card asks for: settle the release, five more minutes for its audit, or stop a stuck build. The first and the
  // last go through the same question as in Controls.
  function leadOf(group, model) {
    const main = group.main, hold = holdView(main.hold);
    const question = (id, label, tone) => ({label, key: id, tone, onPress: () => {
      controls = {jobId: main.job_id, name: groupName(group), asking: id};
      queueStates.delete(main.job_id);
      render();
      focusQueue('no', main.job_id);
      bringIntoView('.tp-control-ask');
      void readControls(group);
    }});
    if (controls?.jobId === main.job_id) return null;
    if (hold) return hold.action ? question('settle', hold.label, 'ask') : null;
    if (main.waiting_on_base && main.task_key) return question('alone', 'Release alone?', 'ask');
    if (main.parking) return main.parking.extendable ? {label: '+5 min', key: 'extend', onPress: () => { void extendWait(group); }} : null;
    return model.mode === 'stuck' && main.cancellation?.available && !main.cancellation.requested ? question('stop', 'Stop build', 'stop') : null;
  }
  // Five more minutes for the audit of one release, said on its card.
  async function extendWait(group) {
    const jobId = group.main.job_id;
    if (queueStates.get(jobId)?.busy) return;
    queueStates.set(jobId, {busy: true, message: 'Adding 5 minutes…'});
    render();
    let state = {message: 'Added 5 minutes.'};
    try { await extendPark(jobId); } catch (error) { state = {message: error.message, failed: true}; }
    while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50));
    await load();
    if (stopped) return;
    queueStates.set(jobId, state);
    render();
    if (openIds.has(jobId) && [null, document.body].includes(document.activeElement)) focusQueue('extend', jobId);
  }
  // A live card always has Controls. A finished one has them while its task is open or its release can be audited.
  // The task row of a group (the broker's open-task list, or read on its own) and the actions Controls offers for it; the
  // chip popover shows the same ones.
  const taskOf = group => (snapshot.scheduler?.tasks || []).find(row => row.label === group.task_id) || taskRows.get(group.task_id);
  const actionsOf = (group, task) => cardActions({job: group.main, release: group.jobs?.find(job => !isCheck(job)), task,
    audits: auditActions(auditsOf(group.main), clock, group.jobs?.find(job => !isCheck(job))), jobs: snapshot.jobs.filter(job => group.task_id ? job.task_id === group.task_id : job.job_id === group.main.job_id),
    phases: isActive(group.main) ? jobPhases(measured, group.main.job_id) : []});
  function controlsFor(group) {
    const main = group.main, open = controls?.jobId === main.job_id;
    const task = taskOf(group);
    // A task the broker no longer lists has ended (released or abandoned): its Controls close, unless a release is left to audit.
    if (!isActive(main) && !task && !actionsOf(group, task).length) { if (open) controls = null; return null; }
    const onToggle = () => {
      controls = open ? null : {jobId: main.job_id, name: groupName(group)};
      queueStates.delete(main.job_id);
      render();
      focusQueue('controls', main.job_id);
      if (!open) { bringIntoView('.tp-controls'); void readControls(group); }
    };
    if (!open) return {open, onToggle};
    const state = controls;
    const area = controlsArea({state, disabled: frozen(), loading: isActive(main) && !measured,
      actions: actionsOf(group, task),
      onAsk: action => {
        const before = state.asking;
        Object.assign(state, {asking: action?.id || null, reason: undefined, message: '', failed: false});
        render();
        focusQueue(action ? 'no' : 'do-' + before, main.job_id);
        bringIntoView('.tp-control-ask');
      },
      onRun: (action, reason) => { void runControl(group, task, action, reason); }});
    if (state.message) {
      const note = document.createElement('p');
      note.className = 'tp-queue-note';
      note.setAttribute('role', 'status');
      if (state.failed) note.dataset.tone = 'danger';
      note.textContent = state.message;
      area.append(note);
    }
    return {open, onToggle, area};
  }
  // What the page's own answer leaves out: the measured steps, and the row of a task past its first page.
  async function readControls(group) {
    try { measured = (await scheduler.send({action: 'resources'})).phases || {}; } catch { measured = measured || {}; }
    if (group.task_id && !(snapshot.scheduler?.tasks || []).some(row => row.label === group.task_id)) {
      try {
        const row = (await scheduler.send({action: 'reservations', task_id: group.task_id})).tasks?.find(item => item.label === group.task_id);
        if (row) taskRows.set(group.task_id, row); else taskRows.delete(group.task_id);
      } catch { /* the area shows what it knows */ }
    }
    if (!stopped && controls?.jobId === group.main.job_id) redraw();
    chipMenu.paint();
  }
  async function stopJob(job) {
    const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!identity.ok) throw Error('Sign in required');
    const me = await identity.json();
    if (!me.is_admin) throw Error('Administrator access required');
    // One ID per job: a repeat after a lost answer is the same request.
    if (!cancelRequests.has(job.job_id)) cancelRequests.set(job.job_id, crypto.randomUUID());
    const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(job.job_id) + '/cancel', {
      method: 'POST', credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
      body: JSON.stringify({request_id: cancelRequests.get(job.job_id), expected_job_ids: job.cancellation?.affected_job_ids || [job.job_id]})
    });
    const result = await response.json();
    if (!response.ok) throw Error(result.error || 'The stop request failed (' + response.status + ')');
    return result.disposition === 'stop_requested' ? 'Stopping. It ends at its next step.' : 'It is now ' + phaseLabel(result.disposition) + '.';
  }
  // Runs one action and returns what to say about it.
  async function applyControl(job, task, action, reason) {
    const kind = action.id.split(':')[0], phase = action.phase;
    if (kind === 'stop') return stopJob(job);
    if (kind === 'extend') { await extendPark(job.job_id); return 'Added 5 minutes.'; }
    if (kind === 'alone') {
      await scheduler.control({id: job.task_key, label: job.task_id}, 'stack_alone', reason);
      return 'It no longer waits for task ' + job.waiting_on_base + ' and releases alone at its turn.';
    }
    if (kind === 'audit-pre' || kind === 'audit-post') {
      await switchAudit(action.jobId, action.stage, !action.on);
      audits.delete(job.job_id);
      await readAuditsOf(job);
      return action.label + ' is now ' + (action.on ? 'off' : 'on') + ' for this build.';
    }
    if (kind === 'hand') { const said = await handOver(action.jobId); audits.delete(job.job_id); return said; }
    if (kind === 'audit') { audits.delete(job.job_id); await auditNow(action.jobId); return 'The audit starts within a minute. Its result shows on this card.'; }
    if (kind === 'settle') { await settleHold(holdView(job.hold), reason); return 'Settled. The queue starts again.'; }
    if (phase) {
      const args = {job_id: phase.job_id, phase_id: phase.phase_id, expected_revision: phase.revision || 0};
      if (kind === 'raise' || kind === 'lower') {
        const priority = (phase.priority || 0) + (kind === 'raise' ? 1 : -1);
        await scheduler.send({...args, action: 'priority', priority});
        return 'Priority is now ' + priority + '.';
      }
      await scheduler.send({...args, action: kind === 'clear' ? 'reconcile' : kind});
      return kind === 'pause' ? 'Pausing the compile.' : kind === 'resume' ? 'The compile goes on when memory allows.' : 'Cleared.';
    }
    if (kind === 'take') {
      await scheduler.takeOver(task, await scheduler.takeoverPreview(task), reason);
      return 'The task is now yours, as a new follow-up task.';
    }
    const result = await scheduler.control(task, kind === 'release' ? 'suspend' : 'abandon', reason);
    // The broker answers "blocked" without an error while work of the task is unsettled.
    if (result.status === 'blocked') throw Error(result.message || 'The task still has work that is not settled.');
    return kind === 'release' ? 'Claims released. The task and its edits stay.' : 'The task is abandoned.';
  }
  // `state` is the Controls area's own, or the chip popover's when that runs the action.
  async function runControl(group, task, action, reason, state = controls) {
    const job = group.main;
    if (!state || state.busy) return;
    Object.assign(state, {busy: true, message: 'Working on it…', failed: false});
    render();
    // Said once the list shows the change too.
    let result;
    try {
      result = {message: await applyControl(job, task, action, reason), asking: null, reason: undefined};
    } catch (error) {
      result = {message: error.message, failed: true};
    }
    while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50));
    detailAt.delete(group.task_id);
    taskRows.delete(group.task_id);
    await load();
    if (stopped) return;
    await readControls(group);
    Object.assign(state, result, {busy: false});
    lastResult = {task: groupName(group), message: result.message, failed: Boolean(result.failed)};
    render();
    if (controls === state) bringIntoView('.bq-coming-note');
    if (controls === state && [null, document.body].includes(document.activeElement)) focusQueue('do-' + action.id, job.job_id);
  }
  // The popover of a lane chip (chip-menu.js): the session's details and the Controls of the chip's card. It stands for any chip
  // whose card exists (a build, a check or an open task); a Host, production or Steward chip has no card here and keeps the
  // system's right-click menu. The queue buttons beside Controls on a card are not in it.
  function chipTarget(id) {
    const found = cardLookup(id);
    if (!found) return null;
    const {group} = found, row = group.row;
    // As the card does for an open task that has no job: the task stands in as a finished job.
    const shape = row ? {...group, main: {job_id: group.cardId, status: 'completed', summary: row.summary}} : group, task = taskOf(shape);
    const session = {...sessionOf(group.main)}, holder = links.owner(group.task_id);
    if (!session.href && (!session.name || session.name === holder.name)) Object.assign(session, holder);
    const actions = actionsOf(shape, task), controlled = isActive(shape.main) || Boolean(task) || actions.length > 0;
    return {name: groupName(group), session, members: membersOf(group.main), controls: controlled, disabled: frozen(), loading: isActive(shape.main) && !measured,
      actions, group: shape, task};
  }
  const chipMenu = createChipMenu({list, resolve: chipTarget,
    run: (id, action, reason, state) => { const target = chipTarget(id); if (target) return runControl(target.group, target.task, action, reason, state); },
    opened: id => { const target = chipTarget(id); if (target?.controls) void readControls(target.group); }});
  const chipMenuEvents = new AbortController();
  chipMenu.bind(chipMenuEvents.signal);
  // Dragging a waiting chip (chip-drag.js): the page asks first, reads the queue again, and moves only what was asked about.
  let renderHeld = false, moving = false;
  // The confirm window names builds as their chips do: by task, not by a whole description.
  const shortName = job => job.task_id || jobName(job);
  const jobName = job => groupName({main: job, jobs: [job], task_id: job.task_id});
  const chipDrag = createChipDrag({list, menu: chipMenu, line: () => frozen() ? [] : queueLine(snapshot.jobs),
    ended: () => { if (renderHeld && !stopped) render(); }, drop: (jobId, to) => { moving = true; void dropChip(jobId, to).finally(() => { moving = false; }); }});
  chipDrag.bind(chipMenuEvents.signal);
  async function dropChip(jobId, to) {
    const line = queueLine(snapshot.jobs), job = line.find(item => item.job_id === jobId), effect = job && moveEffect(jobId, to, line);
    if (!effect) return;
    const name = shortName(job), order = found => found && [found.position, ...found.passed.map(item => item.job_id)].join();
    if (!await confirmDialog({...moveQuestion(name, effect, line.length, shortName), approveLabel: 'Move', from: list}) || stopped) return;
    while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50));
    const readBefore = snapshot.readAt;
    await load();
    if (stopped) return;
    if (snapshot.readAt === readBefore) {
      lastResult = {task: name, message: 'Not moved: the queue could not be read again. Try once more when the list is fresh.', failed: true};
    } else if (order(moveEffect(jobId, to, queueLine(snapshot.jobs))) !== order(effect)) {
      lastResult = {task: name, message: 'Not moved: the queue changed meanwhile. The lanes show the new order.', failed: true};
    } else {
      await changeQueue({main: job, task_id: job.task_id}, 'queue_move', to, 'first', 'Moved');
      if (stopped) return;
      const state = queueStates.get(jobId) || {};
      lastResult = {task: name, message: state.message || 'Moved.', failed: Boolean(state.failed)};
    }
    render();
  }
  // A redraw replaces the card, which would shut the phone's keyboard: one that comes on its own waits until the
  // reason has been typed. The short wait after leaving the field lets a tap on a button land first.
  let redrawDue = false;
  const typing = () => Boolean(document.activeElement?.closest?.('.tp-control-ask input, .ha-approval input, .ha-approval select')) && list.contains(document.activeElement);
  // Nor between a press and its click: the button would be a new one by then, and the browser drops the click. A second is
  // the most it waits, for a release that never comes (outside the window).
  let pressTimer = null;
  const drawDue = () => { if (redrawDue && !stopped && !typing() && !pressTimer) render(); };
  const holdFor = ms => { clearTimeout(pressTimer); pressTimer = setTimeout(() => { pressTimer = null; drawDue(); }, ms); };
  list.addEventListener('pointerdown', () => holdFor(1000), {signal: chipMenuEvents.signal, passive: true});
  for (const type of ['pointerup', 'pointercancel']) {
    window.addEventListener(type, () => { if (pressTimer) holdFor(60); }, {signal: chipMenuEvents.signal, passive: true});
  }
  // The click ends the wait before its button hears it: what the button itself draws shows at once.
  window.addEventListener('click', () => {
    if (!pressTimer) return;
    clearTimeout(pressTimer);
    pressTimer = null;
    setTimeout(drawDue);
  }, {signal: chipMenuEvents.signal, capture: true, passive: true});
  function redraw() {
    if (typing() || pressTimer) redrawDue = true; else render();
  }
  list.addEventListener('focusout', () => setTimeout(drawDue, 600));
  // Focus on a queue or Controls button of one card or Coming row, or on the nearest one still usable.
  function focusQueue(key, owner, nearest = true) {
    const usable = [...list.querySelectorAll('.tp-queue[data-for="' + CSS.escape(owner) + '"] button:not(:disabled)')];
    (usable.find(node => node.dataset.queue === key) || nearest && usable[0] || null)?.focus({preventScroll: true});
  }
  // Moves the card's job in the queue or sends it back there, then reads the new order from the broker.
  async function changeQueue(group, action, to, key, done) {
    const jobId = group.main.job_id;
    if (queueStates.get(jobId)?.busy) return;
    queueStates.set(jobId, {busy: true, message: action === 'queue_move' ? 'Moving…' : 'Stopping the build…'});
    render();
    let state;
    try {
      await sendQueue(jobId, action, to);
      state = {done};
    } catch (error) {
      state = {message: error.message, failed: true};
    }
    // The read under way may have started before the change: wait for it, then read once more.
    while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50));
    // The step detail names who is ahead, so it is read again too.
    detailAt.delete(group.task_id);
    await load();
    if (stopped) return;
    const line = queueLine(snapshot.jobs), at = line.findIndex(job => job.job_id === jobId);
    if (state.done && at >= 0) state.message = state.done + ': now ' + (at + 1) + ' of ' + line.length + ' waiting.';
    queueStates.set(jobId, state);
    render();
    if (openIds.has(jobId) && [null, document.body].includes(document.activeElement)) focusQueue(key, jobId);
  }
  // The card of a production release, where its chip or its row opened it.
  function productionCard(release, openKeys) {
    const {root, draw} = production.card(release, {open: openKeys.has('production:' + release.id), focus: focusQueue,
      refocus: (name, index) => inCard(release.id, '.bc-' + name + (index == null ? '[aria-pressed=true]' : '[data-' + name + '="' + index + '"]'))?.focus({preventScroll: true}),
      onClose: () => closeCard(release.id)});
    root.dataset.card = release.id;
    if (draw) tickers.push(draw);
    return root;
  }
  // The Host lane: the shield, what waits for approval, then the production releases: the one being built and the finished ones.
  // The host actions with a chip there: those that wait for approval or run. A broker update of an open
  // task shows as that task: here while it waits for approval, else in the Broker lane. A task whose check runs meanwhile
  // stays where the check is, and its request stands here by itself.
  const hostRequests = () => [...host.waiting(), ...host.going()].filter(request => !(request.action === 'broker_install' && request.args?.task_id && [...(request.state === 'pending' ? [] : drawn.now.map(group => group.task_id)), ...drawn.coming.map(row => row.label)].includes(request.args.task_id)));
  function hostLane() {
    const asks = production.live().filter(release => release.status === 'awaiting_approval'), building = production.live().filter(release => !asks.includes(release)), requests = hostRequests();
    const releaseChip = release => laneChip(production.chip(release, serverOffset()), 'Production release ' + production.chip(release).name), count = asks.length + requests.length + drawn.asking.length + building.length;
    const past = production.finished(), chips = [...asks.map(releaseChip), ...drawn.asking.map(idleChip), ...requests.map(request => laneChip(host.chip(request), 'Host action: ' + host.chip(request).name)), ...building.map(releaseChip), ...past.shown.map(releaseChip)];
    if (past.more) chips.push(moreChip('Show older production releases', () => production.showAll()));
    if (past.unavailable) chips.push(Object.assign(document.createElement('span'), {className: 'qnote', textContent: 'Production releases unavailable'}));
    return laneCarousel({lane: {id: 'host', name: 'Host'}, items: [...Array(count)], label: host.label(count), chips}, count);
  }
  function hostCard(request) {
    const {root, draw} = host.card(request, {focus: focusQueue, onClose: () => closeCard(request.id)});
    root.dataset.card = request.id;
    if (draw) tickers.push(draw);
    return root;
  }
  // Shuts one card. In an open lane the others stay; the focus goes to the chip or row it came from, else to the lane's name.
  function closeCard(id) {
    const lane = openCard?.lane;
    if (lane) {
      openCard.closed.add(id);
      if (controls?.jobId === id) controls = null;
      render();
      if (!openIds.size) { openCard = null; render(); }
    } else show(null);
    const from = '[data-job="' + CSS.escape(id) + '"],[data-release="' + CSS.escape(id) + '"]';
    (list.querySelector(from) || list.querySelector(lane ? '.qlane[data-all="' + lane + '"]' : '.ha-label'))?.focus({preventScroll: true});
  }
  // Opens one card, or all of a lane, and closes any other; the same chip again closes it. Focus goes back to the control used.
  function show(card) {
    missing = '';
    const lane = card?.lane || (!card && openCard?.lane);
    openCard = card;
    controls = null;
    queueStates.forEach((state, id) => { if (!state.busy) queueStates.delete(id); });
    render();
    const chip = lane ? list.querySelector('.qlane[data-all="' + lane + '"]') : card && list.querySelector('.qchip[aria-expanded=true]');
    if (chip) chip.focus({preventScroll: true});
    if (!card?.lane && card?.from !== 'lane') return;
    // Low on the screen, or above it when a link further down was pressed, the card would open out of sight: bring the lanes up so it shows under them.
    const node = list.querySelector('.task-panel,.lp-panel');
    const top = node?.getBoundingClientRect().top;
    if (node && (top < 0 || top > window.innerHeight - 200)) {
      list.querySelector('.qlanes')?.scrollIntoView({block: 'start', behavior: reducedMotion.matches ? 'auto' : 'smooth'});
    }
  }
  // Opens a task's card from its ID: its build in the line, its place among the open tasks, or its last build, which is read
  // from the broker when the list no longer has it.
  async function openTask(id) {
    const live = drawn.now.find(group => group.task_id === id), row = drawn.coming.find(item => item.label === id), past = live || drawn.groups.find(group => group.task_id === id);
    if (live || row || past) { show({jobId: live || !row ? past.main.job_id : idleId(row), from: 'lane'}); return; }
    const say = text => { missing = text; render(); list.querySelector('.build-missing')?.scrollIntoView({block: 'center'}); };
    let jobId = (snapshot.older || []).find(job => job.task_id === id)?.job_id;
    if (!jobId) {
      say('Looking for task ' + id + '…');
      const waits = missing;
      try {
        const response = await fetch('/api/v3/builds/tasks/' + encodeURIComponent(id), {cache: 'no-store'});
        if (response.ok) jobId = (await response.json())?.task?.jobs?.[0]?.job_id;
        else if (response.status !== 404) throw Error();
      } catch {
        if (!stopped && missing === waits) say('The broker did not answer about task ' + id + '. Try again.');
        return;
      }
      // Something else was opened meanwhile.
      if (stopped || missing !== waits) return;
      if (!jobId) { say('Task ' + id + ' is closed, and the broker keeps no build of it to show.'); return; }
    }
    show({jobId, from: 'link'});
    list.querySelector('.bq-linked')?.scrollIntoView({block: 'start', behavior: reducedMotion.matches ? 'auto' : 'smooth'});
  }
  const links = taskLinks(panel, id => { void openTask(id); });
  // Server clock minus browser clock, from the list answer.
  const serverOffset = () => Number.isFinite(snapshot.now) && Number.isFinite(snapshot.readAt) ? snapshot.now - snapshot.readAt : 0;
  // The heading over the lanes, with a short count line.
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
  // An open task without a running or waiting job: its name, and its strip, which has no fill. `lastActive` is its last real change.
  const idleId = row => 'task:' + row.label;
  const idleName = row => groupName({task_id: row.label, jobs: historyOf(row.label).jobs, main: {summary: row.summary, job_id: ''}});
  const openTaskOf = label => (label && ((snapshot.scheduler?.tasks || []).find(task => task.label === label) || taskRows.get(label))) || null;
  const closeoutRecord = job => ({...receipts.get(job.job_id)?.rebuild_closeout, ...job.rebuild_closeout});
  const commitOf = job => closeoutRecord(job).commit || '';
  // All jobs of an open task. The list keeps only the newest, so the broker is asked for the others' IDs and statuses, one task at a
  // time; their receipts are read for an open card, or where one of them did not pass. {jobs, complete, failed, unread}
  const HISTORY_MAX = 60, HISTORY_RETRY_MS = 30000;
  const histories = new Map();
  let historyBusy = false;
  function historyOf(label) {
    const jobs = new Map(), kept = histories.get(label), ids = (kept?.all || []).map(job => job.job_id);
    // The list is newer than a receipt; a receipt of a job that still ran says nothing about how it stands now.
    for (const id of ids) if (receipts.get(id) && !isActive(receipts.get(id))) jobs.set(id, {...receipts.get(id), job_id: id});
    for (const job of [...(snapshot.older || []), ...olderJobs, ...snapshot.jobs]) if (job.task_id === label) jobs.set(job.job_id, {...jobs.get(job.job_id), ...job});
    const unread = ids.filter(id => !jobs.has(id)), passed = (kept?.all || []).every(job => jobs.has(job.job_id) || ['completed', 'cancelled'].includes(job.status));
    return {jobs: [...jobs.values()].sort((a, b) => (b.created_at || 0) - (a.created_at || 0)), complete: Boolean(kept?.all) && passed, failed: kept?.failed === true, unread: unread.length};
  }
  const newestListed = label => { const job = [...snapshot.jobs, ...olderJobs].filter(item => item.task_id === label).sort((a, b) => b.created_at - a.created_at)[0]; return job ? job.job_id + ' ' + job.status : 'none'; };
  let historyFirst = null;
  async function readHistories(tasks, first) {
    // The open card's task goes first, also when the others are being read.
    historyFirst = first;
    if (historyBusy || frozen() || document.hidden) return;
    historyBusy = true;
    try {
      const left = [...tasks];
      while (left.length) {
        const at = Math.max(0, left.findIndex(item => item.label === historyFirst)), [task] = left.splice(at, 1);
        const key = newestListed(task.label), kept = histories.get(task.label);
        if (stopped) return;
        if (!kept || kept.key !== key || kept.failed && Date.now() - kept.at > HISTORY_RETRY_MS) {
          const next = {key, at: Date.now(), all: kept?.all};
          try { next.all = (await scheduler.send({action: 'takeover_preview', task_id: task.label, task_key: task.id})).jobs; } catch { next.failed = true; }
          histories.set(task.label, next);
          if (JSON.stringify(next.all) !== JSON.stringify(kept?.all)) redrawSoon();
        }
        const {complete, jobs} = historyOf(task.label), release = jobs.find(job => !isCheck(job));
        // Its receipt says whether a release that went live is committed.
        if (release?.status === 'completed') receiptFor(release.job_id);
        if (task.label === historyFirst || !complete) for (const job of (histories.get(task.label).all || []).slice(-HISTORY_MAX)) {
          const kept = receipts.get(job.job_id);
          if (kept === undefined || kept === false && Date.now() - receiptAt.get(job.job_id) > HISTORY_RETRY_MS) await readReceipt(job.job_id);
        }
      }
    } finally { historyBusy = false; }
  }
  // Where an open task stands while no job of it runs or waits (release-state.js).
  const restingState = row => {
    const {jobs, complete} = historyOf(row.label), last = jobs.find(job => !isCheck(job)), heard = host.heardAt();
    const state = restState({task: row.task, jobs, complete, installs: host.installs(), installsFrom: host.listedFrom(), heard, all: snapshot.jobs, closeout: last && closeoutRecord(last), planned: plannedKind(row.task.scopes), clock});
    return heard && ['broker', 'host'].includes(state.lane) ? {...state, text: state.text + ' The host helper last answered at ' + clock(heard) + '.'} : state;
  };
  // An open task as the group its card draws; `status: 'none'` stands in while it has no job.
  const rowGroup = row => {
    const {jobs} = historyOf(row.label), main = jobs[0] || {job_id: idleId(row), task_id: row.label, status: 'none', summary: row.summary, created_at: row.opened};
    return {key: idleId(row), cardId: idleId(row), row, task_id: row.label, jobs, main, others: jobs.slice(1), active: false};
  };
  const auditWords = audit => String(audit.state || 'unknown').replaceAll('_', ' ') + [['prebuild', 'before the build'], ['postbuild', 'after it went live']].filter(([key]) => audit[key]).map(([key, words]) => ', ' + words + ': ' + String(audit[key]).replaceAll('_', ' ')).join('') + '.';
  const idleHealth = row => () => { const state = restingState(row); return {...state, ago: state.lane === 'recent', seconds: Math.max(0, pageClock() / 1000 + serverOffset() - (row.lastActive || row.opened || 0)), box: '', percent: 0}; };
  const idleChip = row => { const state = restingState(row); return laneChip({jobId: idleId(row), name: row.label, title: idleName(row), marker: state.tone === 'running' ? 'building' : null, whole: false, dim: row.dim && !state.lane && !openIds.has(idleId(row)), health: idleHealth(row)}, 'Open task: ' + spoken({task_id: row.label, jobs: [], main: {summary: row.summary, job_id: ''}})); };
  // One thing the steward found stuck: its chip and its card, which leads to the build or task it is about.
  const stuckChip = view => laneChip({jobId: steward.id(view), name: view.rule, marker: view.waiting_on_user ? null : 'waiting', whole: true, health: steward.health(view)}, 'Steward: ' + view.rule);
  // Clearing takes problems off the lane, nothing else; one that happens again comes back. `clearing` is the last press.
  let clearing = null;
  const clearOf = (key, views) => ({busy: clearing?.busy === true, message: clearing?.key === key ? clearing.message : '', run: () => void clearStuck(key, views)});
  async function clearStuck(key, views) {
    if (clearing?.busy) return;
    clearing = {key, busy: true, message: ''};
    render();
    let message = '';
    try {
      const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
      if (!identity.ok) throw Error('Sign in required');
      const me = await identity.json();
      const response = await fetch('/api/v3/admin/builds/steward/dismiss', {method: 'POST', credentials: 'same-origin',
        headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token}, body: JSON.stringify({incident_ids: views.map(view => Number(view.id))})});
      const result = await response.json().catch(() => ({}));
      if (!response.ok) throw Error(result.error || 'Clearing failed (' + response.status + '); try again.');
    } catch (error) { message = error.message; }
    // A read under way may be from before the change: wait for it, then read once more.
    while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50));
    await load();
    if (stopped) return;
    clearing = {key, busy: false, message};
    const left = steward.list();
    if ((openCard?.lane === 'steward' && !left.length) || (openCard?.jobId === key && !left.some(view => steward.id(view) === key))) openCard = null;
    render();
    if ([null, document.body].includes(document.activeElement)) {
      (list.querySelector('.tp-queue[data-for="' + CSS.escape(key) + '"] [data-queue=clear]') || list.querySelector('.bq-steward-all button') || list.querySelector('.qlane[data-all=steward]') || list.querySelector('.qlane'))?.focus({preventScroll: true});
    }
  }
  function stuckCard(view, now, idle) {
    const group = now.find(item => item.task_id === view.task), row = idle.find(item => item.label === view.task);
    const known = group ? groupName(group) : row ? idleName(row) : view.task;
    const {root, draw} = steward.card(view, {name: known, onClose: () => closeCard(steward.id(view)), clear: clearOf(steward.id(view), [view]),
      onShow: group ? {kind: 'build', open: () => show({jobId: group.main.job_id, from: 'lane'})} : row ? {kind: 'task', open: () => show({jobId: idleId(row), from: 'lane'})} : null});
    tickers.push(draw);
    return root;
  }
  // A finished release in the Recent lane: green or red without a fill, with how long ago it ended.
  const endedAgo = (at, tone, word) => () => ({tone, word, seconds: Math.max(0, pageClock() / 1000 + serverOffset() - at), percent: 0, ago: true});
  // A late audit's warning (never audited, faults found) replaces the completed tone and joins the spoken word.
  const recentChip = ({group, release, finished}) => { const late = lateAudit(release); return laneChip({jobId: release.job_id, ...chipName({...group, main: release}), marker: null, whole: false,
    health: endedAgo(finished, release.status === 'completed' ? late?.tone || (goesLive(release) ? 'success' : 'idle') : release.status === 'cancelled' ? 'idle' : 'danger', (LABELS[release.status] || release.status) + (late?.tone ? ', ' + late.word : ''))}, 'Finished: ' + spoken({...group, main: release})); };
  // The last chip of a lane that has more to show.
  function moreChip(label, onPress) {
    const node = document.createElement('button');
    node.type = 'button';
    node.className = 'qmore';
    node.textContent = 'Older';
    node.setAttribute('aria-label', label);
    node.addEventListener('click', event => { requestTouchVibration(event); onPress(); });
    return node;
  }
  // A linked job that is not in the list: its full card from its own receipt.
  function linkedCard(jobId) {
    const box = document.createElement('div');
    box.className = 'bq-linked';
    const cached = linkedJobs.get(jobId);
    if (cached === undefined) {
      linkedJobs.set(jobId, null);
      fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/result', {credentials: 'same-origin', cache: 'no-store'})
        .then(response => response.ok ? response.json() : null)
        .then(data => { linkedJobs.set(jobId, data?.job || false); if (!stopped) redraw(); })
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
      new Set(), jobId);
    box.append(node);
    return box;
  }
  const linkedJobs = new Map();
  // Finished jobs' receipts (…/result) for their step times, read once when their card is opened.
  const receipts = new Map();
  const audits = new Map(), AUDITS_AGAIN_MS = 15000;
  // Read again when it could not be read, was still running, or went live and has no commit yet: the broker commits after it ends.
  const RECEIPT_AGAIN_MS = 10000, COMMIT_WAIT_SECONDS = 3600;
  const receiptAt = new Map();
  const unsettled = job => !job || isActive(job) || goesLive(job) && job.status === 'completed' && !job.rebuild_closeout?.commit && Date.now() / 1000 - (job.finished_at || 0) < COMMIT_WAIT_SECONDS;
  // A failed closing step may be tried again at any time.
  const closingFailed = job => job && job.rebuild_closeout?.status === 'failed' && !job.rebuild_closeout.commit;
  function receiptFor(jobId) {
    const kept = receipts.get(jobId), waited = Date.now() - receiptAt.get(jobId);
    if (kept === undefined || kept !== null && (unsettled(kept) && waited > RECEIPT_AGAIN_MS || closingFailed(kept) && waited > HISTORY_RETRY_MS)) void readReceipt(jobId);
    return receipts.get(jobId) || null;
  }
  // The audits of an open card's build and its own switches: {answer (null until read), at, stamp}. Read again when the build
  // moved on, and every so often while an audit runs.
  const auditStamp = job => [job.status, job.phase, job.late_audit, job.parked_at].join();
  function auditsOf(job) {
    if (!job?.job_id || !job.task_id || job.job_id.startsWith('task:')) return null;
    const kept = audits.get(job.job_id);
    if (!kept || !kept.busy && !frozen() && (kept.stamp !== auditStamp(job) && Date.now() - kept.at > 2000
      || Date.now() - kept.at > (isGoing(kept.answer) || isActive(job) ? AUDITS_AGAIN_MS : HISTORY_RETRY_MS))) void readAuditsOf(job);
    return kept?.answer || null;
  }
  async function readAuditsOf(job) {
    const before = audits.get(job.job_id)?.answer || null, mine = {answer: before, at: Date.now(), stamp: auditStamp(job), busy: true};
    audits.set(job.job_id, mine);
    try { mine.answer = await readAudits(job.job_id); } catch { /* the card then shows what the list says */ }
    mine.busy = false;
    if (JSON.stringify(mine.answer) !== JSON.stringify(before)) { redrawSoon(); chipMenu.paint(); }
  }
  async function readReceipt(jobId) {
    const before = receipts.get(jobId);
    if (before === undefined) receipts.set(jobId, null);
    receiptAt.set(jobId, Date.now());
    let job = before || false;
    try {
      const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/result', {credentials: 'same-origin', cache: 'no-store'});
      if (response.ok) job = (await response.json())?.job || false;
    } catch {}
    receipts.set(jobId, job);
    if (JSON.stringify(job) !== JSON.stringify(before)) redrawSoon();
  }
  // Many answers in a row draw the page once.
  let redrawTimer = null;
  const redrawSoon = () => { redrawTimer ??= setTimeout(() => { redrawTimer = null; if (!stopped) redraw(); }, 200); };
  // More finished releases: from the jobs already in the list, then from the broker's light index of older ones (`older`), so
  // nothing older is requested at all.
  const unlistedOlder = () => (snapshot.older || []).filter(row => !olderJobs.some(job => job.job_id === row.job_id));
  function fillRecent(known) {
    const next = known < recentShown ? unlistedOlder().slice(0, recentShown - known) : [];
    olderJobs = [...olderJobs, ...next];
    return next.length > 0;
  }
  // Keeps the last list answer and the live tasks' step detail for this tab (sessionStorage), so the next
  // visit draws at once instead of an empty page with a spinner. Best effort: storage may be unavailable.
  // No log text is kept: job logs, output lines and first error lines are dropped (the shell also clears
  // this copy on sign-out, shell.js boot).
  function keep(data) {
    try {
      const live = new Set(data.jobs.filter(isActive).map(detailKey));
      const jobs = data.jobs.map(({log, log_bytes, log_truncated, ...job}) => job);
      const steps = snap => snap?.detail ? {...snap, detail: {...snap.detail, failure: undefined,
        steps: (snap.detail.steps || []).map(({last_line, ...step}) => step)}} : snap;
      const kept = [...details].filter(([id]) => live.has(id)).map(([id, item]) => [id, {...item, task: item.task
        ? {...item.task, jobs: (item.task.jobs || []).map(job => ({...job, snapshot: steps(job.snapshot)}))} : item.task}]);
      sessionStorage.setItem(SAVED_KEY, JSON.stringify({at: data.readAt * 1000, snapshot: {...data, jobs}, details: kept}));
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
  // Not beside an old list: fresh steps on it would mix two times on one card.
  async function loadDetails(groups) {
    if (frozen()) return;
    const now = Date.now();
    const stale = groups.map(group => detailKey(group.main)).filter(id => id
      && (!detailAt.has(id) || now - detailAt.get(id) > DETAIL_TTL_MS) && !detailPending.has(id));
    if (!stale.length) return;
    for (const id of stale) { detailPending.add(id); if (!detailAsked.has(id)) detailAsked.set(id, Date.now() / 1000); }
    let changed = false;
    await Promise.all(stale.map(async id => {
      try {
        const response = await fetch('/api/v3/builds/tasks/' + encodeURIComponent(id), {cache: 'no-store'});
        if (response.ok) {
          const data = await response.json();
          if (data?.task && !frozen()) {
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
    if (changed && !stopped) redraw();
  }
  function render() {
    // The chip under the pointer must stay the same one until it is released.
    renderHeld = chipDrag.busy();
    if (renderHeld) return;
    redrawDue = false;
    links.update(snapshot, details.values());
    scheduler.update(snapshot);
    steward.update(snapshot);
    resources.update(snapshot);
    // Keep the disclosure node intact so polling never resets its open state.
    leftoverList.replaceChildren();
    archived.draw(snapshot.archived_tasks, {disabled: frozen()});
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
      button.className = 'btn btn-sm';
      button.textContent = 'Mark reviewed';
      button.title = 'Clear this reminder after investigation. Retained work remains intact.';
      button.disabled = reviewed.has(notice.id) || frozen();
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
    // An older release may have changed since it was listed, such as by an audit asked for on its card.
    const fresh = new Map((snapshot.older || []).map(row => [row.job_id, row]));
    olderJobs = olderJobs.map(job => fresh.get(job.job_id) || job);
    const listed = new Set(snapshot.jobs.map(job => job.job_id));
    const jobs = [...snapshot.jobs, ...olderJobs.filter(job => !listed.has(job.job_id))];
    const groups = groupTasks(jobs);
    const nowSeconds = Date.now() / 1000 + serverOffset();
    const parts = splitSections(groups, snapshot.scheduler?.tasks, nowSeconds);
    drawn = {now: parts.now, coming: parts.coming, groups, asking: []};
    if (fillRecent(parts.recent.length)) { render(); return; }
    // The address's job_id opens its card once; opening or closing a card afterwards wins over it.
    const address = new URL(location.href).searchParams, link = address.get('job_id'), task = address.get('task_id');
    if (link !== lastLink) { lastLink = link; openCard = link ? {jobId: link, from: 'link'} : null; }
    // Its task_id opens that task's card, once the broker has said which tasks there are.
    if (task !== lastTask && !savedAt && snapshot.readAt) { lastTask = task; if (task && !link) setTimeout(() => { if (!stopped) void openTask(task); }); }
    const linkedId = openCard?.from === 'link' ? openCard.jobId : null;
    const holds = group => group.jobs.some(job => job.job_id === openCard?.jobId || openCard?.ids?.has(job.job_id));
    status.hidden = true;
    // Keep each panel's Advanced state and each lane's scroll position across a poll.
    const openKeys = new Set();
    for (const node of list.querySelectorAll('.task-panel')) {
      if (node.querySelector('details[data-advanced]')?.open) openKeys.add(node.dataset.task);
    }
    // A redraw replaces the queue buttons; the one in use keeps the keyboard.
    const queueOwner = list.contains(document.activeElement) ? document.activeElement.closest('.tp-queue')?.dataset.for : null;
    const queueKey = queueOwner ? document.activeElement.dataset.queue : null;
    // A stage tab, a step, the fold or a lane chip keeps the keyboard's focus through a refresh too.
    const held = list.contains(document.activeElement) ? document.activeElement : null;
    const heldCard = held?.closest('.task-panel')?.dataset.card, within = selector => '.task-panel[data-card="' + CSS.escape(heldCard) + '"] ' + selector;
    const heldAt = !held || queueKey ? '' : held.matches('.qchip') ? '.qchip[data-job="' + CSS.escape(held.dataset.job) + '"]' : held.matches('.ha-label') ? '.ha-label' : held.dataset.all ? '.qlane[data-all="' + held.dataset.all + '"]'
      : !heldCard ? '' : held.dataset.tab ? within('.bc-tab[data-tab="' + held.dataset.tab + '"]') : held.dataset.step ? within('.bc-step[data-step="' + held.dataset.step + '"]')
      : held.matches('.tp-advanced>summary') ? within('.tp-advanced>summary') : held.matches('.tp-close') ? within('.tp-close') : held.matches('.task-link') ? within('.task-link[data-task-id="' + CSS.escape(held.dataset.taskId) + '"]') : '';
    const laneScroll = new Map([...list.querySelectorAll('.qstrip')].map(strip => [strip.dataset.lane, strip.scrollLeft]));
    destroyCarousels(list);
    list.replaceChildren();
    tickers = [];
    if (lastResult) {
      const done = document.createElement('div');
      done.className = 'bq-result' + (lastResult.failed ? ' bq-result-failed' : '');
      done.setAttribute('role', 'status');
      const text = document.createElement('p');
      text.textContent = lastResult.task + ': ' + lastResult.message;
      done.append(text, cardButton('Dismiss', 'dismiss-result', () => { lastResult = null; render(); }));
      list.append(done);
    }
    if (savedAt) {
      // Drawn from the last answer this tab kept; replaced in place when the broker answers.
      const old = document.createElement('p');
      old.className = 'bq-saved';
      old.setAttribute('role', 'status');
      old.textContent = 'Showing the list from ' + new Date(savedAt).toLocaleTimeString() + '; asking the broker for a fresh one…';
      list.append(old);
    } else if (isStale()) {
      const old = document.createElement('p');
      old.className = 'bq-saved bq-stale';
      old.setAttribute('role', 'status');
      old.textContent = 'This list is from ' + new Date(snapshot.readAt * 1000).toLocaleTimeString() +
        '; the broker has not answered since. Actions are off until it does.';
      list.append(old);
    }
    if (missing) {
      const note = document.createElement('p');
      note.className = 'build-missing';
      note.setAttribute('role', 'status');
      note.textContent = missing;
      list.append(note);
    }
    // A linked job that is not in the list is fetched by its ID and shown first.
    if (linkedId && !groups.some(group => group.jobs.some(job => job.job_id === linkedId)) && !production.find(linkedId) && !host.find(linkedId)) list.append(linkedCard(linkedId));

    // NOW: a chip per running or waiting job, in its lane; a tapped chip opens its card under the lanes.
    const now = parts.now;
    const running = now.filter(group => group.main.status === 'running').length;
    const queued = now.filter(group => group.main.status === 'queued').length;
    const settle = now.filter(group => asideOf(group.main) === 'settle').length, audits = now.filter(group => asideOf(group.main) === 'audit').length;
    const decisions = now.filter(group => group.main.status === 'needs_decision').length;
    const releasing = production.live(), asking = host.waiting().length + releasing.filter(release => release.status === 'awaiting_approval').length, openRelease = openCard ? production.find(openCard.jobId) : null;
    const openRequest = openCard && !openRelease ? host.find(openCard.jobId) : null;
    const atWork = running + releasing.filter(release => release.status !== 'awaiting_approval').length;
    const busy = now.length || releasing.length || asking;
    // Every open task is in one place: an installing or uncommitted one in the lane of its kind, any other among the open tasks.
    // One that is live and committed but still holds file reservations stands with the finished releases.
    const placed = parts.coming.map(row => ({row, lane: restingState(row).lane})).filter(item => item.lane), resting = placed.filter(item => !['recent', 'host'].includes(item.lane)), elsewhere = parts.coming.filter(row => !placed.some(item => item.row === row));
    drawn.asking = placed.filter(item => item.lane === 'host').map(item => item.row);
    const installs = host.installs() || [], updating = label => {
      if (!openTaskOf(label)) return false;
      const {jobs} = historyOf(label), release = jobs.find(job => !isCheck(job));
      return updateOpen(installOf(installs, label), jobs) || release?.operation === 'host_service_deploy' && release.status === 'completed' && !closeoutOf(closeoutRecord(release)).committed;
    }, waitingUpdates = resting.filter(({row}) => isInstalling(installOf(installs, row.label))).length;
    list.append(sectionHead('Builds', [busy ? '' : 'nothing running or waiting', settle ? settle + ' to settle' : '', asking ? asking + (asking === 1 ? ' needs approval' : ' need approval') : '', atWork ? atWork + ' running' : '', queued ? queued + ' waiting' : '', audits ? audits + ' in audit' : '',
      decisions ? decisions + (decisions === 1 ? ' needs a decision' : ' need a decision') : '',
      waitingUpdates ? waitingUpdates + (waitingUpdates === 1 ? ' broker update under way' : ' broker updates under way') : '', elsewhere.length ? elsewhere.length + ' open' + (elsewhere.length === 1 ? ' task' : ' tasks') : ''].filter(Boolean).join(' · ')));
    // What is open under the lanes: the chip's card, or all of a lane. A build that finishes while its card is open keeps
    // the card, with its result.
    const rows = laneRows(now, isActive, resting, (group, job) => (updating(group.task_id) ? 'broker' : laneOf(shownBy(job)).id)).map(row => ({...row, items: mergedFirst(row.items, item => item.job || {job_id: idleId(item.row)}, buildOf)})), idle = elsewhere, all = openCard?.lane;
    const finished = [...parts.recent, ...placed.filter(item => item.lane === 'recent').map(({row}) => {
      const release = historyOf(row.label).jobs.find(job => !isCheck(job));
      return {row, release, finished: release.finished_at || release.created_at || 0};
    })].sort((a, b) => b.finished - a.finished);
    const recent = mergedFirst(finished.slice(0, recentShown), item => item.release, buildOf);
    if (all === 'recent') for (const item of recent) openCard.ids.add(item.row ? idleId(item.row) : item.release.job_id);
    else if (all && all !== 'idle' && all !== 'steward') for (const item of rows.find(row => row.lane.id === all)?.items || []) openCard.ids.add(item.row ? idleId(item.row) : item.job.job_id);
    if (all === 'idle') for (const row of idle) openCard.ids.add(idleId(row));
    // The card of an ID: the live job of its task, else the open task itself, else that finished job. A task keeps its card
    // while its jobs come and go.
    const rowOf = label => parts.coming.find(row => row.label === label);
    const cardOf = (cardId, from) => {
      const label = /^task:/.test(cardId) ? cardId.slice(5) : null, found = label === null ? laneCard(groups, {jobId: cardId, from}, isActive) : null;
      const row = rowOf(label ?? (found && !found.live ? found.group.task_id : null));
      if (row) return {group: rowGroup(row), live: false};
      const group = label === null ? found?.group : now.find(item => item.task_id === label);
      if (!group) return null;
      // A live card of an open task lists its earlier jobs too.
      const more = isActive(group.main) && openTaskOf(group.task_id) ? historyOf(group.task_id).jobs.filter(job => !group.jobs.some(other => other.job_id === job.job_id)) : [];
      return {group: {...group, jobs: [...group.jobs, ...more], others: [...group.jobs.filter(job => job !== group.main), ...more]}, live: isActive(group.main)};
    };
    cardLookup = cardId => cardOf(cardId, 'lane');
    const idOf = item => item.group.cardId || item.group.main.job_id, seen = new Set();
    const cards = (!all ? [openCard && cardOf(openCard.jobId, openCard.from)] : [...openCard.ids].map(cardId => cardOf(cardId, 'lane')))
      .filter(item => item && !(all && openCard.closed.has(idOf(item))) && !seen.has(idOf(item)) && seen.add(idOf(item)));
    const stuck = steward.list(), stuckOpen = stuck.filter(view => (all === 'steward' ? !openCard.closed.has(steward.id(view)) : openCard?.jobId === steward.id(view)));
    openIds = new Set([...cards.map(idOf), ...stuckOpen.map(steward.id), openRelease?.id, openRequest?.id].filter(Boolean));
    // One carousel per lane that has a running or waiting job, then what the steward found stuck, the open tasks that are not
    // queued and the finished releases, most recent first. The Host lane always shows: its shield is the lock.
    const lanes = document.createElement('div');
    lanes.className = 'qlanes';
    lanes.append(hostLane());
    for (const row of rows) lanes.append(laneCarousel(row, now.length - settle - audits));
    if (stuck.length) lanes.append(laneCarousel({lane: {id: 'steward', name: 'Steward', unit: 'problem', about: 'What the build steward found stuck' + (steward.runs() ? '; it is working on it now' : '')}, items: stuck, chips: stuck.map(stuckChip)}, stuck.length));
    if (preview.ready()) lanes.append(laneCarousel({lane: {id: PREVIEW, name: 'Live preview', unit: 'task', panel: true, about: "Shows open tasks' page edits to you only"}, items: Array(preview.count()).fill(null), chips: preview.chips(all === PREVIEW ? openCard.at : null)}, 0));
    if (idle.length) lanes.append(laneCarousel({lane: {id: 'idle', name: 'Open tasks', unit: 'task', about: 'Tasks being written, ready to release or stopped; nothing of them runs or waits'}, items: idle, chips: idle.map(idleChip)}, idle.length));
    if (recent.length) {
      const older = finished.length > recentShown || unlistedOlder().length;
      lanes.append(laneCarousel({lane: {id: 'recent', name: 'Recent', unit: 'release', about: 'Finished releases, newest first'}, items: recent,
        chips: [...recent.map(item => (item.row ? idleChip(item.row) : recentChip(item))), ...(older ? [moreChip('Show older releases', () => { recentShown += RECENT_PAGE; render(); })] : [])]}, recent.length));
    }
    list.append(lanes);
    if (all === PREVIEW && preview.ready()) list.append(preview.panel());
    for (const item of cards) list.append(taskPanel(item.group, openKeys, linkedId));
    if (openRelease) list.append(productionCard(openRelease, openKeys));
    else if (openRequest) list.append(hostCard(openRequest));
    if (all === 'steward' && stuck.length) list.append(clearAllCard(stuck.length, clearOf('steward', stuck)));
    for (const view of stuckOpen) list.append(stuckCard(view, now, parts.coming));
    const total = snapshot.scheduler?.total, read = (snapshot.scheduler?.tasks || []).length;
    // Shown whatever is open: only past the page's 220-task reading limit does any open task lack a chip.
    if (Number.isFinite(total) && total > read) list.append(Object.assign(document.createElement('p'), {className: 'bq-coming-note', textContent: (total - read) + ' of ' + total + ' open tasks (older ones) are not shown here.'}));

    // A task or release that its own action took off the list still gets its answer.
    if (controls?.message && !idle.some(row => idleId(row) === controls.jobId) && !jobs.some(job => job.job_id === controls.jobId)) {
      const note = document.createElement('p');
      note.className = 'bq-coming-note';
      note.setAttribute('role', 'status');
      note.textContent = controls.name + ': ' + controls.message;
      list.append(note);
    }
    links.flush();
    if (all === PREVIEW && preview.ready()) preview.refocus(held);
    // At once, not in the next frame: a second redraw before that frame would keep the start of the lane as its place.
    // After the cards: setting it lays the page out, and without them a reader far down the page would be moved up.
    for (const strip of lanes.querySelectorAll('.qstrip')) strip.scrollLeft = laneScroll.get(strip.dataset.lane) || 0;
    if (queueKey) focusQueue(queueKey, queueOwner, false);

    const single = cards.length === 1 ? cards[0].group.task_id : null, first = single && openTaskOf(single);
    void readHistories([...(first ? [first] : []), ...parts.coming.map(row => row.task)], single);
    // Step detail only for what is live, opened or linked; finished rows need no broker read.
    if (heldAt) list.querySelector(heldAt)?.focus({preventScroll: true});
    chipMenu.paint();
    void loadDetails([...groups.filter(group => group.active || holds(group)), ...cards.map(item => item.group).filter(group => group.row && group.jobs.length)]);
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
  // #411: the dashboard answer holds only the first page of open tasks (20, oldest first), so the newest had no chip,
  // card or Controls. The rest are read page by page through the scheduler route, at most every TASK_PAGES_MS and
  // at most TASK_PAGES_MAX pages (200 more tasks); past that the page says how many it does not show.
  const TASK_PAGES_MS = 30000;
  const TASK_PAGES_MAX = 10;
  let laterTasks = [], laterAt = 0, laterTotal = null, laterUnread = 0, laterReading = false;
  async function readLaterTasks(first) {
    const tasks = [];
    // Past the limit the newest pages are read and the middle (older) ones left out, so the newest always show.
    const room = first.tasks.length + 20 * TASK_PAGES_MAX;
    // The scheduler route takes offsets up to 1000 (SchedulerRequest), so the start never goes past it.
    let offset = (first.total || 0) > room ? Math.min(1000, (first.total || 0) - 20 * TASK_PAGES_MAX) : first.next_offset, pages = 0;
    while (offset != null && pages < TASK_PAGES_MAX && !stopped) {
      const page = await scheduler.send({action: 'reservations', offset, limit: 20});
      tasks.push(...(page.tasks || []));
      offset = page.next_offset;
      pages++;
    }
    return {tasks, unread: Math.max(0, (first.total || 0) - first.tasks.length - tasks.length)};
  }
  async function withLaterTasks(data) {
    const first = data.scheduler;
    if (!first || !Array.isArray(first.tasks)) return;
    if (first.next_offset == null) { laterTasks = []; laterUnread = 0; laterTotal = first.total; return; }
    // One page reader at a time: one that outlived its time limit finishes in the background before another starts.
    if (!laterReading && (Date.now() - laterAt > TASK_PAGES_MS || laterTotal !== first.total)) {
      laterReading = true;
      const reading = readLaterTasks(first).finally(() => { laterReading = false; });
      // Its own time limit, so a hung page read never holds the list (#397).
      const read = await Promise.race([reading,
        new Promise((_, fail) => setTimeout(() => fail(Error('later tasks timed out')), READ_LIMIT_MS))]).catch(() => null);
      if (read) { laterTasks = read.tasks; laterUnread = read.unread; laterAt = Date.now(); laterTotal = first.total; }
    }
    const listed = new Set(first.tasks.map(task => task.id || task.label));
    first.tasks = [...first.tasks, ...laterTasks.filter(task => !listed.has(task.id || task.label))];
    first.unread = laterUnread;
  }
  async function load() {
    if (loading || stopped || document.hidden) return;
    loading = true;
    void preview.load();
    const abort = reading = new AbortController();
    const limit = setTimeout(() => abort.abort(new DOMException('The read timed out', 'TimeoutError')), READ_LIMIT_MS);
    try {
      const response = await fetch('/api/v3/admin/builds', {credentials: 'same-origin', cache: 'no-store', signal: abort.signal});
      if (!response.ok) throw Error('Build status unavailable (' + response.status + ')');
      const data = await response.json();
      if (!Array.isArray(data.jobs)) throw Error('Build status response is invalid');
      data.readAt = Date.now() / 1000;
      await withLaterTasks(data);
      withAside(data);
      savedAt = null;
      keep(data);
      if (!stopped) { snapshot = data; onStatus(data.jobs.filter(isActive).length); redraw(); }
      void newVersion.check();
    } catch (error) {
      // Dropped on purpose by a return to the page (wake): a fresh read follows at once, so say nothing.
      if (error?.name === 'AbortError') return;
      const text = error?.name === 'TimeoutError' ? 'The broker did not answer within ' + READ_LIMIT_MS / 1000 + ' s; trying again.' : error.message;
      if (!stopped) { leftovers.hidden = true; onStatus(0); status.hidden = false; status.textContent = text; }
    } finally {
      clearTimeout(limit);
      loading = false;
    }
  }
  // The folding parts of the page, each under the card it is in and its place there.
  const folds = () => {
    const seen = new Map();
    return [...panel.querySelectorAll('details')].map(node => {
      const name = (node.closest('.task-panel')?.dataset.card || '') + '|' + (node.getAttribute('aria-label') || node.className);
      seen.set(name, (seen.get(name) || 0) + 1);
      return [name + '|' + seen.get(name), node];
    });
  };
  // What the reader has open, as plain data for the page's next version.
  const viewNow = () => ({
    card: openCard && {...openCard, ids: openCard.ids && [...openCard.ids], closed: openCard.closed && [...openCard.closed]},
    link: lastLink, task: lastTask, recent: recentShown, tabs: [...openTabs], steps: [...openSteps],
    folds: folds().filter(([, node]) => node.open).map(([name]) => name),
    lanes: [...list.querySelectorAll('.qstrip')].map(strip => [strip.dataset.lane, strip.scrollLeft])
  });
  // Whether the reader is in the middle of something a new copy of the page would lose.
  const busy = () => Boolean(controls || lastResult || preview.busy() || lessons.busy() || panel.querySelector('dialog[open]') || [...panel.querySelectorAll('input[type=password]')].some(input => input.value)
    || !auditorsUnsaved.hidden || chipMenu.isOpen() || chipDrag.busy() || moving
    || [...queueStates.values()].some(state => state.busy || state.asking)
    || panel.contains(document.activeElement) && document.activeElement.matches('input,select,textarea,[contenteditable]'));
  if (view) {
    openCard = view.card && {...view.card, ids: view.card.ids && new Set(view.card.ids), closed: view.card.closed && new Set(view.card.closed)};
    lastLink = view.link;
    lastTask = view.task;
    recentShown = view.recent;
    for (const [id, tab] of view.tabs) openTabs.set(id, tab);
    for (const [id, step] of view.steps) openSteps.set(id, step);
  }
  restore();
  if (view) {
    for (const [name, node] of folds()) if (view.folds.includes(name)) node.open = true;
    for (const strip of list.querySelectorAll('.qstrip')) strip.scrollLeft = new Map(view.lanes).get(strip.dataset.lane) || 0;
  }
  void load();
  void loadAuditors();
  void lessons.load();
  // Every 10 s: the broker rebuilds its answer only when something changed, so a faster poll adds load, not news.
  const timer = setInterval(load, 10000);
  const ticker = setInterval(() => {
    for (const draw of tickers) draw();
    if (isStale() !== wasStale) { wasStale = !wasStale; redraw(); }
  }, 1000);
  // Back on the page or the network: read at once instead of waiting for the next poll.
  const wake = () => {
    if (document.hidden) return;
    if (!loading) { void load(); return; }
    reading?.abort();
    (async () => { while (loading && !stopped) await new Promise(resolve => setTimeout(resolve, 50)); void load(); })();
  };
  document.addEventListener('visibilitychange', wake);
  window.addEventListener('online', wake);
  return Object.assign(() => {
    stopped = true;
    reading?.abort();
    destroyCarousels(list);
    chipMenuEvents.abort();
    links.destroy();
    scheduler.destroy();
    host.destroy();
    production.destroy();
    lessons.destroy();
    preview.destroy();
    clearInterval(timer);
    clearInterval(ticker);
    document.removeEventListener('visibilitychange', wake);
    window.removeEventListener('online', wake);
    onStatus(0);
  }, {view: viewNow, busy});
}
