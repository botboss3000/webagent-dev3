import test from 'node:test';
import assert from 'node:assert/strict';

const store = new Map();
const events = [];
globalThis.localStorage = {
  getItem: (key) => (store.has(key) ? store.get(key) : null),
  setItem: (key, value) => store.set(key, String(value)),
  removeItem: (key) => store.delete(key),
};
globalThis.window = { dispatchEvent: (event) => events.push(event) };
globalThis.CustomEvent = class CustomEvent { constructor(type, init) { this.type = type; this.detail = init?.detail; } };

const sections = await import('./sections.js');
const { rowFlag } = await import('../controls/session-dropdown/row.js');

test('six fixed sections in order with Needs input and Open open by default', () => {
  assert.deepEqual(sections.SECTION_KEYS, ['needs_input', 'open', 'working', 'waiting', 'settled', 'archived']);
  assert.deepEqual(sections.SECTION_KEYS.map((key) => sections.SECTION_LABELS[key]), ['Needs input', 'Open', 'Working', 'Waiting', 'Settled', 'Archived']);
  assert.deepEqual(sections.TOP_SECTIONS, ['needs_input', 'open']);
  assert.deepEqual(sections.BOTTOM_SECTIONS, ['working', 'waiting', 'settled', 'archived']);
  assert.deepEqual(sections.DEFAULT_OPEN_SECTIONS, ['needs_input', 'open']);
});

test('classification: archived wins, live runs split by kind, then settled, flags, else open', () => {
  assert.equal(sections.sessionSection({ status: 'archived', run_status: 'running', settled: true }), 'archived');
  assert.equal(sections.sessionSection({ _origin: 'archived' }), 'archived');
  assert.equal(sections.sessionSection({ main_chat: true, status: 'archived' }), 'archived');
  assert.equal(sections.sessionSection({ run_status: 'waiting_approval', flag: 'waiting' }), 'needs_input');
  assert.equal(sections.sessionSection({ run_status: 'waiting_external' }), 'waiting');
  for (const status of ['running', 'queued', 'waiting_gate', 'recovery', 'ready', 'resuming']) {
    assert.equal(sections.sessionSection({ run_status: status }), 'working', status);
  }
  assert.equal(sections.sessionSection({ run_status: 'completed', settled: true, flag: 'error' }), 'settled');
  for (const flag of ['needs_input', 'error', 'failed', 'incomplete']) {
    assert.equal(sections.sessionSection({ flag }), 'needs_input', flag);
  }
  assert.equal(sections.sessionSection({ flag: 'waiting' }), 'waiting');
  assert.equal(sections.sessionSection({ flag: 'complete' }), 'open');
  assert.equal(sections.sessionSection({ flag: 'needs_input', flag_dismissed: true }), 'needs_input');
  assert.equal(sections.sessionSection({}), 'open');
});

test('Main Chat rows are never markable and archived or shared rows follow their rules', () => {
  assert.equal(sections.isMainChat({ main_chat: true }), true);
  assert.equal(sections.isMainChat({ main_chat: false }), false);
  assert.equal(sections.canMark({ id: 'a' }), true);
  assert.equal(sections.canMark({ id: 'm', main_chat: true }), false);
  assert.equal(sections.canMark({ id: 's', shared: true }), false);
  assert.equal(sections.canMark(null), false);
  assert.equal(sections.isArchived({ status: 'archived' }), true);
  assert.equal(sections.isArchived({ _origin: 'archived' }), true);
  assert.equal(sections.isArchived({ status: 'active' }), false);
});

test('groupSessions puts active Main Chats first by recency and keeps archived rows out of Main Chats and pins', () => {
  const rows = [
    { id: 'old', last_active_at: 5 },
    { id: 'main-old', main_chat: true, last_active_at: 1 },
    { id: 'main-new', main_chat: true, last_active_at: 9, pinned: true },
    { id: 'main-arch', main_chat: true, status: 'archived', last_active_at: 50 },
    { id: 'settled', settled: true, last_active_at: 20 },
    { id: 'err', flag: 'error', last_active_at: 30 },
    { id: 'run', run_status: 'running', last_active_at: 40 },
    { id: 'arch', status: 'archived', pinned: true, last_active_at: 3 },
    { id: 'arch-new', status: 'archived', last_active_at: 7 },
  ];
  const { mainChats, sections: groups } = sections.groupSessions(rows);
  assert.deepEqual(mainChats.map((row) => row.id), ['main-new', 'main-old']);
  assert.deepEqual(groups.needs_input.map((row) => row.id), ['err']);
  assert.deepEqual(groups.open.map((row) => row.id), ['old']);
  assert.deepEqual(groups.working.map((row) => row.id), ['run']);
  assert.deepEqual(groups.waiting, []);
  assert.deepEqual(groups.settled.map((row) => row.id), ['settled']);
  assert.deepEqual(groups.archived.map((row) => row.id), ['main-arch', 'arch-new', 'arch'], 'archived rows ignore pins and sort by recency');
  assert.deepEqual(Object.keys(groups), sections.SECTION_KEYS);
});

test('mode preference defaults to section, saves list, and announces changes', () => {
  assert.equal(sections.readMode(), 'section');
  sections.writeMode('list');
  assert.equal(store.get('v3:sessions-mode'), 'list');
  assert.equal(sections.readMode(), 'list');
  assert.equal(events.at(-1).type, 'v3:sessions-mode-changed');
  assert.deepEqual(events.at(-1).detail, { mode: 'list' });
  sections.writeMode('anything-else');
  assert.equal(store.get('v3:sessions-mode'), 'section');
  assert.equal(sections.readMode(), 'section');
  store.set('v3:sessions-mode', 'bogus');
  assert.equal(sections.readMode(), 'section');
  store.delete('v3:sessions-mode');
});

test('open sections default to Needs input and Open, save in order, and toggle', () => {
  store.delete('v3:sessions-open-sections');
  assert.deepEqual(sections.readOpenSections(), ['needs_input', 'open']);
  assert.deepEqual(sections.toggleOpenSection('working'), ['needs_input', 'open', 'working']);
  assert.deepEqual(JSON.parse(store.get('v3:sessions-open-sections')), ['needs_input', 'open', 'working']);
  assert.deepEqual(sections.toggleOpenSection('open'), ['needs_input', 'working']);
  assert.deepEqual(sections.toggleOpenSection('archived'), ['needs_input', 'working', 'archived']);
  store.set('v3:sessions-open-sections', 'not json');
  assert.deepEqual(sections.readOpenSections(), ['needs_input', 'open']);
  store.set('v3:sessions-open-sections', JSON.stringify(['settled', 'bogus', 'open']));
  assert.deepEqual(sections.readOpenSections(), ['open', 'settled']);
  store.delete('v3:sessions-open-sections');
});

test('mark labels and button markup follow the active state', () => {
  assert.equal(sections.markLabel('settle', false), 'Settle session');
  assert.equal(sections.markLabel('settle', true), 'Un-settle session');
  assert.equal(sections.markLabel('archive', false), 'Archive session');
  assert.equal(sections.markLabel('archive', true), 'Un-archive session');
  assert.equal(sections.markButtonsHTML({ id: 'm', main_chat: true }), '');
  assert.equal(sections.markButtonsHTML({ id: 's', shared: true }), '');
  const html = sections.markButtonsHTML({ id: 'a', settled: true, status: 'active' });
  assert.match(html, /class="sess-marks is-column"/);
  assert.match(html, /data-mark="settle" data-active="true" aria-pressed="true" aria-label="Un-settle session"/);
  assert.match(html, /class="sess-mark is-settle is-active"/);
  assert.match(html, /data-mark="archive" data-active="false" aria-pressed="false" aria-label="Archive session"/);
  assert.match(html, /class="sess-mark is-archive"/);
  assert.match(html, /sess-mark-confirm/);
  const archived = sections.markButtonsHTML({ id: 'b', status: 'archived' });
  assert.match(archived, /data-mark="archive" data-active="true" aria-pressed="true" aria-label="Un-archive session"/);
  assert.match(archived, /class="sess-mark is-archive is-active"/);
});

function fakeHead(key, expanded, height = 32) {
  const classes = new Set();
  const vars = {};
  return {
    key,
    expanded,
    el: {
      classList: { add: (name) => classes.add(name), remove: (...names) => names.forEach((name) => classes.delete(name)), contains: (name) => classes.has(name) },
      style: { setProperty: (name, value) => { vars[name] = value; }, removeProperty: (name) => { delete vars[name]; } },
      getBoundingClientRect: () => ({ height }),
    },
    classes,
    vars,
  };
}

test('sticky layout stacks open sections at the top and closed ones at the bottom', () => {
  const heads = [fakeHead('needs_input', false), fakeHead('open', true), fakeHead('working', false), fakeHead('settled', false), fakeHead('archived', true)];
  const height = sections.layoutStickySections(heads, { topOffset: 34 });
  assert.equal(height, 32);
  assert.deepEqual(heads.map((h) => [...h.classes].sort()), [
    ['is-top-stick'],
    ['is-top-stick'],
    ['is-bottom-stick'],
    ['is-bottom-stick'],
    ['is-top-stick'],
  ], 'Needs input stays pinned at the top even when closed; expanded sections join it');
  assert.deepEqual(heads.map((h) => h.vars['--sec-top']), ['34px', '66px', undefined, undefined, '98px']);
  assert.deepEqual(heads.map((h) => h.vars['--sec-bottom']), [undefined, undefined, '32px', '0px', undefined], 'closed sections stack upward from the bottom');
  assert.equal(sections.layoutStickySections([], {}), 0);
});
