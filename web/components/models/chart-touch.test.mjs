import test from 'node:test';
import assert from 'node:assert/strict';
import { createChartTouch } from './chart-touch.js';

const at = (x, y, pointerType = 'touch', pointerId = 1) => ({ x, y, clientX: x, clientY: y, pointerType, pointerId });

test('a finger that goes up or down never reads the chart', () => {
  const touch = createChartTouch();
  assert.equal(touch.holds(at(50, 50)), true);
  for (const y of [46, 40, 20]) assert.equal(touch.turns(at(53, y)), 'holds');
  assert.equal(touch.drops(at(53, 20)), true);
  assert.equal(touch.taps(at(53, 20)), false);
});

test('a tap reads on release, a sideways move at once', () => {
  const touch = createChartTouch();
  touch.holds(at(50, 50));
  assert.equal(touch.taps(at(51, 50)), true);
  touch.holds(at(50, 50));
  assert.equal(touch.turns(at(56, 50)), 'holds');
  assert.equal(touch.turns(at(60, 52)), 'reads');
  assert.equal(touch.turns(at(70, 52)), '');
  assert.equal(touch.drops(at(70, 52)), false, 'a cancel after reading is the chart’s to handle');
});

test('a mouse and another finger are never held', () => {
  const touch = createChartTouch();
  assert.equal(touch.holds(at(50, 50, 'mouse')), false);
  assert.equal(touch.turns(at(50, 20, 'mouse')), '');
  touch.holds(at(50, 50));
  assert.equal(touch.turns(at(90, 50, 'touch', 2)), '');
  touch.clear();
  assert.equal(touch.taps(at(50, 50)), false);
});
