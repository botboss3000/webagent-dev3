// The browser's memory against the server's rows, for every way the server removes (or keeps) a
// message while a run replies. The server announces no replacement: replacedBy infers it. A run
// notice deleted without a replacement is named by the read answer's removed_notices instead.
// `server()` below is the storage rules in miniature; each case names the code it copies.
import test from 'node:test';
import assert from 'node:assert/strict';
import { nearDuplicate, replacedBy } from './live-slot.js';
import { mountTranscriptWindow } from '../core/transcript-window.js';

const SIMILARITY = 0.6;

function server() {
  let rows = [], seq = 0;
  const newest = () => rows.filter((m) => m.role !== 'notice').at(-1);
  const remove = (message) => { rows = rows.filter((m) => m !== message); };
  const insert = (id, run_id, role, content) => { const m = { seq: ++seq, id, run_id, role, content }; rows.push(m); return m; };
  // src/storage/mod.rs:1312 drop_live_message: only the newest non-notice row, only this run's live row.
  const dropLive = (run) => { const m = newest(); if (m?.id.startsWith(`live:${run}:`)) remove(m); };
  return {
    rows: () => rows,
    // src/storage/mod.rs:1419 replace_live_message (crates/modules/engine/src/repository.rs:915).
    live: (run, turn, text = 'step ' + turn) => { dropLive(run); return insert(`live:${run}:${turn}:0`, run, 'assistant', text); },
    // repository.rs:844-846, an agent publication: drop_live_message, then insert_working_message.
    publish: (run, turn, text = 'published ' + turn) => { dropLive(run); return insert(`working:${run}:${turn}:0`, run, 'assistant', text); },
    // src/storage/mod.rs:1382 keep_live_message (repository.rs:951): the live row becomes a kept row.
    keep: (run) => {
      const m = newest();
      if (!m?.id.startsWith(`live:${run}:`)) return null;
      const [, , turn, ordinal] = m.id.split(':');
      dropLive(run);
      return insert(`working:${run}:${turn}:kept:echo:${ordinal}`, run, 'assistant', m.content);
    },
    // repository.rs:963 drop_live_message, then src/storage/mod.rs:1217 insert_chat, which also
    // removes this run's kept row when it is then the newest and the reply repeats it.
    final: (run, text) => {
      dropLive(run);
      const m = newest();
      if (m?.id.startsWith(`working:${run}:`) && m.id.includes(':kept:') && nearDuplicate(m.content, text, SIMILARITY)) remove(m);
      return insert(`assistant:${run}`, run, 'assistant', text);
    },
    user: (run) => insert(`user:${run}`, run, 'user', 'a question'),
    // A run notice (repository.rs, sync of the run's notice row): never closes the live slot.
    notice: (run) => insert(`notice:${run}`, run, 'notice', 'paused'),
    // repository.rs:932 auto promotion and crates/modules/engine/src/runtime/recovery.rs:525 build
    // lines add working rows and delete nothing.
    auto: (run, turn) => insert(`working:${run}:auto:${turn}:0`, run, 'assistant', 'auto ' + turn),
    build: (run) => insert(`working:${run}:build:abc:done:1`, run, 'assistant', 'build done'),
    // repository.rs:304: a run that no longer shows a notice deletes it.
    resume: (run) => { rows = rows.filter((m) => m.id !== `notice:${run}`); },
    // crates/modules/chat/host-storage/src/held_notices.rs: the held notice ids this chat no longer has.
    heldNotices: (ids) => ids.filter((id) => id.startsWith('notice:') && !rows.some((m) => m.id === id)),
  };
}

// The real window over a minimal DOM: a row is 100 px, the view 400 px.
function client(initial, profile = {}) {
  const rows = [], listeners = {};
  const inner = { get children() { return rows; }, querySelectorAll: () => rows };
  const scroller = { scrollTop: 0, clientHeight: 400, get scrollHeight() { return rows.length * 100; }, getBoundingClientRect: () => ({ top: 0 }), addEventListener(name, fn) { listeners[name] = fn; } };
  const render = (item) => {
    if (rows.some((node) => node.dataset.publicId === item.id)) return;
    const node = { dataset: { publicId: item.id, seq: String(item.seq) }, remove() { rows.splice(rows.indexOf(node), 1); }, getBoundingClientRect: () => ({ top: rows.indexOf(node) * 100 - scroller.scrollTop, bottom: rows.indexOf(node) * 100 + 100 - scroller.scrollTop }) };
    const at = rows.findIndex((other) => Number(other.dataset.seq) > item.seq);
    rows.splice(at < 0 ? rows.length : at, 0, node);
  };
  let held = [];
  const api = mountTranscriptWindow({ scroller, inner, render, paint: () => {}, storage: { getItem: () => null, setItem() {}, removeItem() {} },
    getProfile: () => ({ transcript_window: { messages_above: 3, messages_below: 2, load_more_step: 2, load_threshold_px: 150, ...profile } }),
    replaced: (all, item) => { held = all; return replacedBy(all, item, SIMILARITY); } });
  api.open('s', [...initial]);
  const seen = new Set(initial.map((m) => m.id));
  const scroll = (top) => { scroller.scrollTop = top(); listeners.scroll(); };
  return {
    api,
    /** Delivers what a read of the server holds that the page has not seen, oldest first. */
    read(now) { for (const m of now) if (!seen.has(m.id)) { seen.add(m.id); api.accept(m); } },
    /** Drops what the read answer names as removed (web/chat/core/client.js readRuns). */
    removed(ids) { for (const id of ids) seen.delete(id); api.remove(ids); },
    ids: () => held.map((m) => m.id),
    drawn: () => rows.map((node) => node.dataset.publicId),
    up: (n = 30) => { for (let i = 0; i < n; i++) scroll(() => 0); },
    down: (n = 30) => { for (let i = 0; i < n; i++) scroll(() => Math.max(0, scroller.scrollHeight - scroller.clientHeight)); },
  };
}

function history(s, turns = 8) { for (let i = 0; i < turns; i++) { s.user('h' + i); s.final('h' + i, 'old answer ' + i); } }
const WORDS = 'the build passed and the release is ready';

// [name, steps]: steps run on the server; the page reads after each one.
const CASES = [
  ['deletes: the next live row of the same run (mod.rs:1419)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.live('r', 2), (s) => s.live('r', 3)]],
  ['deletes: the final reply (repository.rs:963, mod.rs:1312)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.final('r', WORDS)]],
  ['deletes: an agent publication (repository.rs:844-846)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.publish('r', 2), (s) => s.live('r', 3), (s) => s.final('r', WORDS)]],
  ['deletes: keep turns the live row into a kept row (mod.rs:1382)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.keep('r')]],
  ['deletes: a kept row the final reply repeats (mod.rs:1217)', [(s) => s.user('r'), (s) => s.live('r', 1, WORDS), (s) => s.keep('r'), (s) => s.final('r', WORDS + ' now')]],
  ['deletes: one final reply removes a live row and the repeated kept row under it (mod.rs:1312 then 1217)', [(s) => s.user('r'), (s) => s.live('r', 1, WORDS), (s) => s.keep('r'), (s) => s.live('r', 2), (s) => s.final('r', WORDS)]],
  ['deletes: the live row under a run notice (mod.rs:1319 ignores notices)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.notice('r'), (s) => s.live('r', 2), (s) => s.notice('q'), (s) => s.final('r', WORDS)]],
  ['keeps: a live row frozen by a later user message (mod.rs:1319-1324)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.user('r2'), (s) => s.live('r', 2), (s) => s.final('r2', WORDS)]],
  ['keeps: a live row frozen with a notice after the user message', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.user('r2'), (s) => s.notice('r2'), (s) => s.final('r', WORDS)]],
  ['keeps: an old panel kept row followed by the answer and a repeating reply (mod.rs:1229-1235)', [(s) => s.user('r'), (s) => s.live('r', 1, WORDS), (s) => s.keep('r'), (s) => s.user('p'), (s) => s.live('p', 1), (s) => s.final('p', WORDS)]],
  ['keeps: a kept row the final reply does not repeat', [(s) => s.user('r'), (s) => s.live('r', 1, WORDS), (s) => s.keep('r'), (s) => s.final('r', 'something else entirely')]],
  ['keeps: the live row of another run (mod.rs:1324)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.live('other', 1), (s) => s.final('third', WORDS)]],
  ['keeps: auto promoted and build rows replace nothing (repository.rs:932, recovery.rs:525)', [(s) => s.user('r'), (s) => s.live('r', 1), (s) => s.auto('r', 2), (s) => s.live('r', 3), (s) => s.build('r')]],
];

const readers = {
  'at the end': () => {},
  'far up': (page) => page.up(),
};

for (const [name, steps] of CASES) {
  for (const [where, before] of Object.entries(readers)) {
    test(`${name}; reader ${where}`, () => {
      const s = server();
      history(s);
      const page = client(s.rows());
      before(page);
      for (const step of steps) { step(s); page.read(s.rows()); assert.deepEqual(page.ids(), s.rows().map((m) => m.id)); }
      // Scrolling far up and back draws each of the newest messages exactly once.
      page.up(); page.down();
      const drawn = page.drawn();
      assert.deepEqual(drawn, s.rows().map((m) => m.id).slice(-drawn.length));
    });
  }
  test(`${name}; page that read only the end result`, () => {
    const s = server();
    history(s);
    steps[0](s); steps[1](s);
    const page = client(s.rows());
    for (const step of steps.slice(2)) step(s);
    page.read(s.rows());
    assert.deepEqual(page.ids(), s.rows().map((m) => m.id));
  });
}

test('duplicate case A: rows replaced at the end stay gone after scrolling far up and back', () => {
  const s = server();
  history(s);
  const page = client(s.rows());
  for (const step of [() => s.live('r', 1), () => s.live('r', 2), () => s.final('r', WORDS)]) { step(); page.read(s.rows()); }
  page.up();
  assert.ok(!page.drawn().includes('assistant:r'), 'the end was trimmed away');
  page.down();
  assert.deepEqual(page.drawn().filter((id) => id.endsWith(':r') || id.startsWith('live:r:')), ['assistant:r']);
});

test('duplicate case B: rows replaced while the reader is far up show once on the way back', () => {
  const s = server();
  history(s);
  const page = client(s.rows());
  page.up();
  for (const step of [() => s.live('r', 1), () => s.live('r', 2), () => s.final('r', WORDS)]) { step(); page.read(s.rows()); }
  page.down();
  assert.deepEqual(page.drawn().filter((id) => id.endsWith(':r') || id.startsWith('live:r:')), ['assistant:r']);
});

// A run that resumes deletes its notice (repository.rs sync_run_notice; the loop-stall sweep
// does the same) without a replacement: the next read names it in removed_notices and the page
// drops it. (Undo and fork delete by raising history_revision, which reopens the chat: history-sync.js.)
for (const [where, before] of Object.entries(readers)) {
  test(`a notice deleted on resume leaves the page at its next read; reader ${where}`, () => {
    const s = server();
    history(s);
    const page = client(s.rows());
    before(page);
    for (const step of [() => s.user('r'), () => s.notice('r'), () => { s.resume('r'); s.final('r', WORDS); }]) {
      step(); page.read(s.rows()); page.removed(s.heldNotices(page.ids()));
    }
    assert.deepEqual(page.ids(), s.rows().map((m) => m.id));
    page.up(); page.down();
    const drawn = page.drawn();
    assert.deepEqual(drawn, s.rows().map((m) => m.id).slice(-drawn.length));
    // The run fails again under the same id: the card is delivered anew.
    s.notice('r'); page.read(s.rows()); page.removed(s.heldNotices(page.ids()));
    assert.deepEqual(page.ids(), s.rows().map((m) => m.id));
  });
}
