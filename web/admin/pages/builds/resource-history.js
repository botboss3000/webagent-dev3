'use strict';
// The larger graph a resource card opens: one measure over the last 30 minutes, the last 24 hours or a chosen
// range. The 30 minutes come with the page's own answer; a longer range is read from the broker's saved history
// (scheduler action `resource_history`), which answers with at most a few hundred steps, each with its average,
// lowest and highest reading. The pure parts are first; historyPanel() draws them.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {activityView} from './broker-activity.js';
import {createTextField} from '../../../components/config-controls/config-controls.js';

const MINUTE = 60, HOUR = 3600, DAY = 86400;
// The broker's own time has six hours in the place of the half hour, which only fits a build or two.
export const RANGES = [{id: 'half', name: '30 min', title: 'Last 30 minutes', seconds: 1800}, {id: 'six', name: '6 hours', title: 'Last 6 hours', seconds: 6 * HOUR},
  {id: 'day', name: '24 hours', title: 'Last 24 hours', seconds: DAY}, {id: 'custom', name: 'Custom'}];
// A range read longer ago than this is read again while its graph is open.
const REREAD_MS = 60000;
const SHORTEST_SECONDS = 5 * MINUTE;

// The page answer's own 30 minutes as steps ({at, avg, low, high}; null values where a reading is missing).
export function recentSteps(history, key) {
  const values = Array.isArray(history?.[key]) ? history[key] : [];
  return values.map((value, index) => {
    const known = Number.isFinite(value) ? value : null;
    return {at: history.until - (values.length - 1 - index) * history.step_seconds, avg: known, low: known, high: known};
  });
}

// A saved range as steps. `from` is the time of the first step.
export function savedSteps(answer, key) {
  const part = answer?.[key] || {};
  const pick = (list, index) => Number.isFinite(list?.[index]) ? list[index] : null;
  return (Array.isArray(part.avg) ? part.avg : []).map((_, index) => ({at: answer.from + index * answer.step_seconds,
    avg: pick(part.avg, index), low: pick(part.low, index) ?? pick(part.avg, index), high: pick(part.high, index) ?? pick(part.avg, index)}));
}

// The top of the scale: the measure's own top, or for a pressure the next of 20, 50 and 100.
export function scaleTop(top, high) {
  if (Number.isFinite(top) && top > 0) return Math.max(top, high);
  return [20, 50, 100].find(value => value >= high) || high;
}

// The averages as a line and the lowest to highest as a band, in a 100 by 100 box. A gap breaks both.
export function plot(steps, {from, to, top}) {
  const known = steps.filter(step => step.avg != null && step.at >= from && step.at <= to);
  if (!known.length) return null;
  const high = Math.max(...known.map(step => step.high)), low = Math.min(...known.map(step => step.low));
  const scale = scaleTop(top, high);
  const x = step => (step.at - from) / (to - from) * 100, y = value => 100 - value / scale * 100;
  const point = (step, value) => x(step).toFixed(2) + ' ' + y(value).toFixed(2);
  const runs = [];
  let run = null;
  for (const step of steps) {
    if (step.avg == null || step.at < from || step.at > to) { run = null; continue; }
    if (!run) runs.push(run = []);
    run.push(step);
  }
  return {scale, high, low, average: known.reduce((sum, step) => sum + step.avg, 0) / known.length,
    line: runs.map(part => 'M' + part.map(step => point(step, step.avg)).join('L')).join(''),
    band: runs.filter(part => part.length > 1).map(part => 'M' + part.map(step => point(step, step.high)).join('L')
      + 'L' + part.toReversed().map(step => point(step, step.low)).join('L') + 'Z').join(''),
    marks: known.map(step => ({...step, x: x(step), y: y(step.avg)}))};
}

// Four or so round clock times (or days) across a range, as {at, day, hour}: `day` marks a label that is a
// date, `hour` one that needs no minutes.
export function timeMarks(from, to, offsetSeconds = -new Date(from * 1000).getTimezoneOffset() * 60) {
  const span = to - from;
  const step = [5 * MINUTE, 10 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 5 * DAY, 7 * DAY, 14 * DAY]
    .find(value => span / value <= 4.5) || 30 * DAY;
  const marks = [];
  for (let at = Math.ceil((from + offsetSeconds) / step) * step - offsetSeconds; at <= to; at += step) marks.push({at, day: step >= DAY, hour: step >= HOUR});
  return marks;
}

// What is wrong with a chosen range, or '' when it can be read. `earliest` is the oldest saved reading, if known.
export function rangeProblem(from, to, now, earliest = null) {
  if (!Number.isFinite(from) || !Number.isFinite(to)) return 'Choose a start and an end.';
  if (from >= now) return 'The start is in the future.';
  if (to - from < SHORTEST_SECONDS) return to <= from ? 'The end must be after the start.' : 'Choose at least 5 minutes.';
  if (earliest != null && to <= earliest) return 'Readings start ' + dateTime(earliest) + '.';
  return '';
}

const clock = new Intl.DateTimeFormat(undefined, {hour: 'numeric', minute: '2-digit'});
const hour = new Intl.DateTimeFormat(undefined, {hour: 'numeric'});
const day = new Intl.DateTimeFormat(undefined, {month: 'short', day: 'numeric'});
const both = new Intl.DateTimeFormat(undefined, {month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit'});
const dateTime = at => both.format(new Date(at * 1000));
// A time as a datetime-local field holds it: local, to the minute.
export function fieldValue(at) {
  const date = new Date(at * 1000), two = value => String(value).padStart(2, '0');
  return date.getFullYear() + '-' + two(date.getMonth() + 1) + '-' + two(date.getDate()) + 'T' + two(date.getHours()) + ':' + two(date.getMinutes());
}

// Reads a saved range from the broker.
async function readHistory(from, to) {
  const options = {credentials: 'same-origin', cache: 'no-store'};
  const identity = await fetch('/api/v3/auth/me', options);
  if (!identity.ok) throw Error('Sign in required');
  const me = await identity.json();
  const response = await fetch('/api/v3/admin/builds/scheduler', {...options, method: 'POST',
    headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
    body: JSON.stringify({action: 'resource_history', from: Math.floor(from), to: Math.ceil(to)})});
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Error(data.error || 'The history could not be read (' + response.status + ')');
  return data;
}

const SVG = 'http://www.w3.org/2000/svg';
const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const button = (className, text, press) => {
  const node = el('button', className, text);
  node.type = 'button';
  node.addEventListener('click', event => { requestTouchVibration(event); press(event); });
  return node;
};

// The panel and its open(measure), close() and update(snapshot, now). It keeps its range while another measure opens.
export function historyPanel({onClose = () => {}} = {}) {
  const root = el('section', 'bq-history');
  root.id = 'bq-history';
  root.hidden = true;
  const title = el('h3', 'bq-history-title');
  const value = el('span', 'bq-history-value');
  const shut = button('btn btn-icon btn-quiet bq-close', '×', () => onClose());
  const head = el('div', 'bq-history-head');
  head.append(title, value, shut);
  const picks = el('div', 'bq-ranges');
  picks.setAttribute('role', 'group');
  picks.setAttribute('aria-label', 'Time range');
  const form = el('form', 'bq-custom');
  form.hidden = true;
  form.noValidate = true;
  const start = createTextField({type: 'datetime-local', label: 'From'}), end = createTextField({type: 'datetime-local', label: 'To'});
  for (const [name, field] of [['From', start], ['To', end]]) {
    const label = el('label', 'bq-custom-field');
    label.append(el('span', '', name), field.element);
    form.append(label);
  }
  const apply = el('button', 'btn btn-sm btn-primary', 'Show');
  apply.type = 'submit';
  const problem = el('p', 'bq-custom-problem');
  problem.setAttribute('role', 'alert');
  problem.hidden = true;
  form.append(apply, problem);
  const caption = el('p', 'bq-history-range');
  const readout = el('p', 'bq-history-readout');
  readout.setAttribute('aria-live', 'off');
  const box = el('div', 'bq-plot');
  box.tabIndex = 0;
  box.setAttribute('role', 'img');
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 100 100');
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('aria-hidden', 'true');
  const shape = (className, d = '') => { const path = document.createElementNS(SVG, 'path'); path.setAttribute('class', className); path.setAttribute('d', d); svg.append(path); return path; };
  shape('bq-plot-grid', 'M0 0L100 0M0 50L100 50M0 100L100 100');
  const band = shape('bq-plot-band'), line = shape('bq-graph-line');
  const cursor = el('span', 'bq-graph-at'), dot = el('span', 'bq-graph-dot');
  const area = el('div', 'bq-plot-area');
  area.append(svg, cursor, dot);
  const levels = el('div', 'bq-plot-levels'), times = el('div', 'bq-plot-times');
  box.append(levels, area, times);
  const message = el('p', 'bq-history-message');
  message.setAttribute('role', 'status');
  message.hidden = true;
  // The time labels under a graph or strip.
  const timeLabels = (from, to) => timeMarks(from, to).map(mark => {
    const label = el('span', '', (mark.day ? day : mark.hour ? hour : clock).format(new Date(mark.at * 1000)));
    const x = (mark.at - from) / (to - from) * 100;
    label.style.left = x + '%';
    // A label at either end stays inside the graph.
    label.dataset.edge = x < 8 ? 'start' : x > 92 ? 'end' : '';
    return label;
  });
  // The broker's busy and idle time has its own view in the place of the graph.
  const activity = activityView({clock: at => (range === 'custom' ? both : clock).format(new Date(at * 1000)), times: timeLabels});
  activity.root.hidden = true;
  root.append(head, picks, form, caption, readout, box, activity.root, message);

  let measure = null, host = {}, recent = null, worked = null, now = Date.now() / 1000;
  let range = 'half';          // the range drawn
  let picked = 'half';         // the range button pressed: Custom waits for its form
  let custom = null;           // {from, to} once chosen
  let saved = null;            // {range, from, to, answer, readAt}
  let earliest = null, drawn = null, pointer = null, ticket = 0;

  const buttons = RANGES.map(item => {
    const node = button('btn btn-sm bq-range', item.name, () => pick(item.id));
    node.dataset.range = item.id;
    picks.append(node);
    return node;
  });

  function pick(id) {
    picked = id;
    form.hidden = id !== 'custom';
    problem.hidden = true;
    if (id === 'custom') {
      const from = custom?.from ?? now - DAY, to = custom?.to ?? now;
      start.setValue(fieldValue(from));
      end.setValue(fieldValue(to));
      start.input.max = end.input.max = fieldValue(now);
      if (earliest != null) start.input.min = end.input.min = fieldValue(earliest);
      if (custom) { range = 'custom'; void load(); }
    } else { range = id; void load(); }
    paint();
  }
  form.addEventListener('submit', event => {
    event.preventDefault();
    const from = new Date(start.getValue()).getTime() / 1000, to = Math.min(now, new Date(end.getValue()).getTime() / 1000);
    const wrong = rangeProblem(from, to, now, earliest);
    problem.textContent = wrong;
    problem.hidden = !wrong;
    if (wrong) return;
    custom = {from, to};
    range = 'custom';
    void load();
  });

  function span() {
    if (range === 'custom') return custom;
    return {from: now - RANGES.find(item => item.id === range).seconds, to: now};
  }
  // Reads the drawn range unless it is the 30 minutes the page already has, or was read a moment ago.
  async function load() {
    pointer = null;
    activity.clear();
    // The page's own answer holds the broker's last 24 hours.
    if (range === 'half' || (measure?.activity && range !== 'custom')) { ticket++; say(''); paint(); return; }
    const {from, to} = span();
    if (saved?.range === range && (range === 'day' ? Date.now() - saved.readAt < REREAD_MS : saved.from === from && saved.to === to)) { say(''); paint(); return; }
    const mine = ++ticket;
    if (saved?.range !== range || range === 'custom') { saved = null; say('Reading the history…'); paint(); }
    try {
      const answer = await readHistory(from, to);
      if (mine !== ticket) return;
      saved = {range, from, to, answer, readAt: Date.now()};
      if (Number.isFinite(answer.earliest)) earliest = answer.earliest;
      say('');
    } catch (error) {
      if (mine !== ticket) return;
      say(error.message);
    }
    paint();
  }
  function say(text) { message.textContent = text; message.hidden = !text; }

  function paint() {
    if (!measure) return;
    root.setAttribute('aria-label', measure.label + ' history');
    title.textContent = measure.label;
    value.textContent = measure.activity ? '' : measure.format(measure.read(host));
    shut.setAttribute('aria-label', 'Close the ' + measure.label + ' graph');
    for (const node of buttons) {
      node.setAttribute('aria-pressed', String(node.dataset.range === picked));
      node.hidden = node.dataset.range === (measure.activity ? 'half' : 'six');
    }
    const window = range !== 'half' && saved?.range === range && !(measure.activity && range !== 'custom') ? {from: saved.from, to: saved.to} : span();
    readout.hidden = box.hidden = Boolean(measure.activity);
    activity.root.hidden = !measure.activity;
    if (measure.activity) {
      caption.textContent = range === 'custom' ? dateTime(window.from) + ' to ' + dateTime(window.to) : RANGES.find(item => item.id === range).title;
      const known = activity.draw(range === 'custom' ? saved?.answer?.activity : worked, window.from, window.to);
      if (!known && message.hidden) say('No broker records in this range.');
      return;
    }
    const steps = range === 'half' ? recentSteps(recent, measure.key) : saved ? savedSteps(saved.answer, measure.key) : [];
    drawn = plot(steps, {...window, top: measure.top?.(host)});
    caption.textContent = range === 'custom' ? dateTime(window.from) + ' to ' + dateTime(window.to) : RANGES.find(item => item.id === range).title;
    line.setAttribute('d', drawn?.line || '');
    band.setAttribute('d', range === 'half' ? '' : drawn?.band || '');
    const scale = drawn?.scale ?? scaleTop(measure.top?.(host), 0);
    levels.replaceChildren(...[scale, scale / 2, 0].map(level => el('span', '', measure.level(level))));
    times.replaceChildren(...timeLabels(window.from, window.to));
    if (!drawn && message.hidden) say('No readings in this range.');
    paintPointer();
  }
  function paintPointer() {
    cursor.hidden = dot.hidden = pointer == null || !drawn;
    if (!drawn) { readout.textContent = ' '; box.setAttribute('aria-label', measure.label + ': no graph'); return; }
    const far = measure.extreme === 'low' ? ['lowest', drawn.low] : ['peak', drawn.high];
    const summary = 'Average ' + measure.format(drawn.average) + ' · ' + far[0] + ' ' + measure.format(far[1]);
    box.setAttribute('aria-label', measure.label + ', ' + caption.textContent + ': ' + summary + '. Left and right arrows read the graph.');
    if (pointer == null) { readout.textContent = summary; return; }
    const mark = drawn.marks[pointer];
    cursor.style.left = dot.style.left = mark.x + '%';
    dot.style.top = mark.y + '%';
    const spread = mark.low !== mark.high ? ' (' + measure.format(mark.low) + ' to ' + measure.format(mark.high) + ')' : '';
    readout.textContent = (range === 'half' ? clock.format(new Date(mark.at * 1000)) : dateTime(mark.at)) + ' · ' + measure.format(mark.avg) + spread;
  }
  const follow = event => {
    if (!drawn) return;
    const frame = area.getBoundingClientRect();
    const x = (event.clientX - frame.left) / frame.width * 100;
    pointer = drawn.marks.reduce((best, mark, index) => Math.abs(mark.x - x) < Math.abs(drawn.marks[best].x - x) ? index : best, 0);
    paintPointer();
  };
  area.addEventListener('pointerdown', follow);
  area.addEventListener('pointermove', follow);
  for (const name of ['pointerleave', 'pointercancel']) area.addEventListener(name, () => { pointer = null; paintPointer(); });
  box.addEventListener('blur', () => { pointer = null; paintPointer(); });
  box.addEventListener('keydown', event => {
    const move = {ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity}[event.key];
    if (!move || !drawn) return;
    event.preventDefault();
    const last = drawn.marks.length - 1;
    pointer = Math.min(last, Math.max(0, (pointer ?? (move < 0 ? last + 1 : -1)) + move));
    paintPointer();
    readout.setAttribute('aria-live', 'polite');
  });

  return {root,
    open(next) { measure = next; pointer = null;
      const [own, other] = next.activity ? ['six', 'half'] : ['half', 'six'];
      if (range === other) range = own;
      if (picked === other) picked = own;
      root.hidden = false; void load(); },
    close() { measure = null; ticket++; root.hidden = true; },
    update(snapshot, at) {
      host = snapshot?.resources?.host || {};
      recent = snapshot?.resources?.host_history || null;
      worked = snapshot?.resources?.broker_activity || null;
      now = at;
      if (!measure) return;
      // A finger on the graph keeps it still; the next refresh catches up.
      if (pointer != null || activity.reading()) return;
      if (range === 'day') void load(); else if (range === 'half' || range === 'six') { say(''); paint(); } else if (!measure.activity) value.textContent = measure.format(measure.read(host));
    }};
}
