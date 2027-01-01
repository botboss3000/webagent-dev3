'use strict';
// The parts of a build card: the color strip that fills as the build goes (lane chips use the same one), the stages as
// tabs with one large time, the silence ruler, and a waiting build's place in line on a clock. What they say comes from
// card-stages.js; builds.js puts the card together.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {carouselHost, makeCarousel} from '../../../components/carousel/carousel.js';
import {STUCK_SECONDS} from './card-detail.js';
import {ICONS} from './release-state.js';
import {short, whole, usual, middle, worrySeconds, RULER_SECONDS} from './card-stages.js';

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
const format = new Intl.DateTimeFormat(undefined, {hour: 'numeric', minute: '2-digit'});
// A clock time without AM or PM; the date when it is another day.
export function clock(at) {
  const date = new Date(at * 1000);
  // The browser inside the app has no formatToParts.
  const text = format.formatToParts
    ? format.formatToParts(date).filter(part => part.type !== 'dayPeriod').map(part => part.value).join('').trim()
    : format.format(date).replace(/\s*[ap]m$/i, '');
  return Math.abs(Date.now() / 1000 - at) < 64800 ? text : date.toLocaleDateString(undefined, {month: 'short', day: 'numeric'}) + ' ' + text;
}

// A strip that fills from the left. Its content is there twice, so the words stay readable on both sides of the edge;
// the copy is hidden from screen readers. `write(face)` puts the content in one face, and fill(percent) moves the edge.
export function filled(tag, className, write) {
  const face = el(tag, className), copy = el(tag, className + ' is-fill');
  copy.setAttribute('aria-hidden', 'true');
  const faces = [face, copy];
  faces.forEach(write);
  return {faces, fill(percent) { copy.style.clipPath = 'inset(0 ' + (100 - Math.min(100, Math.max(0, percent))).toFixed(2) + '% 0 0)'; },
    each(selector, set) { for (const node of faces) for (const part of node.querySelectorAll(selector)) set(part); }};
}

// The symbol of a strip's tone (release-state.js ICONS), so its color is not the only sign. All flash in step, and a redraw
// does not restart them.
const FLASH_MS = 1200;
export function toneIcon(flash) {
  const node = el('span', 'tone-icon' + (flash ? ' is-live' : ''));
  node.setAttribute('aria-hidden', 'true');
  if (flash) node.style.animationDelay = -Math.round(performance.now() % FLASH_MS) + 'ms';
  return node;
}

// Where a task stands, as the brackets after its ID: "(on track)". Its times are in the card.
const inBrackets = word => '(' + (word === 'Expires in' ? 'waits for its audit' : word.replace(/ (in|for|after)$/, '').toLowerCase()) + ')';
// The card's strip. `read()` gives stripOf() for now; draw() follows it. The card of a task says its ID (`task`) and where it
// stands; any other card says its state and the time. A symbol says the tone too; it flashes while something is at work.
export function cardStrip(read, task = '', flash = false) {
  const root = el('div', 'bc-strip'), first = read();
  const strip = filled('div', 'bc-face', face => {
    face.append(toneIcon(flash));
    if (task) {
      const title = el('span', 'bc-title');
      title.append(el('strong', '', task), ' ', el('span', 'bc-word'));
      face.append(title);
      return;
    }
    face.append(el('strong', 'bc-word'), el('span', 'bc-time'));
    if (first.box) face.append(el('span', 'bc-finish', first.box));
  });
  root.append(...strip.faces);
  const draw = () => {
    const now = read();
    root.dataset.tone = now.tone;
    root.classList.toggle('is-full', now.percent > 93);
    strip.each('.tone-icon', node => { node.textContent = ICONS[now.tone] || ''; });
    strip.each('.bc-word', node => { node.textContent = task ? inBrackets(now.word) : now.word; });
    strip.each('.bc-time', node => { node.textContent = whole(now.seconds); });
    strip.fill(now.percent);
  };
  draw();
  return {root, draw};
}

// A row of tabs, each with a bar that fills as its part goes. `items`: {name, state, progress (percent), weight (how wide
// it grows)}; `picked` is the open one. Left and right arrows move along it; fill(index, percent) moves a bar on.
function tabs(items, picked, label, onPick) {
  const root = el('div', 'bc-tabs');
  root.setAttribute('role', 'group');
  root.setAttribute('aria-label', label);
  items.forEach((item, index) => {
    const node = el('button', 'bc-tab');
    node.type = 'button';
    node.dataset.tab = index;
    node.dataset.state = item.state;
    node.setAttribute('aria-pressed', String(index === picked));
    node.style.flexGrow = String(item.weight || 1);
    const bar = el('i', 'bc-bar'), part = el('i');
    part.style.width = item.progress + '%';
    bar.append(part);
    node.append(bar, el('span', '', item.name));
    node.addEventListener('click', event => { requestTouchVibration(event); onPick(index); });
    root.append(node);
  });
  root.addEventListener('keydown', event => {
    const move = {ArrowLeft: -1, ArrowRight: 1}[event.key], at = Number(event.target.closest?.('.bc-tab')?.dataset.tab);
    if (!move || !Number.isInteger(at) || !root.children[at + move]) return;
    event.preventDefault();
    root.children[at + move].focus();
  });
  // A long line of builds scrolls: the open tab is the one to see.
  requestAnimationFrame(() => { const open = root.children[picked]; if (open) root.scrollLeft = open.offsetLeft + open.offsetWidth - root.clientWidth + (picked < items.length - 1 ? 40 : 0); });
  makeCarousel(root);
  return {root: carouselHost(root), strip: root, fill(index, percent) { root.children[index].querySelector('.bc-bar i').style.width = percent + '%'; }};
}
// A tinted box: one large line, a word beside it, and text below.
export function leaf(big, side) {
  const root = el('div', 'bc-leaf'), top = el('div', 'bc-row');
  const value = el('span', 'bc-big', big), text = el('p', 'bc-text');
  top.append(value, el('span', 'bc-side', side));
  root.append(top, text);
  return {root, value, text};
}

// How long the running step has been silent, against the time to worry and the time that counts as stuck.
function silence(step, quiet) {
  const root = el('div', 'bc-hush'), top = el('div', 'bc-row'), value = el('strong');
  const worry = worrySeconds(step), share = seconds => Math.min(100, seconds / RULER_SECONDS * 100) + '%';
  top.append(el('span', '', 'Since its last output'), value);
  const ruler = el('div', 'bc-ruler'), calm = el('i', 'bc-calm'), stuck = el('i', 'bc-stuck'), hand = el('i', 'bc-hand');
  calm.style.width = share(worry);
  stuck.style.left = share(STUCK_SECONDS);
  ruler.setAttribute('aria-hidden', 'true');
  ruler.append(calm, stuck, hand);
  const marks = el('div', 'bc-marks');
  if (worry < STUCK_SECONDS - 180) { const mark = el('span', '', 'worry at ' + worry / 60); mark.style.left = share(worry); if (worry < 180) { mark.style.left = ''; mark.dataset.edge = 'start'; } marks.append(mark); }
  const mark = el('span', '', 'stuck at ' + STUCK_SECONDS / 60 + ' min');
  mark.style.left = share(STUCK_SECONDS);
  marks.append(mark);
  root.append(top, ruler, marks);
  const draw = () => {
    const seconds = quiet();
    value.textContent = short(seconds);
    hand.style.left = 'max(2px, ' + share(seconds) + ')';
    root.dataset.tone = seconds > STUCK_SECONDS ? 'danger' : seconds > worry ? 'warning' : '';
  };
  draw();
  return {root, draw};
}

// The steps inside a stage as one bar in parts, wider where a step usually takes longer. A part fills as its step goes and
// opens its times below; `stuck` is the step that went silent. A stage of one step has one part and no choice.
function stepBar({parts, picked, stuck, onPick}) {
  const root = el('div', 'bc-steps');
  root.setAttribute('role', 'group');
  root.setAttribute('aria-label', 'Steps in this stage');
  const fills = parts.map((part, index) => {
    const node = el(parts.length > 1 ? 'button' : 'div', 'bc-step'), bar = el('span', 'bc-step-bar'), fill = el('i');
    if (parts.length > 1) {
      node.type = 'button';
      node.dataset.step = index;
      node.setAttribute('aria-pressed', String(index === picked));
      node.addEventListener('click', event => { requestTouchVibration(event); onPick(index); });
    }
    node.dataset.state = part.step === stuck ? 'stuck' : part.state;
    node.style.flexGrow = String(part.usual ? Math.min(4, Math.max(1, middle(part.usual) / 60)) : 1);
    bar.append(fill);
    node.append(bar, el('span', 'bc-step-name', part.name));
    root.append(node);
    return fill;
  });
  requestAnimationFrame(() => { const open = root.children[picked]; if (open) root.scrollLeft = open.offsetLeft - root.offsetLeft + open.offsetWidth - root.clientWidth + 12; });
  makeCarousel(root);
  return {root: carouselHost(root), strip: root, draw(now) { fills.forEach((fill, index) => { if (now[index]) fill.style.width = now[index].progress + '%'; }); }};
}

// The details of one step. `full` is false for a stage's only step, whose times stand above it already.
function stepDetail(full) {
  const root = el('div', 'bc-detail'), name = el('strong', 'bc-detail-name'), facts = el('dl', 'bc-facts'), line = el('p', 'bc-output');
  name.hidden = true;
  root.setAttribute('role', 'status');
  root.setAttribute('aria-live', 'off');
  root.append(name, facts, line);
  let shown = '';
  return {root, name, draw(part) {
    const tests = part.tests, came = part.state !== 'upcoming' && part.state !== 'waiting', rows = [];
    if (full) {
      rows.push(came ? [{running: 'Running for', failed: 'Failed after', done: 'Took'}[part.state] || 'Ran for', part.reused && !part.seconds ? 'reused' : part.seconds == null ? 'unknown' : short(part.seconds)] : ['State', part.state === 'waiting' ? 'Waiting for a slot' : 'Still to come']);
      rows.push(['Usually', part.usual ? usual(part.usual) : 'no history yet']);
      if (came && part.begins != null) rows.push(['Began', clock(part.begins)]);
    }
    if (came && part.where) rows.push(['Runs on', part.where]);
    if (tests) rows.push(['Tests', tests.done.toLocaleString() + (tests.total ? ' of ' + tests.total.toLocaleString() : '')]);
    if (tests?.failed) rows.push(['Failed tests', String(tests.failed)]);
    name.textContent = part.name;
    line.textContent = part.state === 'running' && part.line ? part.line : '';
    // Only changed rows are drawn again, so a selection or a screen reader is not disturbed every second.
    const keys = rows.map(row => row[0]).join('|');
    if (keys !== shown) { shown = keys; facts.replaceChildren(...rows.map(([label]) => { const item = el('div'); item.append(el('dt', '', label), el('dd')); if (label === 'Tests') item.className = 'is-wide'; return item; })); }
    rows.forEach(([, value], index) => { const node = facts.children[index].lastChild; if (node.textContent !== value) node.textContent = value; });
  }};
}

// Writes a line that is drawn every second only when its words changed: the task IDs in it have become links
// (task-links.js), which must stay in place while they are pressed. True when it wrote.
const written = new WeakMap();
function write(node, text) {
  if (written.get(node) === text) return false;
  written.set(node, text);
  node.textContent = text;
  return true;
}
const sentence = text => (text ? text[0].toUpperCase() + text.slice(1) : '');

// Where a task stands or what a release that stands aside needs, above its stages. `read()` gives {title, text} for now, and a
// {tone} where the box has its own (release-state.js).
export function asidePart(read) {
  const root = el('div', 'bc-part bc-aside'), body = leaf('', '');
  root.append(body.root);
  const draw = () => { const now = read(); if (now.tone) root.dataset.tone = now.tone; write(body.value, now.title); write(body.text, now.text); };
  draw();
  return {root, draw};
}

// The stages with the open one below. `read()` gives stagesOf() for now; `model` is cardModel(); `quiet()` the seconds
// since the last output, or null; `hold()` what a held build waits for.
export function stagePart({read, model, picked, onPick, pickedStep, onStep, quiet, hold}) {
  const {stages, at} = read();
  if (!stages.length) return null;
  const open = picked != null && stages[picked] ? picked : at, stage = stages[open], here = open === at;
  const root = el('div', 'bc-part');
  // A stage that usually takes longer is wider, within reason.
  const row = tabs(stages.map(item => ({...item, weight: item.usual ? Math.min(3, Math.max(1, middle(item.usual) / 120)) : 1})), open, 'Stages', index => onPick(index === at ? null : index));
  root.append(row.root);
  const body = leaf('', stage.state === 'upcoming' ? 'usual time' : stage.usual ? 'usually ' + usual(stage.usual) : '');
  root.append(body.root);
  // The step to read out: the chosen one, else the one at work or that failed, else the last done.
  const parts = stage.parts, main = parts.findIndex(part => part.step === model.step), one = state => parts.findLastIndex(part => part.state === state);
  const shown = parts[pickedStep] ? pickedStep : main >= 0 ? main : [one('failed'), one('running'), one('waiting'), one('done')].find(index => index >= 0) ?? 0;
  const bar = stepBar({parts, picked: shown, stuck: model.mode === 'stuck' ? model.step : null, onPick: onStep}), detail = stepDetail(parts.length > 1);
  body.root.append(bar.root, detail.root);
  // The bar's own label is enough unless it is cut short.
  requestAnimationFrame(() => { const label = bar.strip.children[shown]?.lastChild; detail.name.hidden = !label || label.scrollWidth <= label.clientWidth + 1; });
  const ruler = here && stage.moving && model.mode !== 'waiting' && quiet() != null ? silence(model.step, quiet) : null;
  if (ruler) body.root.append(ruler.root);
  const draw = () => {
    const all = read().stages, now = all[open];
    all.forEach((item, index) => row.fill(index, item.progress));
    body.value.textContent = now.state === 'upcoming' ? sentence(usual(now.usual)) || 'Not started' : now.seconds == null ? sentence(now.state === 'done' ? 'done' : 'started') : short(now.seconds);
    const lines = [];
    if (now.state === 'upcoming') lines.push(now.expected ? 'Should begin about ' + clock(now.expected) + '.' : 'Not started yet.');
    else if (now.begins != null) lines.push('Began ' + clock(now.begins) + '.');
    if (here && hold()) lines.push(hold());
    bar.draw(now.parts);
    detail.draw(now.parts[shown]);
    if (write(body.text, lines.join(' ')) && here && model.failure) {
      if (model.failure.error) body.text.append(' ', el('strong', 'bc-error', model.failure.error));
      if (model.failure.tests.length) body.text.append(' Failing: ' + model.failure.tests.slice(0, 5).join(', ') + (model.failure.tests.length > 5 ? ' and ' + (model.failure.tests.length - 5) + ' more' : '') + '.');
      if (model.failure.retried) body.text.append(' Retried after a broker fault: ' + model.failure.retried + '.');
    }
    ruler?.draw();
  };
  draw();
  return {root, draw};
}

const inMinutes = range => usual([Math.max(60, range[0]), Math.max(60, range[1])]);
// A waiting build: the builds in line as tabs, the open one's times, and the whole line on a clock. `rows` is waitLine();
// `why` says what holds it when that is more than its turn.
// `health(row)` is stripOf() for one of them.
export function queuePart({rows, nameOf, picked, onPick, why, serverNow, health}) {
  const root = el('div', 'bc-part'), last = rows.length - 1, open = picked != null && rows[picked] ? picked : last, row = rows[open];
  if (last > 0) root.append(tabs(rows.map(item => ({name: item.me ? 'This build' : nameOf(item.job), state: item.me ? 'current' : !item.now ? 'upcoming' : health(item).tone === 'danger' ? 'failed' : 'running',
    progress: item.me || item.now ? health(item).percent : 0})), open, 'Builds in line', index => onPick(index === last ? null : index)).root);
  const now = serverNow(), about = range => clock(now + middle(range));
  const big = row.me ? (why ? 'Held' : row.from && last > 0 ? 'Starts in ' + inMinutes(row.from) : 'Waiting its turn')
    : row.range ? sentence(inMinutes(row.range)) + (row.now ? ' left' : '') : row.now ? 'Building' : 'Waiting';
  const body = leaf(big, row.me ? '' : row.now ? 'building now' : open === 1 && rows[0].now ? 'goes next' : 'in line');
  body.text.textContent = row.me ? (why ? 'Waits for ' + why + '. It starts by itself.' : last > 0 ? (last === 1 ? 'One build goes' : last + ' builds go') + ' first. It starts by itself.' : 'It starts by itself.')
    : row.now ? (row.to ? 'Done about ' + about(row.to) + '.' : 'No estimate yet.') : row.from && row.to ? 'Starts about ' + about(row.from) + ', done about ' + about(row.to) + '.' : 'No estimate yet.';
  root.append(body.root);
  if (last > 0 && rows.every(item => item.to)) {
    const line = el('div', 'bc-line'), track = el('div', 'bc-track'), marks = el('div', 'bc-marks'), end = middle(rows[last].to);
    let before = -1;
    rows.forEach((item, index) => {
      const part = el('i'), at = middle(item.to) / end * 100;
      part.style.flexGrow = String(Math.max(1, middle(item.to) - middle(item.from)));
      if (item.me) part.dataset.me = '';
      if (index === open) part.dataset.on = '';
      track.append(part);
      // Close times would run into each other: the later one wins, and the last always shows.
      if (index !== last && (at - before < 17 || at > 84)) return;
      const mark = el('span', '', about(item.to));
      mark.style.left = at + '%';
      if (index === last) mark.dataset.edge = 'end';
      marks.append(mark);
      before = at;
    });
    if (middle(rows[0].to) / end > .24) { const mark = el('span', '', 'now'); mark.dataset.edge = 'start'; marks.prepend(mark); }
    line.setAttribute('aria-hidden', 'true');
    line.append(track, marks);
    body.root.append(line);
  }
  return {root, draw() {}};
}

// Every clock time in order: joined the queue, each stage, and the end.
export function timeList({job, read}) {
  const root = el('ul', 'bc-log');
  const line = (at, name, side) => {
    const row = el('li');
    row.append(el('time', '', at == null ? '' : clock(at)), el('span', '', name), el('span', 'bc-side', side));
    root.append(row);
    return row.lastChild;
  };
  if (Number.isFinite(job.created_at)) line(job.created_at, 'Joined the queue', Number.isFinite(job.started_at) ? 'waited ' + short(job.started_at - job.created_at) : '');
  const sides = read().stages.map(stage => line(stage.begins ?? stage.expected ?? null, stage.name, ''));
  if (Number.isFinite(job.finished_at)) line(job.finished_at, job.status === 'completed' ? 'Finished' : 'Ended', '');
  const draw = () => read().stages.forEach((stage, index) => {
    if (sides[index]) sides[index].textContent = stage.state === 'upcoming' ? (stage.usual ? 'usually ' + usual(stage.usual) : '') : stage.seconds == null ? '' : short(stage.seconds);
  });
  draw();
  return {root, draw};
}
