import assert from 'node:assert/strict';
import test from 'node:test';
import {cardModel, stepRows, verdict} from './card-detail.js';

const NOW = 1797794400;
const running = (over = {}) => ({job_id: 'job-1', task_id: 'task-a', operation: 'build_deploy', status: 'running',
  created_at: NOW - 1200, started_at: NOW - 1100, ...over});
const stages = {
  finished_stages: [{id: '1', stage: 'dependencies', seconds: 197, normal: [90, 240], samples: 20},
    {id: '2', stage: 'compile tests', seconds: 157, normal: [120, 300], samples: 20, where: 'sidekick'}],
  running_stages: [{id: '3', stage: 'release build', seconds: 400, normal: [250, 420], samples: 20}],
  upcoming_stages: [{id: '4', stage: 'package release', normal: [60, 120], samples: 20}],
  background: [{name: 'rollback save', status: 'completed', seconds: 21, result: null}],
  remaining_seconds: [60, 200], job_normal: [900, 1500], idle_seconds: 12
};

test('verdict compares seconds with the p50-p90 range', () => {
  assert.equal(verdict([100, 200], 50), 'on track');
  assert.equal(verdict([100, 200], 150), 'above median');
  assert.equal(verdict([100, 200], 250), 'slow');
  assert.equal(verdict(null, 10), 'no baseline');
});

test('coarse stages and early work become rows; early work is marked', () => {
  const rows = stepRows(stages, false);
  assert.deepEqual(rows.map(row => [row.name, row.state]), [['dependencies', 'done'], ['compile tests', 'done'],
    ['release build', 'running'], ['package release', 'upcoming'], ['rollback save', 'done']]);
  assert.equal(rows[1].where, 'sidekick');
  assert.equal(rows[4].early, true);
});

test('a running job with recent output is working and lists its slowest steps', () => {
  const model = cardModel({main: running(), snapshot: stages, now: NOW});
  assert.equal(model.mode, 'working');
  assert.equal(model.headline, 'release build');
  assert.deepEqual(model.totals.slowest.map(row => row.name), ['release build', 'dependencies', 'compile tests']);
  assert.equal(model.totals.queue, 100);
});

test('a running job silent past 15 minutes reads as possibly stuck', () => {
  const model = cardModel({main: running(), snapshot: {...stages, idle_seconds: 1000}, now: NOW});
  assert.equal(model.mode, 'stuck');
  assert.match(model.headline, /no output for 16\.6 min/);
});

test('a resource wait is waiting, not work, and its row is a waiting row', () => {
  const snapshot = {...stages, verdict: 'waiting for engine-check',
    running_stages: [{id: '1', stage: 'dependencies', seconds: 4, waited_seconds: 700, normal: [90, 240]}]};
  const model = cardModel({main: running(), snapshot, now: NOW});
  assert.equal(model.mode, 'waiting');
  assert.match(model.waits[0].text, /Waiting for engine-check/);
  assert.equal(model.waits[0].seconds, 700);
  assert.equal(model.rows.find(row => row.name === 'dependencies' && row.state === 'waiting').waited, 700);
});

test('a queued job names what it waits behind, with the session from the job list', () => {
  const snapshot = {queue: {position: 2, total_pending: 3, blocker: {kind: 'running_job', job_id: 'abcd1234', detail: 'running release build for another task'},
    jobs_ahead: [{job_id: 'abcd1234', running_seconds: 600}]},
  queued_behind: [{job_id: 'abcd1234-0000', task_id: 'root-split', name: 'Root split', status: 'running', phase: 'building_api'}]};
  const model = cardModel({main: running({status: 'queued', started_at: undefined}), snapshot, now: NOW,
    jobs: [{task_id: 'root-split', session_name: 'Root chat'}]});
  assert.equal(model.mode, 'waiting');
  assert.match(model.waits[0].text, /Waiting behind job abcd1234/);
  assert.equal(model.waits[0].since, NOW - 1200);
  assert.match(model.waits[1].text, /Behind Root split \(session “Root chat”\) · running · building for 10\.0 min/);
  assert.match(model.waits[2].text, /Position 2 of 3/);
});

test('a broker install drain names its task and session', () => {
  const snapshot = {queue: {position: 1, blocker: {kind: 'drain', detail: "broker maintenance drain for task x's broker install (session S)"}}};
  const model = cardModel({main: running({status: 'queued'}), snapshot, now: NOW});
  assert.match(model.waits[0].text, /Held for a broker install: broker maintenance drain for task x/);
});

test('a failed job names the failing step, first error line and failing tests', () => {
  const model = cardModel({main: running({status: 'failed', finished_at: NOW}), snapshot: {...stages, failed_tests: ['a::b']},
    now: NOW, reason: '\nrelease compile failed: error[E0425]\nmore'});
  assert.equal(model.mode, 'failed');
  assert.equal(model.failure.step, 'release build');
  assert.equal(model.failure.error, 'release compile failed: error[E0425]');
  assert.deepEqual(model.failure.tests, ['a::b']);
});

test('the broker detail block, when present, supplies steps, waits, check and merge facts', () => {
  const snapshot = {...stages, detail: {
    steps: [{id: '3a', name: 'tests', state: 'running', seconds: 120, normal: [170, 240], where: 'sidekick', idle_seconds: 3,
      tests: {done: 412, total: 1166, failed: 0, current: 'storage::replay'}},
    {id: '3b', name: 'optimized compile', state: 'running', seconds: 130, last_line: 'Compiling webagent-chat'}],
    waiting: null,
    check: {kind: 'test', profile: 'default', threads: 8, where: 'sidekick', counts_as_evidence: true},
    merge: {group: 'grp-1234567890', members: [{job_id: 'm1aaaaaaaa', task_id: 'a', route: 'finish --if-checked'}]},
    totals: {queue_seconds: 30, slowest: [{name: 'optimized compile', seconds: 130}]}}};
  const model = cardModel({main: running({operation: 'check'}), snapshot, now: NOW});
  assert.deepEqual(model.rows.map(row => row.id), ['3a', '3b']);
  assert.equal(model.rows[0].tests.total, 1166);
  assert.deepEqual(model.check, ['full Rust test suite', 'default profile', '8 threads', 'on sidekick', 'counts as release/merge evidence']);
  assert.equal(model.merge.members[0].route, 'finish --if-checked');
  assert.equal(model.totals.queue, 30);
});

test('a check re-queued by a broker restart says so while queued', () => {
  const model = cardModel({main: running({status: 'queued', operation: 'check'}), snapshot: {queue: {position: 1, blocker: {kind: 'queue_order', detail: 'waiting for an earlier job'}}},
    now: NOW, reason: 'broker restarted; check queued again'});
  assert.ok(model.waits.some(wait => wait.text === 'Re-queued after a broker restart'));
});

test('a resource wait wins over a long silence: waiting, never possibly stuck', () => {
  const snapshot = {...stages, idle_seconds: 2000, verdict: 'waiting for engine-check',
    running_stages: [{id: '1', stage: 'dependencies', seconds: 4, waited_seconds: 1900}]};
  assert.equal(cardModel({main: running(), snapshot, now: NOW}).mode, 'waiting');
});

test('a finished resource wait from the broker detail is named with its holder', () => {
  const snapshot = {...stages, detail: {totals: {queue_seconds: 10, slowest: [],
    resource_wait: {resource: 'engine-check', seconds: 737, phase: 'test', behind_job: '92ff693a-26de', behind_task: 'queue-hold-alert'}}}};
  const model = cardModel({main: running({status: 'cancelled', finished_at: NOW}), snapshot, now: NOW,
    jobs: [{task_id: 'queue-hold-alert', session_name: 'Queue hold'}]});
  assert.equal(model.pastWait, 'Waited 12.2 min for engine-check behind job 92ff693a (queue-hold-alert, session “Queue hold”) before tests');
});

test('stand-in rows before step data loads keep an unknown sample count', () => {
  const rows = stepRows({running_stages: [{id: '1', stage: 'building', seconds: null, normal: null, samples: null}]}, false);
  assert.equal(rows[0].samples, null);
  assert.equal(rows[0].state, 'running');
});

test('no progress read yet means no last-output claim', () => {
  assert.equal(cardModel({main: running(), snapshot: {}, now: NOW}).idle, null);
});
