import assert from 'node:assert/strict';
import test from 'node:test';
import {laneOf, laneRows, laneCard, markerOf, asideOf, withAside, mergeLead, mergedFirst} from './lanes.js';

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

test('a merged build comes right before the releases built in it, and leads them until it splits', () => {
  const build = (job_id, started_at) => ({job_id, task_id: null, started_at, summary: 'Merged build of 2 releases'});
  const part = (job_id, started_at, more = {}) => ({job_id, task_id: 't-' + job_id, started_at, phase: 'batched_waiting', summary: 'Merged with 1 others · x', ...more});
  const jobs = [part('a', 5), part('b', 9), {job_id: 'own', task_id: 'own', started_at: 5, summary: 'Alone'}, part('c', 5), build('M', 5), build('N', 9), part('d', 9)];
  const lead = job => mergeLead(job, jobs);
  assert.deepEqual(mergedFirst(jobs, job => job, lead).map(job => job.job_id), ['M', 'a', 'c', 'N', 'b', 'd', 'own']);
  // The build the step detail names goes before the start time; one that is not listed leads nothing.
  assert.equal(mergeLead(part('a', 5), jobs, 'N').job_id, 'N');
  assert.equal(mergeLead(part('z', 7), jobs), null);
  // A running release has no start time: its build is known at once while one runs, with two only from the step detail.
  const live = part('r', null, {status: 'running'}), one = {...build('M', 5), status: 'running'}, two = {...build('N', 9), status: 'running'};
  assert.equal(mergeLead(live, [build('old', 1), one]).job_id, 'M');
  assert.equal(mergeLead(live, [one, two]), null);
  assert.equal(mergeLead(live, [one, two], 'N').job_id, 'N');
  assert.equal(mergeLead(live, [one], 'gone'), null);
  // Finished, a release still belongs to its build; back in line after a split it does not.
  assert.equal(mergeLead(part('a', 5, {phase: 'finished'}), jobs).job_id, 'M');
  assert.equal(mergeLead(part('a', 5, {phase: 'rebuilding_after_merge', summary: 'x'}), jobs), null);
});
