import test from 'node:test';
import assert from 'node:assert/strict';
import { applyUserClamp } from './user-clamp.js';

// Measuring after a change forces a new layout; a batch of rows must measure all first.
test('a batch of rows is measured in one frame before any bubble is changed', () => {
  const log = [], frames = [];
  globalThis.requestAnimationFrame = (fn) => frames.push(fn);
  globalThis.Node = { ELEMENT_NODE: 1 };
  globalThis.getComputedStyle = () => ({ lineHeight: '20px', paddingTop: '0', paddingBottom: '0' });
  const element = () => ({ style: { setProperty() {} }, append() {}, after() {}, setAttribute() {}, addEventListener() {} });
  globalThis.document = { createElement: element };
  const bubble = (name, height) => ({ isConnected: true, childNodes: [], get scrollHeight() { log.push('read ' + name); return height; },
    prepend() { log.push('write ' + name); }, querySelector: () => null });
  for (const [name, height] of [['a', 500], ['b', 10], ['c', 500]]) applyUserClamp(null, bubble(name, height), { max_lines: 3 });
  assert.equal(frames.length, 1);
  frames[0]();
  assert.deepEqual(log, ['read a', 'read b', 'read c', 'write a', 'write c']);
  applyUserClamp(null, bubble('d', 10), { max_lines: 3 });
  assert.equal(frames.length, 2, 'the next batch asks for its own frame');
  frames[1]();
});

test('a notice under a short message does not fold it, and a long message with one still folds', () => {
  const frames = [], folded = [];
  globalThis.requestAnimationFrame = (fn) => frames.push(fn);
  globalThis.Node = { ELEMENT_NODE: 1 };
  globalThis.getComputedStyle = () => ({ lineHeight: '20px', paddingTop: '0', paddingBottom: '0', marginTop: '4px', marginBottom: '0' });
  globalThis.document = { createElement: () => ({ style: { setProperty() {} }, append() {}, after() {}, setAttribute() {}, addEventListener() {} }) };
  const notice = { offsetHeight: 60, matches: (selector) => selector.includes('.message-admission-status') };
  const bubble = (name, text) => ({ isConnected: true, children: [notice], childNodes: [], scrollHeight: text + 64,
    prepend() { folded.push(name); }, querySelector: () => null });
  applyUserClamp(null, bubble('short', 20), { max_lines: 3 });
  applyUserClamp(null, bubble('long', 200), { max_lines: 3 });
  frames[0]();
  assert.deepEqual(folded, ['long']);
});
