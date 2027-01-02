// What a picture for the agent may show (screenshot.js), with a stand-in for the engine.
import test from 'node:test';
import assert from 'node:assert/strict';
import { photographed, toCover } from './screenshot.js';

const at = (frame, node) => ({ frame: BigInt(frame), node: BigInt(node) });
const box = (x) => ({ x, y: 10, width: 100, height: 50 });

/** frames: id → { parent, allowed, secret, place }; `place` is its host's box, null for none shown, undefined when the engine names none. */
function page(frames, { secrets = [], values = {}, asks = true, truncated = false, tag = 'IFRAME', ...more } = {}) {
  const hosts = Object.entries(frames).filter(([, its]) => its.place !== undefined);
  const nodes = hosts.map(([id, { parent = 0, place }]) => ({ handle: at(parent, 100 + Number(id)), children: [at(id, 1)], place }));
  nodes.push(...Object.entries(values).map(([node, value]) => ({ handle: at(0, node), children: [], value })));
  const tab = {
    frames: () => [{ id: 0n, parent: undefined }, ...Object.entries(frames).map(([id, { parent = 0 }]) => ({ id: BigInt(id), parent: BigInt(parent) }))],
    evaluate: (_, { frame }) => asks && JSON.stringify((frame === 0n ? more.secret : frames[frame].secret) ? [[{ type: 'password', autocomplete: '', names: [] }], []] : [[], []]),
    getFullAXTree: () => ({ nodes, truncated }),
    nodeState: () => ({ tagName: tag }),
    nodeBox: (handle) => nodes.find((node) => node.handle === handle).place,
  };
  const entry = { tab, main: 0n, filled: more.filled, revealed: more.revealed };
  return () => toCover(entry, { allowed: (id) => frames[id].allowed, isSecret: ({ handle }) => secrets.includes(Number(handle.node)) });
}

test('frames of websites that are not allowed are covered, the others show', () => {
  assert.deepEqual(page({ 1: { allowed: true, place: box(0) }, 2: { place: box(200) }, 3: { place: null } })(), [box(200)]);
  assert.deepEqual(page({ 1: { allowed: true, place: box(0) } })(), []);
});

test('a frame inside another is covered with the whole frame around it', () => {
  assert.deepEqual(page({ 1: { allowed: true, place: box(0) }, 2: { parent: 1 } })(), [box(0)]);
  assert.deepEqual(page({ 1: { place: box(0) }, 2: { parent: 1, allowed: true } })(), [box(0)]);
});

test('a part that cannot be found for certain means no picture', () => {
  assert.throws(page({ 1: {} }), /could not be covered/);
  assert.throws(page({ 1: { place: box(0) } }, { tag: 'DIV' }), /could not be covered/);
});

test('no picture of a page with a secret filled in, in any frame that would show', () => {
  assert.throws(page({}, { secret: true }), /filled in/);
  assert.throws(page({}, { filled: true }), /filled in/);
  assert.throws(page({ 1: { allowed: true, secret: true, place: box(0) } }), /filled in/);
  assert.deepEqual(page({ 1: { secret: true, place: box(0) } })(), [box(0)], 'covered anyway');
});

test('a field for a secret counts in every kind of text box, and when the page turned a password field into plain letters', () => {
  assert.throws(page({}, { secrets: [7], values: { 7: 'hunter2' } }), /filled in/);
  assert.deepEqual(page({}, { secrets: [7], values: { 7: '', 8: 'Paris' } })(), []);
  assert.throws(page({}, { revealed: true }), /filled in/);
});

test('a page that cannot be checked gives no picture and says that, not that it holds a secret', () => {
  for (const more of [{ truncated: true }, { asks: false }]) assert.throws(page({}, more), (error) => /too busy or too large/.test(error.message) && !/filled in/.test(error.message));
});

test('while a part to cover moves there is no picture', async () => {
  let at = 0;
  let made = 0;
  const make = async (before) => { before(); made++; return {}; };
  await assert.rejects(photographed(make, () => [box(at++)]), /could not be covered/);
  assert.equal(made, 5);
});
