import assert from 'node:assert/strict';
import test from 'node:test';
import {queueLine, movePlace, returnPlaces} from './queue-order.js';

const waiting = (job_id, queue_place, operation = 'build_deploy') => ({job_id, queue_place, operation, status: 'queued'});
const line = queueLine([waiting('c', 3), {job_id: 'r', status: 'running', operation: 'build_deploy'}, waiting('a', 1, 'ui_deploy'), waiting('b', 2), {job_id: 'x', status: 'queued', operation: 'host_service_deploy'}]);

test('the line is the waiting jobs the broker numbered, in its order', () => {
  assert.deepEqual(line.map(job => job.job_id), ['a', 'b', 'c']);
  assert.deepEqual(queueLine([{job_id: 'a', status: 'queued'}]), []);
});

test('a move names the neighbour it passes, and there is none past either end', () => {
  assert.deepEqual(movePlace('up', 'b', line), {place: 'before', target_job_id: 'a'});
  assert.deepEqual(movePlace('down', 'b', line), {place: 'after', target_job_id: 'c'});
  assert.deepEqual(movePlace('first', 'c', line), {place: 'front'});
  assert.deepEqual(movePlace('last', 'a', line), {place: 'back'});
  for (const move of ['first', 'up']) assert.equal(movePlace(move, 'a', line), null);
  for (const move of ['last', 'down']) assert.equal(movePlace(move, 'c', line), null);
  assert.equal(movePlace('up', 'gone', line), null);
});

test('a running build goes back only when the broker allows it and another build needs its slot', () => {
  const running = {job_id: 'r', status: 'running', operation: 'build_deploy', bump: {available: true}};
  assert.deepEqual(returnPlaces(running, line), [{id: 'next', place: 'after', target_job_id: 'b'}, {id: 'last', place: 'back'}]);
  assert.deepEqual(returnPlaces(running, [waiting('b', 1)]), [{id: 'next', place: 'after', target_job_id: 'b'}]);
  assert.deepEqual(returnPlaces(running, [waiting('a', 1, 'ui_deploy')]), []);
  assert.deepEqual(returnPlaces({...running, bump: {available: false}}, line), []);
  assert.deepEqual(returnPlaces({...running, bump: undefined}, line), []);
});
