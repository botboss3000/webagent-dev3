import test from 'node:test';
import assert from 'node:assert/strict';
import { nearDuplicate } from './live-slot.js';
import { answeredRuns, createAnswerFilter } from './answers.js';
import { createHistorySync } from './history-sync.js';
import { placeCards } from './placement.js';

test('near duplicates need the configured share of distinct words, and 0 turns the check off', () => {
  assert.equal(nearDuplicate('the build passed today', 'The build passed today!', 0.9), true);
  assert.equal(nearDuplicate('the build passed today', 'something else entirely', 0.9), false);
  assert.equal(nearDuplicate('same words', 'same words', 0), false);
});

test('answered panels name the runs whose user message is left out', () => {
  const runs = answeredRuns([{ component: { lifecycle: { message_run_id: 'run-1' } } }, { component: {} }, null]);
  assert.deepEqual([...runs], ['run-1']);
  const filter = createAnswerFilter();
  assert.equal(filter.set(runs), true);
  assert.equal(filter.set(new Set(runs)), false);
  assert.equal(filter.hides({ role: 'user', run_id: 'run-1' }), true);
  assert.equal(filter.hides({ role: 'assistant', run_id: 'run-1' }), false);
  assert.equal(filter.hides({ role: 'user', run_id: 'run-2' }), false);
});

test('a higher history revision reopens the session once, and a snapshot of another history does not match', async () => {
  let reopened = 0;
  let release;
  const sync = createHistorySync({ reopen: () => { reopened++; return new Promise((resolve) => { release = resolve; }); } });
  sync.adopt({ session: { history_revision: 2 } });
  assert.equal(sync.matches({ session: { history_revision: 2 } }), true);
  assert.equal(sync.matches({ session: { history_revision: 3 } }), false);
  sync.changed({ history_revision: 2 });
  assert.equal(reopened, 0);
  sync.changed({ history_revision: 3 });
  sync.changed({ history_revision: 4 });
  assert.equal(reopened, 1);
  release();
  await new Promise((resolve) => setImmediate(resolve));
  sync.destroy();
  sync.changed({ history_revision: 9 });
  assert.equal(reopened, 1);
});

// A minimal list of rows: enough of the DOM for placeCards (children, dataset, after, nextElementSibling).
function fakeList(specs) {
  const list = { children: [] };
  const make = (dataset) => {
    const node = { dataset, hidden: false };
    Object.defineProperty(node, 'nextElementSibling', { get: () => list.children[list.children.indexOf(node) + 1] || null });
    Object.defineProperty(node, 'previousElementSibling', { get: () => list.children[list.children.indexOf(node) - 1] || null });
    node.after = (other) => {
      list.children.splice(list.children.indexOf(other), 1);
      list.children.splice(list.children.indexOf(node) + 1, 0, other);
    };
    node.before = (other) => {
      list.children.splice(list.children.indexOf(other), 1);
      list.children.splice(list.children.indexOf(node), 0, other);
    };
    return node;
  };
  list.children.push(...specs.map(make));
  return list;
}

test('a panel whose run drew no row sits by its stored position, not at the end', () => {
  const list = fakeList([
    { runId: 'a', seq: '1' }, { runId: 'a', seq: '2' },
    { runId: 'c', seq: '9' },
    // Run b's user message was a panel answer (left out) and it wrote no reply.
    { componentId: 'p', componentRun: 'b', componentAfter: '4', componentCreated: '1' },
  ]);
  placeCards(list);
  assert.deepEqual(list.children.map((node) => node.dataset.componentId || node.dataset.seq), ['1', '2', 'p', '9']);
  assert.equal(list.children[2].hidden, false);
});

test('a panel with no drawn row at or before its position stays hidden, then sits before the next row', () => {
  const list = fakeList([{ componentId: 'p', componentRun: 'b', componentAfter: '4', componentCreated: '1' }]);
  placeCards(list);
  assert.equal(list.children[0].hidden, true);
  // Once a later row is drawn the panel shows just before it.
  const later = fakeList([
    { componentId: 'p', componentRun: 'b', componentAfter: '4', componentCreated: '1' },
    { runId: 'c', seq: '7' }, { runId: 'c', seq: '8' },
  ]);
  later.children.push(later.children.shift());
  placeCards(later);
  assert.deepEqual(later.children.map((node) => node.dataset.componentId || node.dataset.seq), ['p', '7', '8']);
  assert.equal(later.children[0].hidden, false);
});

const order = (list) => list.children.map((node) => node.dataset.componentId || node.dataset.seq || node.dataset.group);

test('a placed panel is not moved again when an activity group sits between it and its run', () => {
  const list = fakeList([
    { runId: 'a', seq: '1' }, { group: 'g' },
    { componentId: 'p', componentRun: 'a', componentCreated: '1' },
  ]);
  const card = list.children[2];
  let moves = 0;
  const after = list.children[0].after;
  list.children[0].after = (other) => { moves++; after(other); };
  placeCards(list);
  placeCards(list);
  assert.equal(moves, 0);
  assert.deepEqual(order(list), ['1', 'g', 'p']);
  assert.equal(list.children[2], card);
});

test('an answered form keeps its note where asked; its copy waits for the answer run, then sits before it', () => {
  const names = (list) => list.children.map((node) => node.dataset.seq || node.dataset.componentId || 'copy');
  const list = fakeList([
    { runId: 'a', seq: '1' }, { runId: 'a', seq: '2' },
    { componentId: 'p', componentRun: 'a', componentAfter: '1', componentCreated: '1' },
    { componentCopy: 'p', componentAnswerRun: 'b' },
    // Run b's user message was the answer (left out); its reply is seq 5. Both are undrawn yet.
    { runId: 'b', seq: '5' }, { runId: 'c', seq: '9' },
  ]);
  const later = list.children.splice(4, 2);
  placeCards(list);
  assert.deepEqual(names(list), ['1', 'p', '2', 'copy']);
  assert.equal(list.children[3].hidden, true);
  list.children.push(...later);
  placeCards(list);
  placeCards(list);
  assert.deepEqual(names(list), ['1', 'p', '2', 'copy', '5', '9']);
  assert.equal(list.children[3].hidden, false);
});

test('a panel holding the focused field stays put; without focus it is placed once', () => {
  const specs = [
    { runId: 'a', seq: '1' }, { runId: 'c', seq: '9' },
    { componentId: 'p', componentRun: 'a', componentCreated: '1' },
  ];
  const field = {};
  const held = fakeList(specs);
  held.children[2].contains = (node) => node === field;
  const previous = globalThis.document;
  globalThis.document = { activeElement: field };
  try { placeCards(held); } finally { globalThis.document = previous; }
  assert.deepEqual(order(held), ['1', '9', 'p']);
  const free = fakeList(specs);
  placeCards(free);
  placeCards(free);
  assert.deepEqual(order(free), ['1', 'p', '9']);
});
