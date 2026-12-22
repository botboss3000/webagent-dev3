'use strict';
// What the build broker did over a stretch of time: building, only running checks, or idle, and how many builds
// ran one after another without a break. The broker sends the start and end of its jobs, taken from its own job
// records (`resources.broker_activity` for the last 24 hours, `activity` in a `resource_history` answer):
// {since, lanes: {full: [[start, end], …], ui: […], plugins: […], broker: […], checks: […]}}, epoch seconds, end null
// while the job runs and `since` the oldest record. The pure parts are first; activityCard() and activityView() draw them.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {LANES} from './lanes.js';

// The card's own stretch: long enough to see the breaks, short enough for a build to be a bar and not a hairline.
export const CARD_SECONDS = 6 * 3600;
// Builds this close together count as back to back: the broker needs a moment to clean up and start the next one.
export const BREAK_SECONDS = 120;
export const KINDS = {building: 'Building', checking: 'Checks only', idle: 'Idle'};

// Overlapping spans joined into one, clipped to the range; `gap` also joins those with a break that short.
function joined(spans, from, to, gap = 0) {
  const out = [];
  for (const [start, end] of (spans || []).map(([start, end]) => [Math.max(from, start), Math.min(to, end ?? to)])
    .filter(([start, end]) => end > start).sort((a, b) => a[0] - b[0])) {
    const last = out[out.length - 1];
    if (last && start - gap <= last[1]) last[1] = Math.max(last[1], end); else out.push([start, end]);
  }
  return out;
}

// The builds as rows without a break: [{from, to, count}]. A build that began before the range counts too.
export function streaks(builds, from, to) {
  const rows = [];
  for (const [start, end] of (builds || []).map(([start, end]) => [start, Math.min(to, end ?? to)]).filter(([start, end]) => end > from && start < to).sort((a, b) => a[0] - b[0])) {
    const last = rows[rows.length - 1];
    if (last && start - last.to <= BREAK_SECONDS) { last.to = Math.max(last.to, end); last.count++; } else rows.push({from: start, to: end, count: 1});
  }
  return rows;
}

// The whole reading of a range, or null when nothing is known about it. `segments` cover it from the oldest record on.
export function readActivity(source, from, to) {
  if (!source?.lanes) return null;
  const spans = id => (Array.isArray(source.lanes[id]) ? source.lanes[id] : []);
  const all = LANES.filter(lane => lane.id !== 'checks').flatMap(lane => spans(lane.id));
  const start = Math.max(from, Number.isFinite(source.since) ? source.since : from);
  if (start >= to) return null;
  const builds = joined(all, start, to), checks = joined(spans('checks'), start, to);
  const edges = [...new Set([start, to, ...builds.flat(), ...checks.flat()])].sort((a, b) => a - b);
  const inside = (spans, at) => spans.some(([a, b]) => at >= a && at < b);
  const segments = [], total = {building: 0, checking: 0, idle: 0};
  for (let i = 0; i + 1 < edges.length; i++) {
    const kind = inside(builds, edges[i]) ? 'building' : inside(checks, edges[i]) ? 'checking' : 'idle';
    total[kind] += edges[i + 1] - edges[i];
    const last = segments[segments.length - 1];
    if (last?.kind === kind) last.to = edges[i + 1]; else segments.push({kind, from: edges[i], to: edges[i + 1]});
  }
  // Production releases run beside the queue, so they do not count as builds in a row.
  const rows = streaks(LANES.filter(lane => !['checks', 'production'].includes(lane.id)).flatMap(lane => spans(lane.id)), start, to), latest = segments[segments.length - 1];
  const idle = segments.filter(part => part.kind === 'idle').map(part => part.to - part.from);
  // A row for each lane that worked in the range, in the page's lane order; back-to-back builds draw as one bar.
  const lanes = LANES.map(({id, name}) => {
    const parts = joined(spans(id), start, to);
    return {id, name, bars: joined(spans(id), start, to, BREAK_SECONDS), parts, seconds: parts.reduce((sum, [a, b]) => sum + b - a, 0)};
  }).filter(lane => lane.parts.length);
  return {from: start, to, segments, lanes, ...total, known: to - start, builds: rows.reduce((sum, row) => sum + row.count, 0),
    now: latest.kind, nowSeconds: latest.to - latest.from,
    // The current row only counts while a build runs or the break since the last one is still short.
    streak: rows.length && to - rows[rows.length - 1].to <= BREAK_SECONDS ? rows[rows.length - 1] : null,
    longest: rows.reduce((best, row) => (!best || row.count > best.count || (row.count === best.count && row.to - row.from > best.to - best.from) ? row : best), null),
    longestIdle: idle.length ? Math.max(...idle) : 0};
}

export function length(seconds) {
  const value = Math.max(0, Math.round(seconds / 60));
  return value < 1 ? 'under 1 min' : value < 60 ? value + ' min' : Math.floor(value / 60) + ' h' + (value % 60 ? ' ' + value % 60 + ' min' : '');
}
// Whole percents that add up to 100.
export function shares(reading) {
  const kinds = Object.keys(KINDS), exact = kinds.map(kind => reading[kind] / reading.known * 100), out = exact.map(Math.floor);
  let left = 100 - out.reduce((sum, value) => sum + value, 0);
  for (const index of exact.map((value, i) => [value - out[i], i]).sort((a, b) => b[0] - a[0]).map(row => row[1])) if (left-- > 0) out[index]++;
  return Object.fromEntries(kinds.map((kind, index) => [kind, out[index]]));
}
const row = count => count + ' in a row';
// What the broker is doing now: the card's words and the smaller ones beside them.
export function nowWords(reading) {
  if (reading.now === 'building') return ['Building', reading.streak?.count > 1 ? row(reading.streak.count) : ''];
  return reading.now === 'checking' ? ['Running checks', ''] : ['Idle', length(reading.nowSeconds)];
}

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const SVG = 'http://www.w3.org/2000/svg';
// The rows of a range, one a lane: green where a build ran, yellow in the Checks row. `named` adds each lane's name and time.
function rows(named) {
  const root = el('span', 'ba-rows' + (named ? ' is-named' : ''));
  let shown = '';
  return {root, draw(reading, from, to) {
    const x = at => (at - from) / (to - from) * 100, part = (a, b) => 'M' + x(a).toFixed(2) + ' 0H' + Math.min(100, Math.max(x(b), x(a) + .5)).toFixed(2) + 'V10H' + x(a).toFixed(2) + 'Z';
    const lanes = reading.lanes, key = lanes.map(lane => lane.id).join();
    if (key !== shown) {
      shown = key;
      root.replaceChildren(...lanes.map(lane => {
        const row = el('span', 'ba-row'), track = el('span', 'ba-track'), svg = document.createElementNS(SVG, 'svg');
        row.dataset.lane = lane.id;
        svg.setAttribute('viewBox', '0 0 100 10');
        svg.setAttribute('preserveAspectRatio', 'none');
        svg.setAttribute('aria-hidden', 'true');
        for (const name of ['ba-unknown', 'ba-bar']) { const path = document.createElementNS(SVG, 'path'); path.setAttribute('class', name); svg.append(path); }
        track.append(svg);
        row.append(...(named ? [el('span', 'ba-name', lane.name), el('span', 'ba-time'), track] : [track]));
        return row;
      }));
    }
    lanes.forEach((lane, index) => {
      const row = root.children[index], [unknown, bar] = row.querySelectorAll('path');
      unknown.setAttribute('d', reading.from > from ? part(from, reading.from) : '');
      bar.setAttribute('d', lane.bars.map(([a, b]) => part(a, b)).join(''));
      if (named) row.querySelector('.ba-time').textContent = length(lane.seconds);
    });
  }};
}

// The card on the resource row, the size of the others: what the broker does now, and its last six hours.
export function activityCard(measure, press) {
  const root = el('button', 'bq-res bq-res-open ba-card');
  root.type = 'button';
  root.dataset.measure = measure.key;
  root.setAttribute('aria-expanded', 'false');
  root.setAttribute('aria-controls', 'bq-history');
  root.addEventListener('click', event => { requestTouchVibration(event); press(measure); });
  const value = el('span', 'bq-res-value'), word = el('span'), aside = el('span', 'ba-aside'), line = rows(false), note = el('span', 'bq-graph-note');
  value.append(word, ' ', aside);
  root.append(el('span', 'bq-res-label', measure.label), value, line.root, note);
  root.hidden = true;
  return {root, measure, update(host, resources, now) {
    const reading = readActivity(resources?.broker_activity, now - CARD_SECONDS, now);
    // An older broker sends nothing: no card.
    root.hidden = !reading;
    if (!reading) return;
    const share = shares(reading), [state, extra] = nowWords(reading);
    word.textContent = state;
    aside.textContent = extra;
    // A narrow card has room for the count alone (.ba-aside).
    aside.dataset.short = state === 'Building' && extra ? '×' + reading.streak.count : extra;
    line.draw(reading, now - CARD_SECONDS, now);
    note.replaceChildren('6 h · idle ' + share.idle + '%');
    root.setAttribute('aria-label', 'Broker: ' + value.textContent.trim() + '. Last 6 hours: building ' + share.building + '%, checks only ' + share.checking
      + '%, idle ' + share.idle + '%, ' + reading.builds + (reading.builds === 1 ? ' build' : ' builds') + '. Details');
  }};
}

// The larger view for a chosen range: the rows with times, what stands under the finger, and the figures.
export function activityView({clock, times}) {
  const root = el('div', 'ba-view');
  const readout = el('p', 'ba-readout');
  const box = el('div', 'ba-plot');
  box.tabIndex = 0;
  box.setAttribute('role', 'img');
  const line = rows(true), at = el('span', 'bq-graph-at'), marks = el('div', 'bq-plot-times'), area = el('div', 'ba-area');
  area.append(at);
  box.append(line.root, area, marks);
  const facts = el('dl', 'ba-facts');
  root.append(readout, box, facts);
  let reading = null, range = null, picked = null;
  const share = seconds => Math.round(seconds / reading.known * 100) + '%';
  // Which lanes worked in one part of the range.
  const words = part => (part.kind === 'idle' ? KINDS.idle : reading.lanes.filter(lane => lane.parts.some(([a, b]) => a < part.to && b > part.from)).map(lane => lane.name).join(', ').replace(/, ([^,]*)$/, ' and $1'));
  function point() {
    at.hidden = picked == null;
    const summary = 'Busy ' + share(reading.building + reading.checking) + ' of the time';
    box.setAttribute('aria-label', 'Broker, ' + summary + '. Left and right arrows read the rows.');
    if (picked == null) { readout.textContent = summary; return; }
    const part = reading.segments[picked];
    at.style.left = ((part.from + part.to) / 2 - range.from) / (range.to - range.from) * 100 + '%';
    readout.textContent = clock(part.from) + ' to ' + clock(part.to) + ' · ' + words(part) + ', ' + length(part.to - part.from);
  }
  const follow = event => {
    if (!reading) return;
    const frame = area.getBoundingClientRect(), time = range.from + (event.clientX - frame.left) / frame.width * (range.to - range.from);
    const found = reading.segments.findIndex(part => time < part.to);
    picked = time < reading.from ? 0 : found < 0 ? reading.segments.length - 1 : found;
    point();
  };
  const leave = () => { picked = null; if (reading) point(); };
  area.addEventListener('pointerdown', follow);
  area.addEventListener('pointermove', follow);
  for (const name of ['pointerleave', 'pointercancel']) area.addEventListener(name, leave);
  box.addEventListener('blur', leave);
  box.addEventListener('keydown', event => {
    const move = {ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity}[event.key];
    if (!move || !reading) return;
    event.preventDefault();
    const last = reading.segments.length - 1;
    picked = Math.min(last, Math.max(0, (picked ?? (move < 0 ? last + 1 : -1)) + move));
    readout.setAttribute('aria-live', 'polite');
    point();
  });
  return {root, reading: () => picked != null, clear() { picked = null; },
    // Draws a range; false when nothing is known about it.
    draw(source, from, to) {
      reading = readActivity(source, from, to);
      root.hidden = !reading;
      if (!reading) return false;
      range = {from, to};
      picked = picked != null && picked < reading.segments.length ? picked : null;
      line.draw(reading, from, to);
      marks.replaceChildren(...times(from, to));
      const nonstop = item => (item ? row(item.count) + ', ' + length(item.to - item.from) : 'none');
      facts.replaceChildren(...[['Building', length(reading.building) + ', ' + shares(reading).building + '%'], ['Checks only', length(reading.checking) + ', ' + shares(reading).checking + '%'], ['Idle', length(reading.idle) + ', ' + shares(reading).idle + '%'], ['Longest idle', reading.longestIdle ? length(reading.longestIdle) : 'none'],
        ['Builds', String(reading.builds)], ['Nonstop now', nonstop(reading.streak)], ['Longest nonstop', nonstop(reading.longest)]]
        .filter(([name]) => name !== 'Nonstop now' || Math.abs(Date.now() / 1000 - to) < 3600).map(([name, value]) => {
          const item = el('div');
          item.append(el('dt', '', name), el('dd', '', value));
          return item;
        }));
      point();
      return true;
    }};
}
