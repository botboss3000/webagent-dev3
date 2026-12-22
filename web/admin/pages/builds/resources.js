'use strict';
// The build host's resource cards: the broker's own busy and idle time over 24 hours (broker-activity.js), CPU,
// memory and disk figures, each with a line of its last 30 minutes, and the scheduler mode and host reserve without one. The history comes with the list answer
// (`resources.host_history`: one reading per step for each measure, oldest first, ending at `until`);
// without it the cards show the figures alone. A card with a graph opens a larger one for longer ranges
// (resource-history.js).
import {historyPanel} from './resource-history.js';
import {activityCard} from './broker-activity.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

export const WINDOW_SECONDS = 1800;
const gib = bytes => Number.isFinite(bytes) ? (bytes / 1024 ** 3).toFixed(1) + ' GiB' : '—';
// A scale mark: whole numbers read best beside a grid line.
const gibLevel = bytes => Math.round(bytes / 1024 ** 3) + ' GiB';
const percentLevel = value => Math.round(value) + '%';
const percent = value => Number.isFinite(value) ? Math.round(value * 10) / 10 + '%' : '—';
const pressureTone = value => !Number.isFinite(value) ? '' : value >= 80 ? 'danger' : value >= 40 ? 'warning' : 'success';
// The Docker guard starts deleting at 80% disk use.
const diskTone = value => !Number.isFinite(value) ? '' : value >= 90 ? 'danger' : value >= 80 ? 'warning' : 'success';

// The graphed measures: where the figure and its history live, how it reads, the top of its scale and
// which end of its range matters (the highest load, the least free memory).
export const MEASURES = [
  // A busy processor is what a build is for, so CPU use has no warning colour.
  {key: 'cpu', label: 'CPU use', read: host => host.cpu_percent, format: percent, level: percentLevel, tone: () => '', extreme: 'peak', top: () => 100},
  {key: 'available', label: 'Available RAM', read: host => host.available, format: gib, level: gibLevel, tone: () => '', extreme: 'low', top: host => host.total},
  {key: 'memory', label: 'Memory pressure', read: host => host.pressure?.memory, format: percent, level: percentLevel, tone: pressureTone, extreme: 'peak'},
  {key: 'disk', label: 'Disk used', read: host => host.disk_percent, format: percent, level: percentLevel, tone: diskTone, extreme: 'peak', top: () => 100},
];

// The broker's own time; it reads job records instead of samples and has its own card and view.
export const ACTIVITY = {key: 'broker', label: 'Broker', activity: true};

// One measure's readings within the window, as {ago (seconds), value}; a missing reading keeps its place as null.
export function readings(history, key, now) {
  const values = Array.isArray(history?.[key]) ? history[key] : [];
  const step = Number(history?.step_seconds);
  if (!(step > 0) || !Number.isFinite(history?.until)) return [];
  return values.map((value, index) => ({ago: Math.max(0, now - (history.until - (values.length - 1 - index) * step)),
    value: Number.isFinite(value) ? value : null})).filter(point => point.ago <= WINDOW_SECONDS);
}

// The line for those readings in a 100 by 100 box: x is time (now at the right), y is the value. A gap in the
// readings breaks the line. Pressure has no natural top in daily use, so its scale starts at 20% and grows.
export function graph(points, top) {
  const known = points.filter(point => point.value != null);
  if (known.length < 2) return null;
  const values = known.map(point => point.value);
  const high = Math.max(...values), low = Math.min(...values);
  const scale = Number.isFinite(top) && top > 0 ? Math.max(top, high) : Math.max(20, high * 1.1);
  const place = point => ({...point, x: 100 - point.ago / WINDOW_SECONDS * 100, y: 100 - point.value / scale * 100});
  let path = '', pen = 'M';
  for (const point of points) {
    if (point.value == null) { pen = 'M'; continue; }
    const at = place(point);
    path += pen + at.x.toFixed(2) + ' ' + at.y.toFixed(2);
    pen = 'L';
  }
  return {path, high, low, marks: known.map(place)};
}

const minutesAgo = seconds => seconds < 45 ? 'now' : Math.round(seconds / 60) + ' min ago';
const SVG = 'http://www.w3.org/2000/svg';
const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};

// One card; its nodes stay in place across polls, so a finger on the graph is never interrupted.
function card(label, tag = 'div') {
  const root = el(tag, 'bq-res');
  const value = el('span', 'bq-res-value');
  root.append(el('span', 'bq-res-label', label), value);
  return {root, value, set(text, tone) { value.textContent = text; if (tone) root.dataset.tone = tone; else delete root.dataset.tone; }};
}

// A graph card is a button: it opens the larger graph, or closes it when it is this card's.
function graphCard(measure, press) {
  const parts = card(measure.label, 'button');
  parts.root.type = 'button';
  parts.root.classList.add('bq-res-open');
  parts.root.dataset.measure = measure.key;
  parts.root.setAttribute('aria-expanded', 'false');
  parts.root.setAttribute('aria-controls', 'bq-history');
  parts.root.addEventListener('click', event => { requestTouchVibration(event); press(measure); });
  const box = el('span', 'bq-graph');
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 100 100');
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('aria-hidden', 'true');
  const base = document.createElementNS(SVG, 'path');
  base.setAttribute('class', 'bq-graph-base');
  base.setAttribute('d', 'M0 100L100 100');
  const line = document.createElementNS(SVG, 'path');
  line.setAttribute('class', 'bq-graph-line');
  svg.append(base, line);
  const at = el('span', 'bq-graph-at');
  const dot = el('span', 'bq-graph-dot');
  box.append(svg, at, dot);
  const note = el('span', 'bq-graph-note');
  parts.root.append(box, note);
  let drawn = null, pointer = null;
  function paint() {
    box.hidden = note.hidden = !drawn;
    if (!drawn) return;
    const last = drawn.marks[drawn.marks.length - 1];
    // Under a finger or pointer: the nearest reading. Otherwise the newest one and the range's telling end.
    const mark = pointer == null ? last : drawn.marks.reduce((best, item) => Math.abs(item.x - pointer) < Math.abs(best.x - pointer) ? item : best, last);
    at.hidden = pointer == null;
    at.style.left = dot.style.left = mark.x + '%';
    dot.style.top = mark.y + '%';
    const extreme = measure.extreme + ' ' + measure.format(measure.extreme === 'low' ? drawn.low : drawn.high);
    // The range is left out where the card is too narrow for it (.bq-graph-span).
    note.replaceChildren(...(pointer == null ? [el('span', 'bq-graph-span', '30 min · '), extreme] : [minutesAgo(mark.ago) + ' · ' + measure.format(mark.value)]));
    parts.root.setAttribute('aria-label', measure.label + ' ' + parts.value.textContent + ', ' + extreme + ' in the last 30 minutes. Graph');
  }
  const follow = event => {
    const area = box.getBoundingClientRect();
    pointer = area.width ? Math.min(100, Math.max(0, (event.clientX - area.left) / area.width * 100)) : null;
    paint();
  };
  const leave = () => { pointer = null; paint(); };
  box.addEventListener('pointerdown', follow);
  box.addEventListener('pointermove', follow);
  for (const name of ['pointerleave', 'pointercancel']) box.addEventListener(name, leave);
  return {root: parts.root, measure, update(host, history, now) {
    const value = measure.read(host);
    parts.set(measure.format(value), measure.tone(value));
    drawn = graph(readings(history, measure.key, now), measure.top?.(host));
    if (drawn) line.setAttribute('d', drawn.path);
    paint();
  }};
}

// The section and its update(snapshot).
export function resourceCards() {
  const root = el('section', 'bq-resources');
  root.setAttribute('aria-label', 'Build host resources');
  const grid = el('div', 'bq-res-grid');
  let open = null;
  const panel = historyPanel({onClose: () => {
    const from = graphs.find(item => item.measure === open)?.root;
    show(null);
    from?.focus({preventScroll: true});
  }});
  const press = pressed => show(pressed === open ? null : pressed);
  const activity = activityCard(ACTIVITY, press);
  const graphs = [activity, ...MEASURES.map(measure => graphCard(measure, press))];
  // One larger graph at a time, under the cards; opening it low on the screen brings it into view.
  function show(measure) {
    open = measure;
    for (const item of graphs) item.root.setAttribute('aria-expanded', String(item.measure === open));
    if (!open) { panel.close(); return; }
    panel.open(open);
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    panel.root.scrollIntoView({block: 'nearest', behavior: still ? 'auto' : 'smooth'});
  }
  const side = el('div', 'bq-res-side');
  const mode = card('Scheduler'), reserve = card('Host reserve');
  side.append(mode.root, reserve.root);
  grid.append(...graphs.map(item => item.root), side);
  root.append(grid, panel.root);
  function update(snapshot) {
    const resources = snapshot?.resources || {}, host = resources.host || {};
    const now = Number.isFinite(snapshot?.now) ? snapshot.now : Date.now() / 1000;
    activity.update(host, resources, now);
    for (const item of graphs.slice(1)) item.update(host, resources.host_history, now);
    panel.update(snapshot, now);
    mode.set(snapshot?.scheduler?.mode || 'unavailable');
    reserve.set(gib(resources.reserve));
  }
  return {root, update};
}
