'use strict';
import {plainPhase} from './card-detail.js';
// The Builds page in three parts: NOW (running or waiting jobs), COMING (open broker tasks with no
// job running or queued) and RECENT (the finished releases, newest first). Pure functions; builds.js draws them.

const STOPPED = new Set(['failed', 'cancelled', 'stale', 'uncertain', 'interrupted']);
const FINISHED = status => status === 'completed' || STOPPED.has(status);
// How many finished releases the Recent lane shows, and adds each time.
export const RECENT_PAGE = 10;
export const IDLE_DIM_SECONDS = 86400;

// A check job of the broker (any `buildctl check`), as opposed to a release.
export const isCheck = job => Boolean(job?.check || job?.check_task) || job?.kind === 'check' || job?.operation === 'check';

// Plain names for each kind of broker check, with the feature profile when it is not the default one.
const CHECK_KINDS = {combined: 'Combined check', check: 'Compile check', test: 'Full test check', ui_test: 'Page test check',
  python_test: 'Broker Python check', clippy: 'Lint check', fmt: 'Format check', dependencies: 'Dependency check',
  crate: 'Crate compile check', merge_precheck: 'Merge check'};
export function checkName(job, progress) {
  const kind = job?.check_task || job?.check || progress?.kind;
  const profile = job?.feature_profile || progress?.profile;
  let name = CHECK_KINDS[kind] || (kind ? String(kind).replaceAll('_', ' ') + ' check' : 'Check');
  if (kind === 'test' && (job?.test_filter || progress?.filtered)) name = 'Focused test check';
  if (profile && profile !== 'default') name += ' (' + profile + ' features)';
  return name[0].toUpperCase() + name.slice(1);
}

// Splits task groups (builds.js groupTasks: {key, task_id, jobs, main, active}) into the three parts.
// `tasks` is the broker's open-task list (dashboard `scheduler.tasks`).
export function splitSections(groups, tasks = [], now = Date.now() / 1000) {
  const live = groups.filter(group => group.active);
  // Only running and queued jobs hold a place in the line; a job waiting for a decision does not.
  const line = live.filter(group => ['running', 'queued'].includes(group.main.status));
  const place = new Map(line.map((group, index) => [group.key, {index, total: line.length}]));
  const busy = new Set(live.map(group => group.task_id).filter(Boolean));
  const coming = (Array.isArray(tasks) ? tasks : [])
    .filter(task => task?.label && !busy.has(task.label) && task.state !== 'complete' && task.state !== 'abandoned')
    .map(task => comingRow(task, groups.find(group => group.task_id === task.label), now))
    .sort((a, b) => (b.lastActive || 0) - (a.lastActive || 0));
  // A finished release: the newest finished non-check job of a task with nothing running.
  const releases = [];
  for (const group of groups) {
    if (group.active) continue;
    const release = group.jobs.find(job => !isCheck(job) && FINISHED(job.status));
    if (release) releases.push({group, release, finished: release.finished_at || release.created_at || 0});
  }
  releases.sort((a, b) => b.finished - a.finished);
  return {now: live, place, coming, recent: releases};
}

// One COMING row: what the task changes and where it stands, in plain words.
export function comingRow(task, group, now) {
  const scopes = Array.isArray(task.scopes) ? task.scopes : [];
  const modules = scopes.filter(scope => scope.startsWith('module:')).map(scope => scope.slice(7));
  const paths = scopes.filter(scope => scope.startsWith('path:')).length;
  const last = group?.jobs?.[0];
  // The newest job's time stands for the task's last activity: the broker's heartbeat (and its idle_seconds,
  // counted from it) is a keep-alive every open task sends each minute, so it says nothing about work.
  const lastJob = Math.max(last?.finished_at || 0, last?.created_at || 0) || null;
  // The work item's last real change, when the broker sends it (last_activity_at); else the newest job.
  const lastActivity = Number(task.last_activity_at) || null;
  const lastActive = Math.max(lastActivity || 0, lastJob || 0) || Number(task.created) || 0;
  // A check job's summary is the check's own ("Isolated Cargo check"), not the task's.
  const summary = task.summary || (last && !isCheck(last) ? last.summary : '') || '';
  return {label: task.label, session: task.session || last?.session_name || '', summary,
    modules, paths, state: comingState(task, last), opened: Number(task.created) || null, lastActive, lastJob, lastActivity,
    idle: lastActive ? Math.max(0, now - lastActive) : null, dim: lastActive ? now - lastActive > IDLE_DIM_SECONDS : false,
    jobId: last?.job_id || null};
}

// Where an open task stands, from its broker state and its newest job: a short `word` for its strip and the whole `text`.
export function comingState(task, last) {
  if (task.state === 'orphaned') return {tone: 'danger', word: 'Session gone', text: 'Owner stopped sending keep-alives'};
  if (task.state === 'waiting_install' || task.install_waiting) return {tone: 'progress', word: 'Waiting to install', text: 'Waiting for an install turn'};
  if (last && STOPPED.has(last.status) && !isCheck(last)) {
    return {tone: 'danger', word: 'Release failed', text: 'Parked after a failed release' + (last.reason ? ': ' + firstLine(last.reason) : '')};
  }
  if (last && isCheck(last) && last.status === 'completed') return {tone: 'success', word: 'Ready to release', text: 'Checks passed, ready to release'};
  if (last && isCheck(last) && STOPPED.has(last.status)) {
    return {tone: 'danger', word: 'Check failed', text: 'Last check failed' + (last.reason ? ': ' + firstLine(last.reason) : '')};
  }
  if (last && !isCheck(last) && last.status === 'completed') return {tone: 'success', word: 'Released, still open', text: 'Released; not yet closed'};
  return {tone: 'idle', word: 'Editing', text: 'Editing'};
}

export function firstLine(text) {
  const line = String(text || '').split('\n').map(part => part.trim()).find(Boolean) || '';
  return line.length > 140 ? line.slice(0, 139) + '…' : line;
}

// "12 min", "3 h", "2 d": a short age for a row.
export function age(seconds) {
  if (!Number.isFinite(seconds)) return '—';
  if (seconds < 3600) return Math.max(1, Math.round(seconds / 60)) + ' min';
  if (seconds < 86400) return Math.round(seconds / 3600) + ' h';
  return Math.round(seconds / 86400) + ' d';
}

// A finished job's step table from its receipt's phase_timings (…/result): each timed step with its time and
// where it ran. A step left open by an earlier attempt (no seconds) is not shown. Null when there are none.
export function receiptStages(job) {
  const timings = (job?.phase_timings || []).filter(item => Number.isFinite(item?.seconds));
  if (!timings.length) return null;
  const steps = timings.map((item, index) => ({id: String(index + 1),
    name: plainPhase(item.phase) + (item.reused_from ? ' (reused)' : ''),
    state: ['failed', 'interrupted', 'cancelled'].includes(item.outcome) ? 'failed' : 'done',
    seconds: item.seconds, normal: null, where: item.where || 'server', reused: Boolean(item.reused_from)}));
  return {status: job.status, finished_stages: [], detail: {steps}};
}

// The parts of a combined check (check_task "combined"), in request order, one short item each:
// "dependencies 12 s ✓", "test build 450 s ✓" (when a test build ran, after the dependencies), "test:storage reused",
// "compile:live 107 s ✓ (sidekick)", "compile:default ✓ (by the test build)", "test:attachment not run: the test build
// failed", "compile:default …" (pending).
// A failed part names up to three failing tests. Empty when the row carries no parts (before the broker sends them).
export function combinedParts(job) {
  const rows = Array.isArray(job?.check_parts_result) ? job.check_parts_result
    : (Array.isArray(job?.check_parts) ? job.check_parts.map(part => ({part, status: 'pending'})) : []);
  const secs = value => Number.isFinite(value) ? Math.round(value) + ' s' : '';
  const item = row => {
    const status = row?.status || 'pending';
    const name = String(row?.part || 'part');
    if (status === 'reused') return {text: name + ' reused', tone: 'success'};
    if (status === 'pending') return {text: name + ' …', tone: 'idle'};
    if (status === 'not_run') return {text: name + ' not run' + (row.reason ? ': ' + firstLine(row.reason) : ''), tone: 'idle'};
    const where = row.where ? ' (' + row.where + ')' : '';
    if (status === 'failed') {
      const tests = (row.failing_tests || []).slice(0, 3).join(', ');
      return {text: name + ' ' + secs(row.seconds) + ' ✗' + where + (tests ? ': ' + tests : row.reason ? ': ' + firstLine(row.reason) : ''),
        tone: 'danger'};
    }
    // A part another step did (compile:default inside the test build) has no time of its own: showing the same
    // seconds twice would read as twice the work.
    if (row.covered_by) return {text: name + ' ✓ (by the ' + row.covered_by + ')' + where, tone: 'success'};
    return {text: (name + ' ' + secs(row.seconds)).trim() + ' ✓' + where, tone: 'success'};
  };
  const items = rows.map(item);
  const build = job?.combined_test_build;
  if (build && build.status) {
    const text = 'test build ' + secs(build.seconds) + (build.status === 'passed' ? ' ✓' : ' ✗');
    const at = rows.findIndex(row => row?.part === 'dependencies');
    items.splice(at + 1, 0, {text, tone: build.status === 'passed' ? 'success' : 'danger'});
  }
  return items;
}
