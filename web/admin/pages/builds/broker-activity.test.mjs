import assert from 'node:assert/strict';
import test from 'node:test';
import {readActivity, streaks, shares, nowWords, length} from './broker-activity.js';

const full = [[100, 400], [1500, null]], ui = [[430, 700]], checks = [[300, 500], [800, 1000]];
const source = (lanes = {}, since = 0) => ({since, lanes: {full, ui, checks, ...lanes}});

test('building wins over checks that run beside it, and the parts cover the whole range', () => {
  const read = readActivity(source(), 0, 2000);
  assert.deepEqual(read.segments.map(part => [part.kind, part.from, part.to]), [['idle', 0, 100], ['building', 100, 400], ['checking', 400, 430],
    ['building', 430, 700], ['idle', 700, 800], ['checking', 800, 1000], ['idle', 1000, 1500], ['building', 1500, 2000]]);
  assert.deepEqual([read.building, read.checking, read.idle, read.builds, read.longestIdle], [1070, 230, 700, 3, 500]);
  assert.deepEqual(shares(read), {building: 54, checking: 11, idle: 35});
});

test('builds with a short break between them count as nonstop', () => {
  assert.deepEqual(streaks([...full, ...ui], 0, 2000), [{from: 100, to: 700, count: 2}, {from: 1500, to: 2000, count: 1}]);
  const read = readActivity(source(), 0, 2000);
  assert.equal(read.longest.count, 2);
  assert.equal(read.streak.count, 1);
  assert.deepEqual(nowWords(read), ['Building', '']);
  assert.deepEqual(nowWords(readActivity(source(), 0, 690)), ['Building', '2 in a row']);
});

test('idle and check-only times say so; a long break ends the row', () => {
  const idle = readActivity(source({full: [[100, 400]], ui: []}), 0, 3000);
  assert.deepEqual(nowWords(idle), ['Idle', '33 min']);
  assert.equal(idle.streak, null);
  assert.deepEqual(nowWords(readActivity(source({full: [], ui: []}), 0, 900)), ['Running checks', '']);
});

test('time before the oldest record is unknown, not idle', () => {
  const read = readActivity(source({}, 1000), 0, 2000);
  assert.deepEqual([read.known, read.idle, read.building], [1000, 500, 500]);
  assert.equal(readActivity(source({}, 5000), 0, 2000), null);
  assert.equal(readActivity(undefined, 0, 2000), null);
});

test('each lane that worked has its row, and builds back to back are one bar', () => {
  const lanes = readActivity(source({full: [[100, 400], [450, 700], [1500, null]], plugins: []}), 0, 2000).lanes;
  assert.deepEqual(lanes.map(lane => [lane.name, lane.seconds]), [['Full build', 1050], ['UI', 270], ['Checks', 400]]);
  assert.deepEqual(lanes[0].bars, [[100, 700], [1500, 2000]]);
});

test('lengths read plainly', () => {
  assert.deepEqual([20, 600, 3600, 5400].map(length), ['under 1 min', '10 min', '1 h', '1 h 30 min']);
});
