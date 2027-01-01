// The order of a data table's columns: what a kept order means once the table's columns change, and
// how it is kept in the browser.
import test from 'node:test';
import assert from 'node:assert/strict';
import { columnOrder, mergeOrder } from './column-order.js';

const KEYS = ['usage', 'effort', 'backup', 'price'];
function storage(values = {}) {
  const kept = new Map(Object.entries(values));
  globalThis.localStorage = { getItem: (key) => kept.get(key) ?? null, setItem: (key, value) => { kept.set(key, value); }, removeItem: (key) => { kept.delete(key); } };
  return kept;
}

test('a kept order drops columns that are gone and puts new ones after their usual neighbour', () => {
  assert.deepEqual(mergeOrder(['price', 'usage', 'effort', 'backup'], KEYS), ['price', 'usage', 'effort', 'backup']);
  assert.deepEqual(mergeOrder(['price', 'old', 'usage', 'usage', 'backup'], KEYS), ['price', 'usage', 'effort', 'backup']);
  assert.deepEqual(mergeOrder(['price', 'backup'], KEYS), ['usage', 'effort', 'price', 'backup']);
  for (const nothing of [null, undefined, 'usage', {}, [], ['old']]) assert.deepEqual(mergeOrder(nothing, KEYS), KEYS);
});

test('a moved column is kept under the table\'s id, and the usual order keeps nothing', () => {
  const kept = storage(), key = 'webagent.data-table.columns.people';
  const order = columnOrder('people', KEYS);
  assert.equal(order.usual(), true);
  assert.equal(order.move('price', 0), true);
  assert.deepEqual(JSON.parse(kept.get(key)), ['price', 'usage', 'effort', 'backup']);
  assert.equal(order.move('price', 0), false, 'it is already there');
  assert.deepEqual(columnOrder('people', KEYS).get(), ['price', 'usage', 'effort', 'backup'], 'read back on the next visit');
  assert.deepEqual(columnOrder('archive', KEYS).get(), KEYS, 'another table has its own');
  order.move('price', 9);
  assert.equal(order.usual(), true);
  assert.equal(kept.has(key), false);
  order.move('usage', 2); order.reset();
  assert.deepEqual(order.get(), KEYS);
  assert.equal(kept.size, 0);
});

test('blocked or spoiled storage leaves the usual order, and a move still counts for this visit', () => {
  storage({ 'webagent.data-table.columns.people': '{not json' });
  assert.deepEqual(columnOrder('people', KEYS).get(), KEYS);
  globalThis.localStorage = { getItem() { throw Error('blocked'); }, setItem() { throw Error('blocked'); }, removeItem() { throw Error('blocked'); } };
  const order = columnOrder('people', KEYS);
  assert.equal(order.move('effort', 0), true);
  assert.equal(order.get()[0], 'effort');
});
