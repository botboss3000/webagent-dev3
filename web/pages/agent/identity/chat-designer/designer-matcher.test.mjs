// The settings matcher's scoring test (docs/designer-agent.md "The settings matcher", design decision 15): every
// matcher-samples.<element>.json beside this file is run against that element's real option list, built the way the
// page builds it from the shipped config. Pass: at most floor(n / 40) wrong applied changes per element listed in
// MATCHER_ELEMENTS. Chips and hand-overs are never wrong; they are counted. matcher-tuning.json is scored the same
// way but reported only (it is what the rules were tuned on). Plus fixed cases: whole-request refusal, units,
// inherited values, and the dark/light order of the colour names.
//
// A sample: {"request": "...", "expect": E}. E is "hand over", {"apply": {"option": "o19", "value": 12}} (or
// "direction": "up"/"down" instead of a value, "layer" optional) or {"chips": ["o19", ...]} or {"chips_include": [...]} (the chips must contain
// one of them; applying any change is then wrong). Option ids are the visible list's (labels.json), mapped to real
// keys by matcher-sample-keys.json. Flat forms {"kind": "apply", "option": …}, {"kind": "chips", "contains": …} and
// {"kind": "hand over"} are read too.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {fileURLToPath} from 'node:url';
import {partOptions, titleOf} from './designer-model.js';
import {getAt} from '../../../../components/appearance-rows/appearance-model.js';
import {matchRequest, MATCHER_ELEMENTS, COLOUR_NAMES} from './designer-matcher.js';

const HERE = fileURLToPath(new URL('.', import.meta.url));
const ROOT = new URL('../../../../../', import.meta.url);
const read = path => JSON.parse(fs.readFileSync(new URL(path, ROOT), 'utf8'));

// The inherited look, from the shipped chat files, the way the server resolves the layers. The page check's candidate
// has no config/, so a copy sits beside this test (matcher-inherited.json); when the shipped files are present the
// copy must equal them, so it cannot drift unnoticed.
const LAYERS = ['common', 'desktop', 'mobile', 'widget'];
const COPY = JSON.parse(fs.readFileSync(HERE + 'matcher-inherited.json', 'utf8'));
let components = COPY.components;
let EXTRAS = COPY.looks;
if (fs.existsSync(new URL('config/web/chat/', ROOT))) {
  const shipped = {};
  for (const file of fs.readdirSync(new URL('config/web/chat/', ROOT)).sort()) {
    const doc = read('config/web/chat/' + file);
    if (!doc.components) continue;
    for (const [component, keys] of Object.entries(doc.components)) {
      shipped[component] = {};
      for (const layer of LAYERS) if (doc[layer]) shipped[component][layer] = Object.fromEntries(keys.filter(key => key in doc[layer]).map(key => [key, doc[layer][key]]));
    }
  }
  const looks = read('config/web/looks.json').looks.map(look => look.patch);
  assert.deepEqual(shipped, components, 'matcher-inherited.json is out of date with config/web/chat');
  assert.deepEqual(looks, EXTRAS, 'matcher-inherited.json is out of date with config/web/looks.json');
  components = shipped; EXTRAS = looks;
}
const INHERITED = {components, styles: {}};
const SUBS = {'header-control': 'session-title', 'composer-control': 'send'};
const LAYOUT = new Set(['composer', 'header']);
const KEYS = JSON.parse(fs.readFileSync(HERE + 'matcher-sample-keys.json', 'utf8')).elements;

/** The element's option groups as the page builds them, and its visible id → real option map. */
function element(part) {
  const groups = partOptions(part, INHERITED, SUBS[part] || '', EXTRAS)
    .map(group => ({...group, options: group.options.filter(option => !option.elsewhere && !(LAYOUT.has(part) && option.spec.kind === 'slots'))}))
    .filter(group => group.options.length);
  const keys = KEYS.find(item => item.id === part)?.options || {};
  const byReal = new Map(Object.entries(keys).map(([id, key]) => [key.component + '|' + key.path, id]));
  const now = option => getAt(components[option.component]?.common || {}, option.path);
  return {groups, keys, visibleId: option => byReal.get(option.component + '|' + option.path.join('.')), now};
}

/** An expectation in one shape: {kind: apply|chips|hand_over, option, options, value, direction, layer}. */
function expectation(raw) {
  if (typeof raw === 'string') return /hand|model|designer/i.test(raw) ? {kind: 'hand_over'} : null;
  if (!raw || typeof raw !== 'object') return null;
  const applied = [raw.apply || raw.change].flat().filter(Boolean);
  // Two or more expected changes are a whole request the matcher must hand over: a sure answer is wrong.
  if (applied.length > 1) return {kind: 'hand_over'};
  // An expected change must say what it changes to (a value or a direction), or no answer could be judged.
  if (applied.length) return applied[0].value === undefined && !applied[0].direction ? null : {kind: 'apply', ...applied[0]};
  const chips = raw.chips ?? raw.chips_include;
  if (chips) return {kind: 'chips', options: [chips].flat()};
  if (raw.hand_over || raw.handover) return {kind: 'hand_over'};
  const kind = String(raw.kind || raw.type || raw.outcome || '').toLowerCase();
  if (/apply|change|exact|sure/.test(kind)) return {kind: 'apply', ...raw};
  if (/chip|unsure/.test(kind)) return {kind: 'chips', options: [raw.contains ?? raw.options ?? raw.option ?? []].flat()};
  if (/hand|model/.test(kind)) return {kind: 'hand_over'};
  return null;
}
const optionOf = item => item.option ?? item.id ?? item.option_id;

const hexOf = value => (typeof value === 'string' ? (/^#/.test(value) ? value : COLOUR_NAMES[value.toLowerCase()]) : value?.light);
function rgb(hex) {
  let text = String(hex).replace('#', '');
  if (text.length === 3) text = [...text].map(c => c + c).join('');
  return [0, 2, 4].map(at => parseInt(text.slice(at, at + 2), 16) / 255);
}
const luminance = hex => { const [r, g, b] = rgb(hex).map(c => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const close = (a, b) => rgb(a).reduce((sum, c, i) => sum + (c - rgb(b)[i]) ** 2, 0) ** 0.5 < 0.35;

/** Whether the applied value is the expected one (a choice by key or label, a number, a colour close enough). */
function sameValue(got, want, key) {
  if (want === undefined) return false;
  if (key.kind === 'colour') {
    if (typeof want === 'string' && /custom/i.test(want)) return typeof got === 'object';
    const a = hexOf(got), b = hexOf(want);
    if (a && b) return close(a, b);
    return String(got).toLowerCase() === String(want).toLowerCase().replace(/ /g, '_') || titleOf(String(got)).toLowerCase() === String(want).toLowerCase();
  }
  if (typeof got === 'number') return Math.abs(got - Number(String(want).replace(/[^0-9.-]/g, ''))) < 1e-9;
  if (typeof got === 'boolean') return got === (want === true || /^(on|true|yes|show)/i.test(String(want)));
  return String(got).toLowerCase() === String(want).toLowerCase() || titleOf(String(got)).toLowerCase() === String(want).toLowerCase();
}

/** Scores one element's samples: {n, alone, wrong, chips, handOver, unreadable, mistakes}. */
function score(part, samples) {
  const el = element(part);
  const row = {n: 0, alone: 0, wrong: 0, chips: 0, wrongChips: 0, handOver: 0, unreadable: 0, mistakes: []};
  for (const sample of samples) {
    const request = sample.request ?? sample.text;
    const want = expectation(sample.expect ?? sample.expected ?? sample.outcome);
    if (typeof request !== 'string' || !want) { row.unreadable += 1; continue; }
    row.n += 1;
    const got = matchRequest(request, {part, sub: SUBS[part] || '', groups: el.groups, now: el.now});
    if (process.env.MATCHER_VERBOSE) console.log('  ' + part + ' | ' + request + ' | want ' + JSON.stringify(want) + ' | got ' + got.kind + ' '
      + (got.change ? el.visibleId(got.change.option) + '=' + JSON.stringify(got.change.value) : (got.changes || []).map(c => el.visibleId(c.option) + '=' + JSON.stringify(c.value)).join(',') || got.reason) + ' ' + (got.scores || ''));
    if (got.kind === 'hand_over') { row.handOver += 1; continue; }
    if (got.kind === 'unsure') {
      row.chips += 1;
      // For information: chips offering another option or value than expected.
      for (const change of got.changes) {
        const id = el.visibleId(change.option);
        if (want.kind === 'apply' && (id !== optionOf(want) || (!want.direction && !sameValue(change.value, want.value, el.keys[id] || {})))) row.wrongChips += 1;
        if (want.kind === 'chips' && !want.options.includes(id)) row.wrongChips += 1;
      }
      continue;
    }
    row.alone += 1;
    const id = el.visibleId(got.change.option);
    let right = want.kind === 'apply' && id === optionOf(want);
    if (right && want.direction) {
      const before = el.now(got.change.option);
      right = typeof before === 'number' && (/up|more|increase|\+/.test(want.direction) ? got.change.value > before : got.change.value < before);
    } else if (right) right = sameValue(got.change.value, want.value, el.keys[id] || {});
    if (right && want.layer && want.layer !== 'common') right = false;
    if (!right) { row.wrong += 1; row.mistakes.push(request + ' → ' + id + ' = ' + JSON.stringify(got.change.value)); }
  }
  return row;
}

function table(title, rows) {
  console.log('\n' + title + '\n element            n  alone  wrong  chips  hand-over  pass  wrong chips (info)');
  for (const [part, row] of Object.entries(rows)) {
    const on = MATCHER_ELEMENTS.has(part);
    console.log(' ' + part.padEnd(17) + String(row.n).padStart(3) + String(row.alone).padStart(7) + String(row.wrong).padStart(7)
      + String(row.chips).padStart(7) + String(row.handOver).padStart(11) + '  ' + (on ? (row.wrong <= Math.floor(row.n / 40) ? 'yes' : 'NO ') : 'off') + String(row.wrongChips).padStart(8));
    for (const line of row.mistakes) console.log('     wrong: ' + line);
  }
}

test('the fresh sample sets: at most one wrong applied change in 40, per element the matcher answers alone', () => {
  const files = fs.readdirSync(HERE).filter(name => /^matcher-samples\..+\.json$/.test(name));
  const rows = {};
  for (const file of files) {
    const doc = JSON.parse(fs.readFileSync(HERE + file, 'utf8'));
    const part = doc.element || file.replace(/^matcher-samples\.|\.json$/g, '');
    rows[part] = score(part, Array.isArray(doc) ? doc : doc.samples || doc.cases || doc.requests || []);
  }
  table('Sample sets (' + files.length + ' files)', rows);
  for (const [part, row] of Object.entries(rows)) {
    assert.equal(row.unreadable, 0, part + ': samples in a shape this test cannot read');
    if (MATCHER_ELEMENTS.has(part)) assert.ok(row.wrong <= Math.floor(row.n / 40), part + ': ' + row.wrong + ' wrong applied of ' + row.n);
  }
});

test('the tuning set (reported, not a pass mark)', () => {
  const doc = JSON.parse(fs.readFileSync(HERE + 'matcher-tuning.json', 'utf8'));
  const rows = Object.fromEntries(Object.entries(doc.elements).map(([part, samples]) => [part, score(part, samples)]));
  table('Tuning set', rows);
  for (const row of Object.values(rows)) assert.equal(row.unreadable, 0);
});

test('whole requests only: two changes, comparisons, moods and pictures are handed over', () => {
  const {groups, now} = element('bubble-user');
  for (const request of ['Make the corners 12px and the fill blue', 'rounder corners, blue fill', 'make it look like the agent bubble',
    'make it cozy', 'put a picture of a cat behind it', 'bigger than the agent messages'])
    assert.equal(matchRequest(request, {part: 'bubble-user', groups, now}).kind, 'hand_over', request);
});

test('units: px, %, rem and seconds are read for the option', () => {
  const {groups, now} = element('chips');
  const sure = request => { const got = matchRequest(request, {part: 'chips', groups, now}); assert.equal(got.kind, 'sure', request); return got.change; };
  assert.equal(sure('fill opacity 50%').value, 0.5);
  assert.equal(sure('set the bevel to 4px').value, 4);
  assert.equal(sure('bevel 0.5rem').value, 8);
  const composer = element('composer');
  const duration = matchRequest('motion duration 0.3s', {part: 'composer', groups: composer.groups, now: composer.now});
  assert.equal(duration.kind, 'sure');
  assert.equal(duration.change.value, 300);
});

test('more and less step from the inherited value', () => {
  const {groups, now} = element('composer');
  const option = groups.flatMap(group => group.options).find(item => item.path.join('.') === 'motion.duration_ms');
  const before = now(option);
  assert.equal(typeof before, 'number', 'the shipped composer has a motion duration');
  const longer = matchRequest('longer motion duration', {part: 'composer', groups, now});
  assert.equal(longer.kind, 'sure');
  assert.ok(longer.change.value > before);
  // With nothing inherited there is no step to take: no change.
  assert.equal(matchRequest('longer motion duration', {part: 'composer', groups, now: () => undefined}).kind, 'hand_over');
});

test('an element off the list hands everything over', () => {
  const {groups, now} = element('window');
  // Off the list for this test only; the shipped list is put back exactly as it was.
  const was = MATCHER_ELEMENTS.has('window');
  MATCHER_ELEMENTS.delete('window');
  try { assert.equal(matchRequest('window radius 12px', {part: 'window', groups, now}).kind, 'hand_over'); } finally { if (was) MATCHER_ELEMENTS.add('window'); }
});

test('a typed hex is kept as typed', () => {
  const {groups, now} = element('chips');
  const got = matchRequest('chips fill colour #A1b2C3', {part: 'chips', groups, now});
  assert.equal(got.kind, 'sure');
  assert.deepEqual(got.change.value, {light: '#A1b2C3', dark: '#A1b2C3'});
});

test('every dark colour name is darker than its plain one, every light one lighter', () => {
  assert.equal(COLOUR_NAMES['dark grey'], '#444444');
  assert.equal(COLOUR_NAMES['darkgray'], '#444444');
  for (const [name, hex] of Object.entries(COLOUR_NAMES)) {
    const found = name.match(/^(dark|light) ?(.+)$/);
    if (!found || !COLOUR_NAMES[found[2]]) continue;
    const plain = luminance(COLOUR_NAMES[found[2]]);
    if (found[1] === 'dark') assert.ok(luminance(hex) < plain, name + ' is not darker than ' + found[2]);
    else assert.ok(luminance(hex) > plain, name + ' is not lighter than ' + found[2]);
  }
});

test('a tone word never applies alone; an option\'s own name is never its value', () => {
  const ask = (part, request) => { const {groups, now} = element(part); return matchRequest(request, {part, groups, now}); };
  // A colour beside a tone word is never sure; its chips carry the colour named, never the label's "accent".
  const accent = ask('launcher', 'accent colour red');
  assert.notEqual(accent.kind, 'sure');
  for (const change of accent.changes || []) assert.notEqual(change.value, 'accent');
  assert.ok((accent.changes || []).some(change => JSON.stringify(change.value) === JSON.stringify({light: COLOUR_NAMES.red, dark: COLOUR_NAMES.red})), 'red is offered');
  for (const part of ['bubble-agent', 'bubble-user']) {
    const got = ask(part, 'accent line colour orange');
    assert.notEqual(got.kind, 'sure', part);
    const chips = got.change ? [got.change] : got.changes || [];
    const line = chips.find(change => change.option.path.includes('accent_line') || /accent/i.test(change.option.group.join(' ')));
    assert.ok(line, part + ': the accent line colour is offered');
    assert.deepEqual(line.value, {light: COLOUR_NAMES.orange, dark: COLOUR_NAMES.orange}, part);
  }
  // A tone word alone is offered as a chip, never applied alone: it may name the setting or its value.
  for (const [part, request] of [['bubble-user', 'bubble fill accent'], ['launcher', 'fill colour accent'], ['launcher', 'accent colour tint']]) {
    const tone = ask(part, request);
    assert.notEqual(tone.kind, 'sure', part + ': ' + request);
  }
  const tone = ask('bubble-user', 'bubble fill accent');
  const fill = (tone.changes || []).find(change => change.option.path.at(-1) === 'fill');
  if (fill) assert.equal(fill.value, 'accent', 'a tone chip carries the tone');
});

test('transparency is never applied alone (it is the opposite of opacity)', () => {
  const {groups, now} = element('panels');
  for (const request of ['80% transparent', 'more transparent', 'see-through']) assert.equal(matchRequest(request, {part: 'panels', groups, now}).kind, 'hand_over', request);
  const user = element('bubble-user');
  assert.equal(matchRequest('user maximum width 50% transparent', {part: 'bubble-user', groups: user.groups, now: user.now}).kind, 'hand_over');
  const frame = element('frame');
  assert.notEqual(matchRequest('text colour inherit red', {part: 'frame', groups: frame.groups, now: frame.now}).kind, 'sure', 'an option word beside a colour is not sure');
  const field = element('field');
  for (const request of ['red auto', 'style auto teal', 'auto navy style']) assert.notEqual(matchRequest(request, {part: 'field', groups: field.groups, now: field.now}).kind, 'sure', request);
  // A request that names a colour never applies a setting that is not a colour alone.
  for (const request of ['red auto', 'border line red', 'corner radius 12 #336699']) for (const part of ['field', 'frame', 'panels']) {
    const e = element(part); const got = matchRequest(request, {part, groups: e.groups, now: e.now});
    if (got.kind === 'sure') assert.equal(typeof got.change.value, 'object', part + ': ' + request);
  }
});

test('a request for one layout is handed over: the matcher writes Common only', () => {
  const {groups, now} = element('panels');
  for (const where of ['on mobile', 'on the phone', 'on desktop', 'on a tablet', 'on small screens', 'on a wide screen', 'on big screens', 'on my laptop', 'on narrow screens'])
    assert.equal(matchRequest('corner radius 12 ' + where, {part: 'panels', groups, now}).kind, 'hand_over', where);
});
