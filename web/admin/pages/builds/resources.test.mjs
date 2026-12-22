import assert from 'node:assert/strict';
import test from 'node:test';
import {readings, graph} from './resources.js';

const history = (values, over = {}) => ({step_seconds: 15, until: 10000, cpu: values, ...over});

test('readings are placed by time, and those older than 30 minutes are dropped', () => {
  assert.deepEqual(readings(history([1, 2, 3]), 'cpu', 10000).map(point => point.ago), [30, 15, 0]);
  assert.equal(readings(history(Array(200).fill(5)), 'cpu', 10000).length, 121);
  assert.deepEqual(readings(undefined, 'cpu', 10000), []);
  assert.deepEqual(readings(history([1, 2], {step_seconds: 0}), 'cpu', 10000), []);
});

test('the line ends at now, breaks at a gap and reports its range', () => {
  const drawn = graph(readings(history([10, null, 30, 20]), 'cpu', 10000), 100);
  assert.equal(drawn.path.match(/M/g).length, 2);
  assert.match(drawn.path, /100\.00 80\.00$/);
  assert.deepEqual([drawn.low, drawn.high], [10, 30]);
});

test('a small pressure stays low on its scale, and one reading draws nothing', () => {
  const drawn = graph(readings(history([1, 2]), 'cpu', 10000));
  assert.equal(drawn.marks[1].y, 90);
  assert.equal(graph(readings(history([1]), 'cpu', 10000)), null);
});
