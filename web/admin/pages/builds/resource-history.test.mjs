import assert from 'node:assert/strict';
import test from 'node:test';
import {recentSteps, savedSteps, scaleTop, plot, timeMarks, rangeProblem} from './resource-history.js';

test('steps keep their time, and a missing reading stays a gap', () => {
  assert.deepEqual(recentSteps({step_seconds: 15, until: 100, cpu: [5, null]}, 'cpu').map(step => [step.at, step.avg]), [[85, 5], [100, null]]);
  const answer = {from: 0, step_seconds: 300, cpu: {avg: [10, null], low: [2, null], high: [30, null]}};
  assert.deepEqual(savedSteps(answer, 'cpu'), [{at: 0, avg: 10, low: 2, high: 30}, {at: 300, avg: null, low: null, high: null}]);
  assert.deepEqual(savedSteps(answer, 'disk'), []);
});

test('the graph draws the averages, the spread and the true peak', () => {
  const steps = [{at: 0, avg: 10, low: 5, high: 90}, {at: 50, avg: 20, low: 10, high: 30}, {at: 75, avg: null}, {at: 100, avg: 40, low: 40, high: 40}];
  const drawn = plot(steps, {from: 0, to: 100, top: 100});
  assert.equal(drawn.line, 'M0.00 90.00L50.00 80.00M100.00 60.00');
  assert.equal(drawn.band.match(/Z/g).length, 1);
  assert.deepEqual([drawn.low, drawn.high, Math.round(drawn.average)], [5, 90, 23]);
  assert.equal(plot(steps, {from: 200, to: 300, top: 100}), null);
});

test('a pressure scale grows in plain steps', () => {
  assert.deepEqual([scaleTop(undefined, 3), scaleTop(undefined, 46), scaleTop(undefined, 88), scaleTop(32, 9)], [20, 50, 100, 32]);
});

test('time marks are round and few, in the reader\'s time', () => {
  const hours = timeMarks(1000, 1000 + 86400, 0);
  assert.deepEqual(hours.map(mark => mark.at % 21600), [0, 0, 0, 0]);
  assert.equal(hours[0].day, false);
  assert.equal(timeMarks(0, 86400 * 7, 0).every(mark => mark.day), true);
  assert.deepEqual(timeMarks(0, 86400 * 3, -18000).map(mark => mark.at), [18000, 104400, 190800]);
});

test('a chosen range that cannot be read says why', () => {
  assert.equal(rangeProblem(1000, 5000, 9000), '');
  assert.match(rangeProblem(NaN, 5000, 9000), /start and an end/);
  assert.match(rangeProblem(5000, 1000, 9000), /after the start/);
  assert.match(rangeProblem(1000, 1060, 9000), /5 minutes/);
  assert.match(rangeProblem(9500, 9900, 9000), /future/);
  assert.match(rangeProblem(1000, 5000, 9000, 6000), /Readings start/);
});
