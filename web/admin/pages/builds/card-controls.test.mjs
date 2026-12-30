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

test('a finished release can be audited, once at a time; a check, a running or a failed job cannot', () => {
  const live = {job_id: 'r', status: 'completed', operation: 'build_deploy'};
  const audit = more => by(cardActions({job: {...live, ...more}, release: {...live, ...more}})).audit;
  assert.equal(audit().label, 'Audit now');
  assert.equal(audit().why, '');
  assert.equal(audit({late_audit: 'passed'}).why, '');
  assert.match(audit({late_audit: 'running'}).why, /running/);
  assert.match(audit({late_audit: 'waiting', late_audit_asked: true}).why, /waiting/);
  assert.equal(audit({late_audit: 'waiting'}).why, '');
  for (const more of [{status: 'running'}, {status: 'failed'}, {operation: 'check'}]) assert.equal(audit(more), undefined);
  assert.ok(audit({operation: 'other', rebuild_closeout: {commit: 'c'}}));
  // The card of an open task stands in with a job of its own: the release is still the one audited. Not while another job runs.
  const stand = {job_id: 'task:t', status: 'completed'};
  assert.equal(by(cardActions({job: stand, release: live, task})).audit.jobId, 'r');
  assert.equal(by(cardActions({job: stand, release: live, task, jobs: [live, {job_id: 'c', status: 'running'}]})).audit, undefined);
  // Without an open task the audit is all there is.
  assert.deepEqual(cardActions({job: live, release: live, jobs: [live]}).map(action => action.id), ['audit']);
});

test('a stacked release waiting for its base task can be released alone', () => {
  const waiting = {job_id: 'w', status: 'queued', waiting_on_base: 'base-task', task_key: 'k'};
  const alone = by(cardActions({job: waiting})).alone;
  assert.equal(alone.label, 'Release alone');
  assert.equal(alone.why, '');
  assert.match(alone.ask, /no longer waits for task base-task/);
  assert.equal(alone.reason, 'Released alone from the Builds page');
  assert.match(by(cardActions({job: {...waiting, task_key: undefined}})).alone.why, /Refresh/);
  assert.equal(by(cardActions({job: {...waiting, waiting_on_base: undefined}})).alone, undefined);
});
