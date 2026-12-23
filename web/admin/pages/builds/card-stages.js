'use strict';
// What a build card and its lane chip say, worked out from the job row and the broker's step read: the health and
// progress of the color strip, the few stages a build goes through, and where a waiting build stands on the clock.
// Pure functions; build-card.js draws them.
import {STUCK_SECONDS} from './card-detail.js';
import {laneOf} from './lanes.js';
import {parkedView} from './parked.js';
import {goesLive, heldBy} from './release-state.js';

const STAGES = ['Setup', 'Compile', 'Test', 'Package', 'Go live'];
const over = status => ['completed', 'failed', 'cancelled', 'stale', 'uncertain', 'interrupted'].includes(status);

// ── Times in words ──
// Seconds under a minute, minutes and seconds under ten minutes, then whole minutes, and hours past ninety.
export function short(seconds) {
  const value = Math.max(0, Math.round(seconds || 0));
  return value < 60 ? value + ' s' : value < 600 ? Math.floor(value / 60) + ' min' + (value % 60 ? ' ' + value % 60 + ' s' : '')
    : value < 5400 ? Math.floor(value / 60) + ' min' : Math.floor(value / 3600) + ' h' + (Math.floor(value % 3600 / 60) ? ' ' + Math.floor(value % 3600 / 60) + ' min' : '');
}
export const whole = seconds => (seconds < 60 ? Math.max(0, Math.round(seconds)) + ' s' : seconds < 5400 ? Math.floor(seconds / 60) + ' min' : Math.floor(seconds / 3600) + ' h');
const pair = ([low, high]) => [Math.max(0, Math.round(low / 60)), Math.max(1, Math.round(high / 60))];
// A usual range: "8 to 12 min".
export function usual(range) {
  if (!range) return '';
  const [low, high] = pair(range);
  if (range[1] < 60) return 'under 1 min';
  return low === high ? 'about ' + high + ' min' : low < 1 ? 'up to ' + high + ' min' : low + ' to ' + high + ' min';
}

// ── Stages ──
// The stage a step belongs to by its name: null for work beside the stages, -1 when the name says nothing.
export function stageIndex(name) {
  const text = String(name || '').toLowerCase();
  if (/rollback|^early |component builds/.test(text)) return null;
  if (text === 'starting' || /depend|fetch/.test(text)) return 0;
  if (/^(deploy|switching|checking (the|api|loop|ui)|promoting|publish|wait(ing)? (for the publication|to publish)|stopping|starting|creating|renaming|recreat|installing|indexing)/.test(text)) return 4;
  if (/packag|image/.test(text)) return 3;
  if (/compile|test build|build test/.test(text)) return 1;
  if (/tests?\b|lint|format|clippy|check$/.test(text)) return 2;
  return /build/.test(text) ? 1 : -1;
}
const add = (a, b) => (a && b ? [a[0] + b[0], a[1] + b[1]] : a || b);
// Steps that share a number (2a, 2b) run at the same time: the longest of them counts.
function grouped(steps, read, larger, sum) {
  const groups = new Map();
  steps.forEach((step, index) => {
    const value = read(step), key = /^\d+/.exec(step.id || '')?.[0] || 'row' + index;
    if (value != null) groups.set(key, groups.has(key) ? larger(groups.get(key), value) : value);
  });
  return [...groups.values()].reduce(sum, null);
}

// How far a stage is, in percent: by its tests where the broker counts them, else by its time against the usual longest
// time. Only a finished stage is full.
function progressOf(stage) {
  if (stage.state === 'done' || stage.state === 'failed') return 100;
  if (stage.state === 'upcoming') return 0;
  const tests = stage.steps.find(step => step.state === 'running' && step.tests?.total)?.tests;
  const part = tests ? tests.done / tests.total : stage.usual && stage.seconds != null ? stage.seconds / Math.max(1, stage.usual[1]) : .5;
  return Math.min(96, Math.max(4, part * 100));
}

// The stages of a build with steps in them, in order: {name, state, steps, parts, begins, ends, seconds, usual, progress}, and `at`,
// the one it is in (or ended in). `parts` are its steps with the work done beside them, each with its own progress.
// Times are server seconds; `age` is the time since the step read.
// `plan` ({names, indexOf}) replaces the stages of a dev build with others.
export function stagesOf(rows, {job, now, age = 0, plan = {names: STAGES, indexOf: stageIndex}}) {
  const lane = laneOf(job).id, live = !over(job.status), list = plan.names.map(name => ({name, steps: [], parts: []}));
  if (lane === 'ui' || lane === 'plugins') list[1].name = 'Build';
  let seen = 0;
  for (const row of rows) {
    let index = plan.indexOf(row.name);
    // Work beside the stages shows in the one it runs in, and does not count for its times.
    if (row.early || index === null) { list[/test/i.test(row.name) ? Math.max(2, seen) : seen].parts.push(row); continue; }
    // Page tests of the packaged app, or a small build during deployment, do not take the card back a stage.
    if (index < 0 || (seen >= 3 && index < seen)) index = seen;
    seen = Math.max(seen, index);
    list[index].steps.push(row);
    list[index].parts.push(row);
  }
  const stages = list.filter(stage => stage.steps.length);
  const working = step => step.state === 'running' || step.state === 'waiting';
  let at = stages.findLastIndex(stage => stage.steps.some(step => step.state === 'failed'));
  if (at < 0) at = stages.findLastIndex(stage => stage.steps.some(working));
  if (at < 0) at = live ? stages.findIndex(stage => stage.steps.some(step => step.state === 'upcoming')) : stages.findLastIndex(stage => stage.steps.some(step => step.state !== 'upcoming'));
  if (at < 0) at = stages.length - 1;
  stages.forEach((stage, index) => {
    const active = stage.steps.some(working), moving = live && active ? age : 0;
    stage.state = stage.steps.some(step => step.state === 'failed') ? 'failed' : active ? 'current'
      : job.status === 'completed' || index < at ? 'done' : index === at && !live ? 'failed' : index === at && stage.steps.some(step => step.state !== 'upcoming') ? 'current' : 'upcoming';
    const starts = stage.steps.map(step => step.started ?? (step.state === 'running' && Number.isFinite(step.seconds) ? now - age - step.seconds : null)).filter(Number.isFinite);
    const begun = stage.steps.filter(step => !['upcoming', 'waiting'].includes(step.state));
    stage.begins = starts.length ? Math.min(...starts) : null;
    stage.ends = !active && begun.length && begun.every(step => Number.isFinite(step.started) && Number.isFinite(step.seconds)) ? Math.max(...begun.map(step => step.started + step.seconds)) : null;
    const counted = grouped(begun, step => (Number.isFinite(step.seconds) ? step.seconds : null), Math.max, (sum, value) => (sum || 0) + value);
    stage.seconds = stage.state === 'upcoming' ? null : active && stage.begins != null ? now - stage.begins
      : stage.ends != null && stage.begins != null ? stage.ends - stage.begins : counted == null ? null : counted + moving;
    stage.moving = live && active;
    stage.usual = grouped(stage.steps, step => step.normal, (a, b) => (b[1] > a[1] ? b : a), add);
    stage.progress = progressOf(stage);
    stage.parts = stage.parts.map(step => {
      const running = live && step.state === 'running', seconds = Number.isFinite(step.seconds) ? step.seconds + (running ? age : 0) : null;
      const name = step.name.replace(/^deploy: /, '');
      return {name: name[0].toUpperCase() + name.slice(1), state: step.state, seconds, usual: step.normal, where: step.where, tests: step.tests, line: step.line, reused: step.reused, step,
        begins: step.started ?? (running && seconds != null ? now - seconds : null),
        progress: progressOf({state: running ? 'current' : ['done', 'failed'].includes(step.state) ? step.state : 'upcoming', steps: [step], usual: step.normal, seconds})};
    });
  });
  // When the stages still to come should begin: after the usual middle of what is left of each one before.
  let next = live && at >= 0 && job.status !== 'parked' ? now : null;
  for (const stage of stages.slice(Math.max(0, at))) {
    if (stage.state === 'upcoming') stage.expected = next;
    if (next == null || !stage.usual) { next = null; continue; }
    const middle = (stage.usual[0] + stage.usual[1]) / 2;
    next += stage.state === 'upcoming' ? middle : Math.max(30, middle - (stage.seconds || 0));
  }
  return {stages, at};
}

// ── The color strip ──
// The usual finish always sits at 57 to 88% of the strip, on every card and chip; a late build runs past it.
export const FINISH = [57, 88];
export function place(seconds, range) {
  const [from, to] = FINISH;
  if (!range) return null;
  const low = Math.max(1, range[0]), high = Math.max(low + 1, range[1]);
  return seconds < low ? seconds / low * from : seconds < high ? from + (seconds - low) / (high - low) * (to - from)
    : Math.min(100, to + (seconds - high) / high * 24);
}

// The strip's tone (success only for what is finished and live, running, ready, warning, danger, idle), its words, the time beside them, how far it is filled (percent) and what
// the box on it says. `start` is a waiting build's expected start (expectedStart), `clock` formats a time.
export function stripOf({job, model, now, start = null, clock}) {
  const check = laneOf(job).id === 'checks', since = job.started_at ?? job.created_at;
  const end = Number.isFinite(job.finished_at) ? job.finished_at : now;
  const range = model.totals.normal, boxed = range ? 'usual ' + (range[1] < 60 ? '1 min' : pair(range)[0] === pair(range)[1] || pair(range)[0] < 1 ? pair(range)[1] + ' min' : pair(range).join(' to ')) : '';
  const ran = Number.isFinite(since) ? Math.max(0, end - since) : 0;
  const strip = (tone, word, seconds = ran, more = {}) => ({tone, word, seconds, box: boxed, percent: place(seconds, range) ?? (over(job.status) ? 100 : 8), moving: !over(job.status), ...more});
  if (job.hold) return strip('danger', 'Unsettled for', Math.max(0, now - (job.finished_at ?? job.hold.finished_at ?? now)), {box: 'holds the queue', percent: 100, moving: false});
  if (job.status === 'parked') {
    const {left, percent} = parkedView(job.parking || {}, now);
    return strip('warning', 'Expires in', left, {box: 'in audit', percent, left: true});
  }
  if (job.status === 'queued') {
    const waited = Math.max(0, now - job.created_at), wait = start && [waited + start.in[0], waited + start.in[1]];
    return strip('warning', heldBy(job) || model.wait?.held ? 'Held' : 'Waiting', waited, {box: start ? 'starts ' + clock(start.at) : '', percent: place(waited, wait) ?? 8});
  }
  if (job.status === 'needs_decision') return strip('danger', 'Needs a decision', model.wait?.since != null ? now - model.wait.since : ran, {box: '', percent: 100});
  if (job.status === 'completed') return strip(goesLive(job) ? 'success' : check ? 'ready' : 'idle', check ? 'Passed in' : 'Done in', ran, {percent: 100});
  if (job.status === 'cancelled') return strip('idle', 'Stopped after');
  if (over(job.status)) return strip('danger', {stale: 'Out of date after', uncertain: 'Unsettled after', interrupted: 'Interrupted after'}[job.status] || 'Failed after');
  if (job.status !== 'running') return strip('idle', 'Status “' + String(job.status).replaceAll('_', ' ') + '” for', ran, {box: '', percent: 0});
  if (model.mode === 'stuck') return strip('danger', 'Probably stuck');
  if (model.mode === 'waiting') return strip('warning', 'On hold');
  if (check) return strip('running', 'Checking');
  return strip('running', range && ran > range[1] ? 'Taking longer' : 'On track');
}

// ── Waiting builds ──
// The builds a waiting release has to let through, oldest place first, then itself: {job, now, me, range, from, to}.
// `line` is the queue in start order, `running` the releases at work, and `read(job)` gives a job's step read
// ({remaining_seconds, job_normal}). UI and plugin releases do not wait for a full build that runs beside them,
// unless the broker names it as what they wait for. A line that is `held` has no times. `from` and `to` are seconds from now, null once a time is unknown.
const hot = job => ['ui', 'plugins'].includes(laneOf(job).id);
export function waitLine(job, {line, running, read, held = false}) {
  if (laneOf(job).id === 'checks') return [{job, me: true, range: read(job).job_normal || null, from: null, to: null}];
  const named = String(read(job).queue?.blocker?.job_id || '');
  const blocks = other => laneOf(other).id !== 'checks' && other !== job && (!hot(job) || hot(other) || (named && other.job_id.startsWith(named)));
  const at = line.findIndex(other => other.job_id === job.job_id);
  const rows = [...running.filter(blocks).map(other => ({job: other, now: true, range: read(other).remaining_seconds || null})),
    ...line.slice(0, Math.max(0, at)).filter(blocks).map(other => ({job: other, range: read(other).job_normal || null})),
    {job, me: true, range: read(job).job_normal || null}];
  let low = 0, high = 0, known = !held;
  for (const row of rows) {
    row.from = known ? [low, high] : null;
    known = known && Array.isArray(row.range) && row.range.every(Number.isFinite);
    if (known) { low += row.range[0]; high += row.range[1]; }
    row.to = known ? [low, high] : null;
  }
  return rows;
}
export const middle = range => (range[0] + range[1]) / 2;
// When a waiting build should start: {in: [low, high] seconds, at: epoch}, or null when nobody can say.
export function expectedStart(rows, now) {
  const me = rows[rows.length - 1];
  return rows.length > 1 && me.from ? {in: me.from, at: now + middle(me.from)} : null;
}

// ── Silence ──
// The points on the silence ruler: a step may be quiet for its usual longest time, and is stuck after 15 minutes.
export const RULER_SECONDS = 1500;
export const worrySeconds = step => Math.min(STUCK_SECONDS, Math.max(120, Math.ceil((step?.normal?.[1] || 300) / 60) * 60));
