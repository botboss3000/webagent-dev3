import assert from 'node:assert/strict';
import test from 'node:test';
import {laneOf, laneRows, laneCard, markerOf, asideOf, withAside} from './lanes.js';

const active = job => job.status === 'running' || job.status === 'queued';
const names = rows => Object.fromEntries(rows.map(row => [row.lane.id, row.items.map(item => item.job.job_id)]));

test('each broker operation has its lane, and a check is a check whatever it names', () => {
  assert.equal(laneOf({operation: 'build_deploy'}).id, 'full');
  assert.equal(laneOf({operation: 'ui_deploy'}).id, 'ui');
  assert.equal(laneOf({operation: 'plugin_deploy'}).id, 'plugins');
  assert.equal(laneOf({operation: 'host_service_deploy'}).id, 'broker');
  assert.equal(laneOf({operation: 'check', check_task: 'combined'}).id, 'checks');
  assert.equal(laneOf({operation: 'something_new'}).id, 'full');
});

test('lanes with live jobs are listed in order and inactive lanes are left out', () => {
  const rows = laneRows([
    {key: 'a', jobs: [{job_id: 'a2', operation: 'build_deploy', status: 'queued'}, {job_id: 'a1', operation: 'check', status: 'running'}]},
    {key: 'b', jobs: [{job_id: 'b2', operation: 'ui_deploy', status: 'running'}, {job_id: 'b1', operation: 'check', status: 'completed'}]},
  ], active);
  assert.deepEqual(rows.map(row => row.lane.id), ['full', 'ui', 'checks']);
  assert.deepEqual(names(rows), {full: ['a2'], ui: ['b2'], checks: ['a1']});
  assert.equal(rows[1].items[0].index, 1);
  assert.deepEqual(laneRows([], active), []);
});

test('the open card is the tapped job, stays when it finishes, and is absent when nothing is open', () => {
  const release = {job_id: 'a2', operation: 'build_deploy', status: 'queued'}, check = {job_id: 'a1', operation: 'check', status: 'running'};
  const group = {key: 'a', jobs: [release, check], main: release}, end = {job_id: 'b1', operation: 'ui_deploy', status: 'completed'}, done = {key: 'b', jobs: [end], main: end};
  const card = open => laneCard([group, done], open, active);
  assert.equal(card(null), null);
  assert.equal(card({jobId: 'a1', from: 'lane'}).group.main, check);
  assert.deepEqual(card({jobId: 'a1', from: 'lane'}).group.others, [release]);
  assert.equal(card({jobId: 'b1', from: 'lane'}).live, false);
  assert.equal(card({jobId: 'b1', from: 'link'}).live, false);
  assert.equal(card({jobId: 'gone', from: 'lane'}), null);
});

test('the marker tells a build at work, a check at work and a job that waits apart', () => {
  const build = {operation: 'build_deploy', status: 'running'}, check = {operation: 'check', status: 'running'};
  assert.equal(markerOf(build), 'building');
  assert.equal(markerOf({...build, operation: 'ui_deploy'}), 'building');
  assert.equal(markerOf(check), 'checking');
  for (const job of [build, check]) {
    assert.equal(markerOf({...job, status: 'queued'}), 'waiting');
    assert.equal(markerOf(job, {detail: {waiting: {kind: 'slot'}}}), 'waiting');
    assert.equal(markerOf(job, {detail: {steps: [{state: 'done'}, {state: 'waiting'}]}}), 'waiting');
    assert.equal(markerOf(job, {verdict: 'waiting for engine'}), 'waiting');
  }
  assert.equal(markerOf(build, {detail: {steps: [{state: 'running'}, {state: 'waiting'}]}}), 'building');
  for (const status of ['completed', 'failed', 'needs_decision']) assert.equal(markerOf({...build, status}), null);
});

test('a release to settle and one in audit stand in their own lanes, without a place in line', () => {
  const data = withAside({jobs: [{job_id: 'a', task_id: 'A', operation: 'ui_deploy', status: 'uncertain'}, {job_id: 'q', task_id: 'Q', operation: 'build_deploy', status: 'queued'}],
    queue_hold: {job_id: 'a', operation: 'ui_deploy'}, parked: [{job_id: 'b', task_id: 'B', summary: 'Built', parked_at: 5}]});
  assert.deepEqual(data.jobs.map(asideOf), ['settle', null, 'audit']);
  assert.equal(data.jobs[2].operation, 'build_deploy');
  assert.equal(markerOf(data.jobs[2]), 'waiting');
  const rows = laneRows(data.jobs.map(job => ({key: job.task_id, main: job, jobs: [job]})), () => true);
  assert.deepEqual(rows.map(row => [row.lane.id, row.items.map(item => item.index)]), [['full', [0, null]], ['ui', [null]]]);
});
