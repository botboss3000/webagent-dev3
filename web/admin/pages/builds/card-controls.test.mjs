import assert from 'node:assert/strict';
import test from 'node:test';
import {cardActions, jobPhases} from './card-controls.js';

const running = {job_id: 'r', status: 'running', cancellation: {available: true, mode: 'build_stop', affected_job_ids: ['r']}};
const task = {id: 'k', label: 't', state: 'owned', scopes: ['module:a', 'path:b'], requested: []};
const by = list => Object.fromEntries(list.map(action => [action.id, action]));

test('a running build can stop; its task actions say to stop it first', () => {
  const list = by(cardActions({job: running, task, jobs: [running]}));
  assert.deepEqual(Object.keys(list), ['stop', 'release', 'take', 'abandon']);
  assert.equal(list.stop.label, 'Stop');
  for (const id of ['release', 'take', 'abandon']) assert.match(list[id].why, /Stop this task/);
  const queued = {...running, status: 'queued', cancellation: {...running.cancellation, mode: 'queued'}};
  assert.equal(by(cardActions({job: queued})).stop.label, 'Cancel');
  assert.match(by(cardActions({job: {...running, cancellation: {...running.cancellation, mode: 'deployment_stop'}}})).stop.ask, /deployment has started/);
  assert.match(by(cardActions({job: {...running, cancellation: {...running.cancellation, affected_job_ids: ['r', 's']}}})).stop.ask, /all 2 jobs/);
  assert.equal(by(cardActions({job: {...running, cancellation: {available: false, requested: true}}})).stop.why, 'Stop requested.');
});

test('once every job of the task has settled, claims can go and the task can end', () => {
  const stopped = {job_id: 'r', status: 'cancelled', cancellation: {available: false, requested: true}};
  const list = by(cardActions({job: stopped, task, jobs: [stopped, {job_id: 'c', status: 'completed'}]}));
  assert.deepEqual(Object.keys(list), ['release', 'take', 'abandon']);
  assert.ok(Object.values(list).every(action => !action.why && action.ask && action.reason.length >= 3));
  assert.match(list.release.about, /2 claims/);
  assert.match(by(cardActions({job: stopped, task: {...task, scopes: []}, jobs: [stopped]})).release.why, /no claims/);
  assert.match(by(cardActions({job: stopped, task: {...task, state: 'waiting_install'}, jobs: [stopped]})).take.why, /waiting install/);
  assert.ok(by(cardActions({job: stopped, task, jobs: [stopped, {job_id: 'c', status: 'running'}]})).abandon.why);
  assert.deepEqual(cardActions({job: stopped, jobs: [stopped]}), []);
});

test('a compile can pause, resume and change rank within its limits', () => {
  const phase = (state, name, priority = 0) => ({p: {phase_id: 'p', job_id: 'r', state, phase: name, priority}});
  const ids = phases => cardActions({job: running, phases: jobPhases(phases, 'r')}).map(action => action.id);
  assert.deepEqual(ids(phase('running', 'compile_release')), ['stop', 'pause:p', 'raise:p', 'lower:p']);
  assert.deepEqual(ids(phase('running', 'test')), ['stop', 'raise:p', 'lower:p']);
  assert.deepEqual(ids(phase('parked', 'compile_test')), ['stop', 'resume:p', 'raise:p', 'lower:p']);
  assert.deepEqual(ids(phase('recovery_required', 'compile_test')), ['stop', 'clear:p']);
  assert.deepEqual(ids(phase('finished', 'compile_test')), ['stop']);
  assert.deepEqual(jobPhases(phase('running', 'test'), 'other'), []);
  assert.ok(by(cardActions({job: running, phases: jobPhases(phase('running', 'test', 2), 'r')}))['raise:p'].why);
});
