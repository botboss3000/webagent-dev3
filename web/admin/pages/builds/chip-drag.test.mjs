import test from 'node:test';
import assert from 'node:assert/strict';
import {dropPlace, moveEffect, moveQuestion} from './chip-drag.js';

const line = ['a', 'b', 'c', 'd'].map(id => ({job_id: id}));

test('a drop lands ahead of the next job going forward and behind the previous one going back', () => {
  assert.deepEqual(dropPlace('c', null, 'a', line), {place: 'before', target_job_id: 'a'});
  assert.deepEqual(dropPlace('c', 'a', 'b', line), {place: 'before', target_job_id: 'b'});
  assert.deepEqual(dropPlace('a', 'c', 'd', line), {place: 'after', target_job_id: 'c'});
  assert.deepEqual(dropPlace('a', 'd', null, line), {place: 'after', target_job_id: 'd'});
  // Beside its own place, in a lane without another waiting job, or once it no longer waits: nothing moves.
  assert.equal(dropPlace('b', 'a', 'c', line), null);
  assert.equal(dropPlace('b', null, undefined, line), null);
  assert.equal(dropPlace('gone', null, 'a', line), null);
});

test('the question names every job the move passes, also those of other lanes', () => {
  const name = job => job.job_id.toUpperCase();
  const forward = moveEffect('d', {place: 'before', target_job_id: 'b'}, line);
  assert.deepEqual([forward.position, forward.passed.map(name)], [2, ['B', 'C']]);
  assert.deepEqual(moveQuestion('D', forward, 4, name), {title: 'Move D to place 2 of 4?', text: 'It then starts before B and C.'});
  const back = moveEffect('a', {place: 'after', target_job_id: 'b'}, line);
  assert.deepEqual(moveQuestion('A', back, 4, name), {title: 'Move A to place 2 of 4?', text: 'Then B starts before it.'});
  assert.equal(moveEffect('a', {place: 'after', target_job_id: 'gone'}, line), null);
  const long = Array.from({length: 8}, (_, n) => ({job_id: 'j' + n}));
  assert.match(moveQuestion('J7', moveEffect('j7', {place: 'before', target_job_id: 'j0'}, long), 8, name).text, /J4 and 2 more\.$/);
});
